use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use core_render::{
    detect_power_state, render_headless_rgba, PowerState, RenderConfig, RgbaFrame,
    TransitionPreviewRenderer, TransitionType,
};
use eframe::egui;
use image::RgbaImage;
use library::{LibraryManager, LibraryStore};

use crate::apply::{
    apply_next_wallpaper, apply_wallpaper, set_manual_paused, sync_runtime_settings,
};

pub struct SystemSharedState {
    pub on_battery: AtomicBool,
    pub battery_saver: AtomicBool,
    pub desktop_covered: AtomicBool,
    pub playlist_enabled: AtomicBool,
    pub playlist_interval_secs: AtomicU32,
    pub manual_paused: AtomicBool,
    pub eco_mode_forced: AtomicBool,
    pub auto_eco_on_battery: AtomicBool,
    pub pause_when_covered: AtomicBool,
    playlist_elapsed_secs: AtomicU32,
    stop: AtomicBool,
}

impl SystemSharedState {
    pub fn power_state(&self) -> PowerState {
        PowerState {
            on_battery: self.on_battery.load(Ordering::Acquire),
            battery_saver: self.battery_saver.load(Ordering::Acquire),
        }
    }

    pub fn is_eco_frozen(&self) -> bool {
        self.eco_mode_forced.load(Ordering::Acquire)
            || (self.auto_eco_on_battery.load(Ordering::Acquire)
                && self.power_state().is_eco_trigger())
    }

    pub fn is_playlist_paused(&self) -> bool {
        self.manual_paused.load(Ordering::Acquire)
            || self.is_eco_frozen()
            || (self.pause_when_covered.load(Ordering::Acquire)
                && self.desktop_covered.load(Ordering::Acquire))
    }

    pub fn reset_playlist_timer(&self) {
        self.playlist_elapsed_secs.store(0, Ordering::Release);
    }

    pub fn take_playlist_due(&self) -> bool {
        if !self.playlist_enabled.load(Ordering::Acquire) || self.is_playlist_paused() {
            return false;
        }
        let interval = self.playlist_interval_secs.load(Ordering::Acquire).max(30);
        if self.playlist_elapsed_secs.load(Ordering::Acquire) >= interval {
            self.playlist_elapsed_secs.store(0, Ordering::Release);
            true
        } else {
            false
        }
    }

    pub fn sync_from_store(&self, store: &LibraryStore) {
        self.playlist_enabled
            .store(store.playlist.enabled, Ordering::Release);
        self.playlist_interval_secs
            .store(store.playlist.interval_secs.max(30), Ordering::Release);
        self.manual_paused
            .store(store.manual_paused, Ordering::Release);
        self.eco_mode_forced.store(
            store.performance_mode == core_render::PerformanceMode::Eco,
            Ordering::Release,
        );
        self.auto_eco_on_battery
            .store(store.auto_eco_on_battery, Ordering::Release);
        self.pause_when_covered
            .store(store.pause_when_covered, Ordering::Release);
    }
}

pub struct BackgroundSystemWorker {
    pub shared: Arc<SystemSharedState>,
    handle: Option<JoinHandle<()>>,
}

impl BackgroundSystemWorker {
    pub fn start(ctx: &egui::Context, initial_store: &LibraryStore) -> Self {
        let initial_power = detect_power_state();
        let shared = Arc::new(SystemSharedState {
            on_battery: AtomicBool::new(initial_power.on_battery),
            battery_saver: AtomicBool::new(initial_power.battery_saver),
            desktop_covered: AtomicBool::new(false),
            playlist_enabled: AtomicBool::new(initial_store.playlist.enabled),
            playlist_interval_secs: AtomicU32::new(initial_store.playlist.interval_secs.max(30)),
            manual_paused: AtomicBool::new(initial_store.manual_paused),
            eco_mode_forced: AtomicBool::new(
                initial_store.performance_mode == core_render::PerformanceMode::Eco,
            ),
            auto_eco_on_battery: AtomicBool::new(initial_store.auto_eco_on_battery),
            pause_when_covered: AtomicBool::new(initial_store.pause_when_covered),
            playlist_elapsed_secs: AtomicU32::new(0),
            stop: AtomicBool::new(false),
        });

        let state = Arc::clone(&shared);
        let wake_ctx = ctx.clone();
        let handle = std::thread::Builder::new()
            .name("studio-system-monitor".to_string())
            .spawn(move || {
                let mut last_poll = Instant::now() - Duration::from_secs(10);
                while !state.stop.load(Ordering::Acquire) {
                    if last_poll.elapsed() >= Duration::from_secs(4) {
                        last_poll = Instant::now();
                        let p = detect_power_state();
                        let prev_bat = state.on_battery.swap(p.on_battery, Ordering::AcqRel);
                        let prev_sav = state.battery_saver.swap(p.battery_saver, Ordering::AcqRel);

                        let covered = if state.pause_when_covered.load(Ordering::Acquire) {
                            is_desktop_covered_for_playlist()
                        } else {
                            false
                        };
                        state.desktop_covered.store(covered, Ordering::Release);

                        if prev_bat != p.on_battery || prev_sav != p.battery_saver {
                            wake_ctx.request_repaint();
                        }
                    }

                    if state.playlist_enabled.load(Ordering::Acquire) && !state.is_playlist_paused()
                    {
                        let elapsed = state.playlist_elapsed_secs.fetch_add(1, Ordering::AcqRel) + 1;
                        let interval = state.playlist_interval_secs.load(Ordering::Acquire).max(30);
                        if elapsed >= interval {
                            // Only wake the UI thread when a playlist transition is actually due.
                            wake_ctx.request_repaint();
                        }
                    } else if !state.playlist_enabled.load(Ordering::Acquire) {
                        state.playlist_elapsed_secs.store(0, Ordering::Release);
                    }

                    std::thread::sleep(Duration::from_secs(1));
                }
            })
            .ok();

        Self { shared, handle }
    }
}

impl Drop for BackgroundSystemWorker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub struct ThumbJob {
    pub item_id: String,
    pub thumb_orig_path: PathBuf,
    pub thumb_ascii_path: PathBuf,
    pub config: RenderConfig,
}

pub struct ThumbOutcome {
    pub error: Option<String>,
}

struct ThumbShared {
    latest_job: Mutex<Option<ThumbJob>>,
    cv: Condvar,
    stop: AtomicBool,
}

pub struct BackgroundThumbWorker {
    shared: Arc<ThumbShared>,
    rx: mpsc::Receiver<ThumbOutcome>,
    handle: Option<JoinHandle<()>>,
}

impl BackgroundThumbWorker {
    pub fn start(ctx: &egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(ThumbShared {
            latest_job: Mutex::new(None),
            cv: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let worker_shared = Arc::clone(&shared);
        let wake_ctx = ctx.clone();
        let handle = std::thread::Builder::new()
            .name("studio-thumb-worker".to_string())
            .spawn(move || {
                let mut renderer: Option<TransitionPreviewRenderer> = None;
                loop {
                    let job = {
                        let Ok(mut guard) = worker_shared.latest_job.lock() else {
                            return;
                        };
                        while guard.is_none() && !worker_shared.stop.load(Ordering::Acquire) {
                            let Ok(next) = worker_shared.cv.wait(guard) else {
                                return;
                            };
                            guard = next;
                        }
                        if worker_shared.stop.load(Ordering::Acquire) {
                            return;
                        }
                        guard.take()
                    };

                    let Some(job) = job else {
                        continue;
                    };

                    let res = render_and_save_thumb(&mut renderer, &job);
                    let _ = tx.send(ThumbOutcome {
                        error: res.err().map(|e| format!("{}: {e}", job.item_id)),
                    });
                    wake_ctx.request_repaint();
                }
            })
            .ok();

        Self { shared, rx, handle }
    }

    pub fn submit(&self, job: ThumbJob) {
        if let Ok(mut guard) = self.shared.latest_job.lock() {
            *guard = Some(job);
            self.shared.cv.notify_one();
        }
    }

    pub fn try_recv(&self) -> Option<ThumbOutcome> {
        self.rx.try_recv().ok()
    }
}

impl Drop for BackgroundThumbWorker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.cv.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn render_and_save_thumb(
    renderer: &mut Option<TransitionPreviewRenderer>,
    job: &ThumbJob,
) -> Result<(), String> {
    let src = load_rgba_frame(&job.thumb_orig_path)?;
    if renderer.is_none() {
        if let Ok(r) = TransitionPreviewRenderer::new(480, 270, job.config.clone()) {
            *renderer = Some(r);
        }
    }

    let rendered = if let Some(r) = renderer.as_mut() {
        r.prepare(None, None, &src, job.config.clone(), TransitionType::None, 1.0)
            .map_err(|e| e.to_string())?;
        let out = r
            .render_frame(TransitionType::None, 1.0)
            .map_err(|e| e.to_string())?;
        r.finish_transition();
        out
    } else {
        render_headless_rgba(&src, 480, 270, &job.config).map_err(|e| e.to_string())?
    };

    let img = RgbaImage::from_raw(rendered.width, rendered.height, rendered.data)
        .ok_or_else(|| "invalid rendered RGBA thumbnail".to_string())?;
    save_rgba_png_atomic(&img, &job.thumb_ascii_path)?;
    Ok(())
}

fn save_rgba_png_atomic(img: &RgbaImage, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension("png.tmp");
    img.save_with_format(&tmp, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
    Ok(())
}

fn load_rgba_frame(path: &Path) -> Result<RgbaFrame, String> {
    let img = image::open(path).map_err(|e| e.to_string())?.to_rgba8();
    RgbaFrame::new(img.width(), img.height(), img.into_raw()).map_err(|e| e.to_string())
}

pub enum ApplyJob {
    Apply {
        store: LibraryStore,
        item_id: String,
    },
    Next {
        store: LibraryStore,
        current_id: Option<String>,
        seed: u64,
    },
    TogglePause {
        store: LibraryStore,
        paused: bool,
    },
    SyncRuntime {
        store: LibraryStore,
    },
    SaveStore {
        store: LibraryStore,
    },
    ExportPng {
        store: LibraryStore,
        item_id: String,
    },
}

pub enum ApplyOutcome {
    Applied {
        active_id: String,
        transition_nonce: u64,
        poster_path: Option<PathBuf>,
        message: Result<String, String>,
        from_playlist: bool,
    },
    Paused {
        paused: bool,
        result: Result<(), String>,
    },
    Exported(Result<PathBuf, String>),
    Saved(Result<(), String>),
}

pub struct BackgroundApplyWorker {
    tx: mpsc::Sender<ApplyJob>,
    rx: mpsc::Receiver<ApplyOutcome>,
    handle: Option<JoinHandle<()>>,
}

impl BackgroundApplyWorker {
    pub fn start(
        ctx: &egui::Context,
        data_dir: PathBuf,
        state_dir: PathBuf,
        shader_path: PathBuf,
    ) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<ApplyJob>();
        let (out_tx, out_rx) = mpsc::channel::<ApplyOutcome>();
        let wake_ctx = ctx.clone();

        let handle = std::thread::Builder::new()
            .name("studio-apply-worker".to_string())
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    let maybe_outcome = match job {
                        ApplyJob::Apply { store, item_id } => {
                            let mut mgr = LibraryManager::from_parts(
                                data_dir.clone(),
                                state_dir.clone(),
                                shader_path.clone(),
                                store,
                            );
                            let res = apply_wallpaper(&mut mgr, &item_id).map_err(|e| e.to_string());
                            let poster_path = mgr
                                .store
                                .items
                                .iter()
                                .find(|i| i.id == item_id)
                                .and_then(|i| i.thumb_poster_path.clone());
                            Some(ApplyOutcome::Applied {
                                active_id: item_id,
                                transition_nonce: mgr.store.transition_nonce,
                                poster_path,
                                message: res,
                                from_playlist: false,
                            })
                        }
                        ApplyJob::Next {
                            store,
                            current_id,
                            seed,
                        } => {
                            let mut mgr = LibraryManager::from_parts(
                                data_dir.clone(),
                                state_dir.clone(),
                                shader_path.clone(),
                                store,
                            );
                            match apply_next_wallpaper(&mut mgr, current_id.as_deref(), seed) {
                                Ok((next_id, msg)) => {
                                    let poster_path = mgr
                                        .store
                                        .items
                                        .iter()
                                        .find(|i| i.id == next_id)
                                        .and_then(|i| i.thumb_poster_path.clone());
                                    Some(ApplyOutcome::Applied {
                                        active_id: next_id,
                                        transition_nonce: mgr.store.transition_nonce,
                                        poster_path,
                                        message: Ok(msg),
                                        from_playlist: true,
                                    })
                                }
                                Err(err) => Some(ApplyOutcome::Applied {
                                    active_id: current_id.unwrap_or_default(),
                                    transition_nonce: mgr.store.transition_nonce,
                                    poster_path: None,
                                    message: Err(err.to_string()),
                                    from_playlist: true,
                                }),
                            }
                        }
                        ApplyJob::TogglePause { store, paused } => {
                            let mut mgr = LibraryManager::from_parts(
                                data_dir.clone(),
                                state_dir.clone(),
                                shader_path.clone(),
                                store,
                            );
                            let res = set_manual_paused(&mut mgr, paused).map_err(|e| e.to_string());
                            Some(ApplyOutcome::Paused {
                                paused,
                                result: res,
                            })
                        }
                        ApplyJob::SyncRuntime { store } => {
                            let mgr = LibraryManager::from_parts(
                                data_dir.clone(),
                                state_dir.clone(),
                                shader_path.clone(),
                                store,
                            );
                            let _ = mgr.save();
                            let _ = sync_runtime_settings(&mgr);
                            None
                        }
                        ApplyJob::SaveStore { store } => {
                            let mgr = LibraryManager::from_parts(
                                data_dir.clone(),
                                state_dir.clone(),
                                shader_path.clone(),
                                store,
                            );
                            let res = mgr.save().map_err(|e| e.to_string());
                            if res.is_err() {
                                Some(ApplyOutcome::Saved(res))
                            } else {
                                None
                            }
                        }
                        ApplyJob::ExportPng { store, item_id } => {
                            let mgr = LibraryManager::from_parts(
                                data_dir.clone(),
                                state_dir.clone(),
                                shader_path.clone(),
                                store,
                            );
                            let res = mgr
                                .export_ascii_png(&item_id, None)
                                .map_err(|e| e.to_string());
                            Some(ApplyOutcome::Exported(res))
                        }
                    };

                    if let Some(outcome) = maybe_outcome {
                        let _ = out_tx.send(outcome);
                        wake_ctx.request_repaint();
                    }
                }
            })
            .ok();

        Self {
            tx: job_tx,
            rx: out_rx,
            handle,
        }
    }

    pub fn send(&self, job: ApplyJob) {
        let _ = self.tx.send(job);
    }

    pub fn try_recv(&self) -> Option<ApplyOutcome> {
        self.rx.try_recv().ok()
    }
}

impl Drop for BackgroundApplyWorker {
    fn drop(&mut self) {
        // Close sender by replacing with a dummy channel so worker exits cleanly.
        let (dummy_tx, _) = mpsc::channel();
        self.tx = dummy_tx;
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(target_os = "windows")]
fn is_desktop_covered_for_playlist() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> *mut core::ffi::c_void;
        fn IsWindowVisible(hwnd: *mut core::ffi::c_void) -> i32;
        fn IsIconic(hwnd: *mut core::ffi::c_void) -> i32;
        fn IsZoomed(hwnd: *mut core::ffi::c_void) -> i32;
    }
    // SAFETY: Win32 window-state queries take an HWND returned by `GetForegroundWindow`
    // and perform read-only checks without dereferencing pointers in Rust.
    unsafe {
        let fg = GetForegroundWindow();
        !fg.is_null() && IsWindowVisible(fg) != 0 && IsIconic(fg) == 0 && IsZoomed(fg) != 0
    }
}

#[cfg(not(target_os = "windows"))]
fn is_desktop_covered_for_playlist() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn atomic_png_save_writes_valid_png_via_tmp_and_cleans_up() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ascii_wall_atomic_png_test_{}_{}",
            std::process::id(),
            nanos
        ));
        let dest = dir.join("thumb_ascii.png");
        let img = RgbaImage::from_pixel(16, 9, Rgba([56, 189, 248, 255]));

        save_rgba_png_atomic(&img, &dest).expect("atomic save png");
        assert!(dest.is_file());
        assert!(!dest.with_extension("png.tmp").exists());

        let loaded = image::open(&dest).expect("decode saved png").to_rgba8();
        assert_eq!(loaded.dimensions(), (16, 9));
        assert_eq!(loaded.get_pixel(0, 0).0, [56, 189, 248, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
