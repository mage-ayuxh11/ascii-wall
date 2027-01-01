use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use library::{
    build_share_issue_url, download_wallpaper_cached, ensure_cached_video_thumbnail,
    extract_categories, fetch_or_create_image_thumbnail, fetch_or_create_video_thumbnail,
    fetch_pack_wallpapers, load_cached_pack_tree, load_offline_packs, resolve_custom_github_repo,
    safe_cached_wallpaper_path, safe_community_thumb_path, save_custom_packs, sync_manifest,
    validate_github_web_url, CommunityPack, CommunityWallpaper, LibraryManager, MediaType,
};

use crate::app::{
    clean_display_title, compute_grid_columns, draw_choice_pill, draw_pill_badge,
    draw_section_heading, paint_overlay_pill, paint_overlay_pill_right, split_row_widths,
    ACCENT_CYAN, ACCENT_CYAN_TEXT, ACCENT_CYAN_TINT, BG_CARD, BG_CARD_HOVER, BG_PANEL, BG_TRACK,
    BG_WINDOW, BORDER_HOVER, BORDER_SUBTLE, CTA_FILL, CTA_TEXT, DANGER_RED, DANGER_RED_BG,
    TEXT_MUTED, TEXT_PRIMARY, UI_CARD_GAP, UI_CARD_RADIUS,
};

const IMAGE_THUMB_WORKERS: usize = 3;
const VIDEO_THUMB_WORKERS: usize = 2;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum CommunityMediaFilter {
    All,
    Images,
    Videos,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum DownloadGoal {
    PreviewOnly,
    ImportOnly,
    ImportAndApply,
}

pub enum CommunityEvent {
    ManifestLoaded {
        packs: Vec<CommunityPack>,
        warning: Option<String>,
    },
    TreeLoaded {
        pack_id: String,
        result: Result<Vec<CommunityWallpaper>, String>,
    },
    CustomRepoResolved {
        result: Result<CommunityPack, String>,
    },
    WallpaperDownloaded {
        wallpaper: CommunityWallpaper,
        result: Result<PathBuf, String>,
        goal: DownloadGoal,
    },
    ThumbReady {
        key: String,
        ok: bool,
    },
}

enum ThumbJob {
    RemoteImage {
        data_dir: PathBuf,
        item: CommunityWallpaper,
    },
    RemoteVideo {
        data_dir: PathBuf,
        item: CommunityWallpaper,
    },
    CachedVideo {
        data_dir: PathBuf,
        item: CommunityWallpaper,
        cached_path: PathBuf,
    },
}

struct ThumbQueue {
    queue: Mutex<VecDeque<ThumbJob>>,
    cv: Condvar,
    stop: AtomicBool,
}

impl ThumbQueue {
    fn spawn_workers(
        count: usize,
        prefix: &str,
        tx: &mpsc::Sender<CommunityEvent>,
    ) -> (Arc<Self>, Vec<JoinHandle<()>>) {
        let pool = Arc::new(Self {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let mut workers = Vec::with_capacity(count);
        for idx in 0..count {
            let pool_ref = Arc::clone(&pool);
            let worker_tx = tx.clone();
            if let Ok(handle) = std::thread::Builder::new()
                .name(format!("{prefix}-{idx}"))
                .spawn(move || run_thumb_worker(&pool_ref, &worker_tx))
            {
                workers.push(handle);
            }
        }
        (pool, workers)
    }

    fn push(&self, job: ThumbJob) {
        if let Ok(mut q) = self.queue.lock() {
            q.push_back(job);
            self.cv.notify_one();
        }
    }

    fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        self.cv.notify_all();
    }
}

pub struct CommunityState {
    pub packs: Vec<CommunityPack>,
    pub selected_pack_id: Option<String>,
    pub items: Vec<CommunityWallpaper>,
    pub media_filter: CommunityMediaFilter,
    pub selected_category: Option<String>,
    pub selected_wallpaper: Option<CommunityWallpaper>,
    pub repo_input: String,
    pub root_path_input: String,
    pub loading_manifest: bool,
    pub loading_tree: bool,
    pub resolving_repo: bool,
    pub downloading_key: Option<String>,
    pub show_custom_repo_bar: bool,
    pub status_notice: Option<(String, bool)>,
    pub manifest_synced_once: bool,
    pub tree_error: Option<String>,
    thumb_pending: HashSet<String>,
    thumb_failed: HashSet<String>,
    image_thumb_pool: Arc<ThumbQueue>,
    image_thumb_workers: Vec<JoinHandle<()>>,
    video_thumb_pool: Arc<ThumbQueue>,
    video_thumb_workers: Vec<JoinHandle<()>>,
    tx: mpsc::Sender<CommunityEvent>,
    rx: mpsc::Receiver<CommunityEvent>,
}

impl Drop for CommunityState {
    fn drop(&mut self) {
        self.image_thumb_pool.shutdown();
        self.video_thumb_pool.shutdown();
        for handle in self
            .image_thumb_workers
            .drain(..)
            .chain(self.video_thumb_workers.drain(..))
        {
            let _ = handle.join();
        }
    }
}

impl CommunityState {
    pub fn new(library: &LibraryManager) -> Self {
        let (tx, rx) = mpsc::channel();
        let packs = load_offline_packs(library.data_dir());
        let selected_pack_id = packs.first().map(|p| p.id.clone());
        let items = packs
            .first()
            .and_then(|p| load_cached_pack_tree(library.data_dir(), p))
            .unwrap_or_default();

        let (image_thumb_pool, image_thumb_workers) =
            ThumbQueue::spawn_workers(IMAGE_THUMB_WORKERS, "community-img-thumb", &tx);
        let (video_thumb_pool, video_thumb_workers) =
            ThumbQueue::spawn_workers(VIDEO_THUMB_WORKERS, "community-vid-thumb", &tx);

        Self {
            packs,
            selected_pack_id,
            items,
            media_filter: CommunityMediaFilter::All,
            selected_category: None,
            selected_wallpaper: None,
            repo_input: String::new(),
            root_path_input: String::new(),
            loading_manifest: false,
            loading_tree: false,
            resolving_repo: false,
            downloading_key: None,
            show_custom_repo_bar: false,
            status_notice: None,
            manifest_synced_once: false,
            tree_error: None,
            thumb_pending: HashSet::new(),
            thumb_failed: HashSet::new(),
            image_thumb_pool,
            image_thumb_workers,
            video_thumb_pool,
            video_thumb_workers,
            tx,
            rx,
        }
    }

    pub fn selected_pack(&self) -> Option<&CommunityPack> {
        let id = self.selected_pack_id.as_deref()?;
        self.packs.iter().find(|p| p.id == id)
    }

    pub fn ensure_initial_sync(&mut self, library: &LibraryManager) {
        if self.manifest_synced_once {
            return;
        }
        self.manifest_synced_once = true;
        self.trigger_manifest_sync(library);
        if let Some(pack) = self.selected_pack().cloned() {
            self.trigger_tree_fetch(library, pack, false);
        }
    }

    pub fn trigger_manifest_sync(&mut self, library: &LibraryManager) {
        if self.loading_manifest {
            return;
        }
        self.loading_manifest = true;
        let data_dir = library.data_dir().to_path_buf();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let (packs, warning) = sync_manifest(&data_dir);
            let _ = tx.send(CommunityEvent::ManifestLoaded { packs, warning });
        });
    }

    pub fn trigger_tree_fetch(
        &mut self,
        library: &LibraryManager,
        pack: CommunityPack,
        force_refresh: bool,
    ) {
        self.loading_tree = true;
        self.tree_error = None;
        if force_refresh {
            self.thumb_failed.clear();
        }
        let data_dir = library.data_dir().to_path_buf();
        let tx = self.tx.clone();
        let pack_id = pack.id.clone();
        std::thread::spawn(move || {
            let result = fetch_pack_wallpapers(&data_dir, &pack, force_refresh)
                .map_err(|e| e.to_string());
            let _ = tx.send(CommunityEvent::TreeLoaded { pack_id, result });
        });
    }

    pub fn trigger_add_repo(&mut self) {
        let raw_url = self.repo_input.trim().to_string();
        if raw_url.is_empty() || self.resolving_repo {
            return;
        }
        let root_path = self.root_path_input.trim().to_string();
        self.resolving_repo = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result =
                resolve_custom_github_repo(&raw_url, &root_path).map_err(|e| e.to_string());
            let _ = tx.send(CommunityEvent::CustomRepoResolved { result });
        });
    }

    pub fn trigger_download(
        &mut self,
        library: &LibraryManager,
        wallpaper: CommunityWallpaper,
        goal: DownloadGoal,
    ) {
        let key = wallpaper_key(&wallpaper);
        if self.downloading_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.downloading_key = Some(key);
        self.status_notice = Some((
            format!("Downloading {}…", clean_display_title(&wallpaper.name)),
            false,
        ));
        let data_dir = library.data_dir().to_path_buf();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result =
                download_wallpaper_cached(&data_dir, &wallpaper).map_err(|e| e.to_string());
            let _ = tx.send(CommunityEvent::WallpaperDownloaded {
                wallpaper,
                result,
                goal,
            });
        });
    }

    pub fn enqueue_remote_image_thumb(&mut self, data_dir: &Path, item: &CommunityWallpaper) {
        if item.media_type != MediaType::Image {
            return;
        }
        let key = wallpaper_key(item);
        if self.thumb_pending.contains(&key) || self.thumb_failed.contains(&key) {
            return;
        }
        self.thumb_pending.insert(key);
        self.image_thumb_pool.push(ThumbJob::RemoteImage {
            data_dir: data_dir.to_path_buf(),
            item: item.clone(),
        });
    }

    pub fn enqueue_remote_video_thumb(&mut self, data_dir: &Path, item: &CommunityWallpaper) {
        if item.media_type != MediaType::Video {
            return;
        }
        let key = wallpaper_key(item);
        if self.thumb_pending.contains(&key) || self.thumb_failed.contains(&key) {
            return;
        }
        self.thumb_pending.insert(key);
        self.video_thumb_pool.push(ThumbJob::RemoteVideo {
            data_dir: data_dir.to_path_buf(),
            item: item.clone(),
        });
    }

    pub fn enqueue_cached_video_thumb(
        &mut self,
        data_dir: &Path,
        item: &CommunityWallpaper,
        cached_path: &Path,
    ) {
        if item.media_type != MediaType::Video {
            return;
        }
        let key = wallpaper_key(item);
        if self.thumb_pending.contains(&key) || self.thumb_failed.contains(&key) {
            return;
        }
        self.thumb_pending.insert(key);
        self.video_thumb_pool.push(ThumbJob::CachedVideo {
            data_dir: data_dir.to_path_buf(),
            item: item.clone(),
            cached_path: cached_path.to_path_buf(),
        });
    }

    pub fn has_pending_thumbs(&self) -> bool {
        !self.thumb_pending.is_empty()
    }

    pub fn drain_events(&mut self, library: &LibraryManager) -> Vec<CommunityEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            match &ev {
                CommunityEvent::ManifestLoaded { packs, .. } => {
                    self.loading_manifest = false;
                    if !packs.is_empty() {
                        self.packs = packs.clone();
                        if self.selected_pack().is_none() {
                            self.selected_pack_id = self.packs.first().map(|p| p.id.clone());
                            if let Some(pack) = self.selected_pack().cloned() {
                                self.trigger_tree_fetch(library, pack, false);
                            }
                        }
                    }
                }
                CommunityEvent::TreeLoaded { pack_id, result } => {
                    if self.selected_pack_id.as_deref() == Some(pack_id.as_str()) {
                        self.loading_tree = false;
                        match result {
                            Ok(list) => {
                                self.items = list.clone();
                                self.tree_error = None;
                                let still_present = self.selected_wallpaper.as_ref().is_some_and(|sel| {
                                    let k = wallpaper_key(sel);
                                    list.iter().any(|w| wallpaper_key(w) == k)
                                });
                                if !still_present {
                                    self.selected_wallpaper = list.first().cloned();
                                }
                            }
                            Err(err) => {
                                self.items.clear();
                                self.tree_error = Some(err.clone());
                            }
                        }
                    }
                }
                CommunityEvent::CustomRepoResolved { result } => {
                    self.resolving_repo = false;
                    match result {
                        Ok(pack) => {
                            if let Some(existing) =
                                self.packs.iter_mut().find(|p| p.id == pack.id)
                            {
                                *existing = pack.clone();
                            } else {
                                self.packs.push(pack.clone());
                            }
                            let _ = save_custom_packs(library.data_dir(), &self.packs);
                            self.selected_pack_id = Some(pack.id.clone());
                            self.selected_category = None;
                            self.selected_wallpaper = None;
                            self.repo_input.clear();
                            self.root_path_input.clear();
                            self.show_custom_repo_bar = false;
                            self.status_notice =
                                Some((format!("Added {}", pack.name), false));
                            self.trigger_tree_fetch(library, pack.clone(), true);
                        }
                        Err(err) => {
                            self.status_notice =
                                Some((format!("Repo error: {err}"), true));
                        }
                    }
                }
                CommunityEvent::WallpaperDownloaded {
                    wallpaper,
                    result,
                    ..
                } => {
                    self.downloading_key = None;
                    match result {
                        Ok(_) => {
                            self.status_notice = Some((
                                format!("Ready: {}", clean_display_title(&wallpaper.name)),
                                false,
                            ));
                        }
                        Err(err) => {
                            self.status_notice =
                                Some((format!("Download failed: {err}"), true));
                        }
                    }
                }
                CommunityEvent::ThumbReady { key, ok } => {
                    self.thumb_pending.remove(key);
                    if !ok {
                        self.thumb_failed.insert(key.clone());
                    }
                }
            }
            out.push(ev);
        }
        out
    }

    pub fn media_counts(&self) -> (usize, usize, usize) {
        let total = self.items.len();
        let images = self
            .items
            .iter()
            .filter(|i| i.media_type == MediaType::Image)
            .count();
        let videos = total.saturating_sub(images);
        (total, images, videos)
    }

    pub fn filtered_items(&self, search: &str) -> Vec<CommunityWallpaper> {
        let q = search.trim().to_ascii_lowercase();
        self.items
            .iter()
            .filter(|item| match self.media_filter {
                CommunityMediaFilter::All => true,
                CommunityMediaFilter::Images => item.media_type == MediaType::Image,
                CommunityMediaFilter::Videos => item.media_type == MediaType::Video,
            })
            .filter(|item| match &self.selected_category {
                Some(cat) => &item.category == cat,
                None => true,
            })
            .filter(|item| {
                if q.is_empty() {
                    true
                } else {
                    item.name.to_ascii_lowercase().contains(&q)
                        || item.category.to_ascii_lowercase().contains(&q)
                }
            })
            .cloned()
            .collect()
    }
}

fn run_thumb_worker(pool: &ThumbQueue, tx: &mpsc::Sender<CommunityEvent>) {
    loop {
        let job = {
            let Ok(mut guard) = pool.queue.lock() else {
                return;
            };
            while guard.is_empty() && !pool.stop.load(Ordering::Acquire) {
                let Ok(next) = pool.cv.wait(guard) else {
                    return;
                };
                guard = next;
            }
            if pool.stop.load(Ordering::Acquire) {
                return;
            }
            guard.pop_front()
        };

        let Some(job) = job else {
            continue;
        };

        let (key, ok) = match job {
            ThumbJob::RemoteImage { data_dir, item } => {
                let key = wallpaper_key(&item);
                let ok = fetch_or_create_image_thumbnail(&data_dir, &item).is_ok();
                (key, ok)
            }
            ThumbJob::RemoteVideo { data_dir, item } => {
                let key = wallpaper_key(&item);
                let ok = fetch_or_create_video_thumbnail(&data_dir, &item).is_ok();
                (key, ok)
            }
            ThumbJob::CachedVideo {
                data_dir,
                item,
                cached_path,
            } => {
                let key = wallpaper_key(&item);
                let ok = ensure_cached_video_thumbnail(&data_dir, &item, &cached_path).is_ok();
                (key, ok)
            }
        };
        let _ = tx.send(CommunityEvent::ThumbReady { key, ok });
    }
}

pub enum CommunityInspectorAction {
    Download {
        wallpaper: CommunityWallpaper,
        goal: DownloadGoal,
    },
    ImportAndApplyCached {
        wallpaper: CommunityWallpaper,
        cached_path: PathBuf,
        auto_apply: bool,
    },
    SelectLocalItem(String),
    ApplyLocalItem(String),
    OpenGithubUrl(String),
}

pub fn wallpaper_key(w: &CommunityWallpaper) -> String {
    format!("{}:{}", w.pack_id, w.rel_path)
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "Remote".to_string();
    }
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{:.0} KB", (bytes as f64 / KB).max(1.0))
    }
}

/// Opens a strictly validated `https://github.com/...` URL directly without invoking a shell.
pub fn open_github_url_safely(url: &str) -> Result<(), String> {
    if !validate_github_web_url(url) {
        return Err("Blocked non-GitHub URL".to_string());
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("failed to open browser: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("explorer.exe")
            .arg(url)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("failed to open browser: {e}"))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = url;
        Err("Opening external URLs is not supported on this OS".to_string())
    }
}

pub enum CommunityGridAction {
    None,
    Select(CommunityWallpaper),
    Download {
        wallpaper: CommunityWallpaper,
        goal: DownloadGoal,
    },
    ImportCached {
        wallpaper: CommunityWallpaper,
        cached_path: PathBuf,
        auto_apply: bool,
    },
    SelectLocal(String),
    ApplyLocal(String),
    RefreshSelectedPack,
    SyncManifest,
    RemoveCustomPack(String),
    OpenUrl(String),
}

pub fn draw_community_panel(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    community: &mut CommunityState,
    library: &LibraryManager,
    search: &str,
    texture_lookup: &mut dyn FnMut(&egui::Context, &Path) -> Option<egui::TextureId>,
) -> CommunityGridAction {
    let mut action = CommunityGridAction::None;

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(BG_WINDOW)
                .inner_margin(Margin::same(16)),
        )
        .show(ui, |ui| {
            // Compact 2-row Community toolbar:
            // Row 1: Pack switcher + All/Images/Videos filters + Refresh / + Custom Repo / Share.
            // Row 2: Sleek attribution strip ("Curated by @owner · GitHub >") + folder chips (if >1).
            let (total_n, img_n, vid_n) = community.media_counts();
            let categories = extract_categories(&community.items);
            if categories.len() <= 1 && community.selected_category.is_some() {
                community.selected_category = None;
            }

            egui::Frame::new()
                .fill(BG_PANEL)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(UI_CARD_RADIUS))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    // Row 1: Pack pills + Media filters on left, Sync / Custom Repo / Share on right.
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        for pack in &community.packs {
                            let active =
                                community.selected_pack_id.as_deref() == Some(pack.id.as_str());
                            let label = if pack.user_added {
                                format!("{} (Custom)", pack.name)
                            } else {
                                pack.name.clone()
                            };
                            if draw_choice_pill(ui, &label, active, egui::vec2(0.0, 26.0))
                                && !active
                            {
                                community.selected_pack_id = Some(pack.id.clone());
                                community.selected_category = None;
                                community.selected_wallpaper = None;
                                community.status_notice = None;
                                if let Some(cached) = load_cached_pack_tree(library.data_dir(), pack)
                                {
                                    community.items = cached;
                                    community.loading_tree = false;
                                    community.tree_error = None;
                                    community.selected_wallpaper = community.items.first().cloned();
                                } else {
                                    action = CommunityGridAction::RefreshSelectedPack;
                                }
                            }
                            if pack.user_added && active {
                                let del_btn = egui::Button::new(
                                    RichText::new("×").size(12.0).color(DANGER_RED),
                                )
                                .fill(DANGER_RED_BG)
                                .stroke(Stroke::new(1.0, DANGER_RED))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(egui::vec2(24.0, 26.0));
                                if ui
                                    .add(del_btn)
                                    .on_hover_text("Remove custom repository")
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    action =
                                        CommunityGridAction::RemoveCustomPack(pack.id.clone());
                                }
                            }
                        }

                        if total_n > 0 {
                            ui.separator();
                            for (mf, label) in [
                                (CommunityMediaFilter::All, format!("All {total_n}")),
                                (CommunityMediaFilter::Images, format!("Images {img_n}")),
                                (CommunityMediaFilter::Videos, format!("Videos {vid_n}")),
                            ] {
                                let active = community.media_filter == mf;
                                if draw_choice_pill(ui, &label, active, egui::vec2(0.0, 26.0))
                                    && !active
                                {
                                    community.media_filter = mf;
                                }
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if let Some(pack) = community.selected_pack() {
                                let share_btn = egui::Button::new(
                                    RichText::new("Share")
                                        .size(12.0)
                                        .color(ACCENT_CYAN_TEXT),
                                )
                                .fill(ACCENT_CYAN_TINT)
                                .stroke(Stroke::new(1.0, ACCENT_CYAN))
                                .corner_radius(CornerRadius::same(7))
                                .min_size(egui::vec2(62.0, 26.0));
                                if ui
                                    .add(share_btn)
                                    .on_hover_text(
                                        "Share this pack with the community via a GitHub issue",
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    action =
                                        CommunityGridAction::OpenUrl(build_share_issue_url(pack));
                                }
                            }

                            let toggle_active = community.show_custom_repo_bar;
                            if draw_choice_pill(
                                ui,
                                "+ Custom Repo",
                                toggle_active,
                                egui::vec2(0.0, 26.0),
                            ) {
                                community.show_custom_repo_bar = !community.show_custom_repo_bar;
                            }

                            let refresh_txt =
                                if community.loading_tree || community.loading_manifest {
                                    "Syncing…"
                                } else {
                                    "Refresh"
                                };
                            let refresh_btn = egui::Button::new(
                                RichText::new(refresh_txt).size(12.0).color(TEXT_PRIMARY),
                            )
                            .fill(BG_CARD)
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(72.0, 26.0));
                            if ui
                                .add_enabled(
                                    !community.loading_tree && !community.loading_manifest,
                                    refresh_btn,
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = CommunityGridAction::SyncManifest;
                            }
                        });
                    });

                    // Expandable inline custom repo bar (only visible when "+ Custom Repo" is toggled).
                    if community.show_custom_repo_bar {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let repo_resp = ui.add(
                                egui::TextEdit::singleline(&mut community.repo_input)
                                    .hint_text("https://github.com/owner/repo")
                                    .desired_width((ui.available_width() - 230.0).max(150.0)),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut community.root_path_input)
                                    .hint_text("Folder (optional)")
                                    .desired_width(115.0),
                            );
                            let enter_submit = repo_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let add_btn = egui::Button::new(
                                RichText::new(if community.resolving_repo {
                                    "Adding…"
                                } else {
                                    "Browse Repo"
                                })
                                .strong()
                                .size(12.0)
                                .color(CTA_TEXT),
                            )
                            .fill(CTA_FILL)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(96.0, 26.0));
                            if (ui
                                .add_enabled(!community.resolving_repo, add_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                                || enter_submit)
                                && !community.repo_input.trim().is_empty()
                            {
                                community.trigger_add_repo();
                            }
                        });
                    }

                    // Row 2: Compact muted attribution strip (+ subfolder chips when >1 folder).
                    if let Some(pack) = community.selected_pack().cloned() {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                            ui.label(
                                RichText::new(format!("Curated by @{}", pack.owner))
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );
                            let gh_btn = egui::Button::new(
                                RichText::new("GitHub >")
                                    .size(11.5)
                                    .color(ACCENT_CYAN_TEXT),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE);
                            if ui
                                .add(gh_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = CommunityGridAction::OpenUrl(pack.repo_url.clone());
                            }
                            if !pack.description.is_empty() {
                                ui.label(
                                    RichText::new(format!("· {}", pack.description))
                                        .size(11.5)
                                        .color(TEXT_MUTED),
                                );
                            }

                            if categories.len() > 1 {
                                ui.separator();
                                let all_cats = community.selected_category.is_none();
                                if draw_choice_pill(
                                    ui,
                                    "All Folders",
                                    all_cats,
                                    egui::vec2(0.0, 22.0),
                                ) && !all_cats
                                {
                                    community.selected_category = None;
                                }
                                for cat in &categories {
                                    let count = community
                                        .items
                                        .iter()
                                        .filter(|i| &i.category == cat)
                                        .count();
                                    let active = community.selected_category.as_deref()
                                        == Some(cat.as_str());
                                    if draw_choice_pill(
                                        ui,
                                        &format!("{cat} ({count})"),
                                        active,
                                        egui::vec2(0.0, 22.0),
                                    ) {
                                        community.selected_category = Some(cat.clone());
                                    }
                                }
                            }
                        });
                    }
                });

            ui.add_space(12.0);

            if community.loading_tree && community.items.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new("Fetching wallpaper list from GitHub…")
                            .size(14.0)
                            .color(TEXT_MUTED),
                    );
                });
                return;
            }

            if let Some(err) = &community.tree_error {
                if community.items.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(RichText::new(err).size(13.0).color(DANGER_RED));
                    });
                    return;
                }
            }

            let visible = community.filtered_items(search);
            if visible.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new("No wallpapers match the selected filter or search.")
                            .size(13.5)
                            .color(TEXT_MUTED),
                    );
                });
                return;
            }

            let show_category_in_sub = extract_categories(&community.items).len() > 1;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let avail_w = ui.available_width();
                    let (cols, card_w, preview_h) = compute_grid_columns(avail_w);

                    for row in visible.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = UI_CARD_GAP;
                            for item in row {
                                let card_action = draw_community_card(
                                    ui,
                                    ctx,
                                    community,
                                    library,
                                    item,
                                    card_w,
                                    preview_h,
                                    show_category_in_sub,
                                    texture_lookup,
                                );
                                if !matches!(card_action, CommunityGridAction::None) {
                                    action = card_action;
                                }
                            }
                        });
                        ui.add_space(UI_CARD_GAP);
                    }
                });
        });

    action
}

#[allow(clippy::too_many_arguments)]
fn draw_community_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    community: &mut CommunityState,
    library: &LibraryManager,
    item: &CommunityWallpaper,
    card_w: f32,
    preview_h: f32,
    show_category: bool,
    texture_lookup: &mut dyn FnMut(&egui::Context, &Path) -> Option<egui::TextureId>,
) -> CommunityGridAction {
    let mut action = CommunityGridAction::None;
    let cached_path =
        safe_cached_wallpaper_path(library.data_dir(), &item.pack_id, &item.rel_path).ok();
    let is_cached = cached_path.as_ref().is_some_and(|p| p.is_file());
    let thumb_path =
        safe_community_thumb_path(library.data_dir(), &item.pack_id, &item.rel_path).ok();
    let has_thumb = thumb_path.as_ref().is_some_and(|p| p.is_file());

    let imported_item = cached_path.as_ref().and_then(|cp| {
        let cp_canon = std::fs::canonicalize(cp).unwrap_or_else(|_| cp.clone());
        library
            .store
            .items
            .iter()
            .find(|lib_item| lib_item.source_path == cp_canon || &lib_item.source_path == cp)
    });

    let is_selected = community
        .selected_wallpaper
        .as_ref()
        .is_some_and(|s| wallpaper_key(s) == wallpaper_key(item));
    let is_downloading =
        community.downloading_key.as_deref() == Some(wallpaper_key(item).as_str());

    let footer_h = 84.0;
    let card_h = preview_h + footer_h;
    let (card_rect, card_resp) =
        ui.allocate_exact_size(egui::vec2(card_w, card_h), egui::Sense::click());

    // Lazily schedule thumbnail work ONLY for cards visible in the scroll viewport.
    if ui.is_rect_visible(card_rect.expand(120.0)) && imported_item.is_none() && !has_thumb {
        match item.media_type {
            MediaType::Image => {
                community.enqueue_remote_image_thumb(library.data_dir(), item);
            }
            MediaType::Video if is_cached => {
                if let Some(cp) = &cached_path {
                    community.enqueue_cached_video_thumb(library.data_dir(), item, cp);
                }
            }
            MediaType::Video => {
                community.enqueue_remote_video_thumb(library.data_dir(), item);
            }
        }
    }

    let hovered = card_resp.hovered();
    let hover_t = ctx.animate_bool(card_resp.id.with("comm_hover"), hovered);
    let card_fill = if hover_t > 0.0 {
        BG_CARD_HOVER
    } else {
        BG_CARD
    };
    let (border_w, border_col) = if is_selected {
        (2.0, ACCENT_CYAN)
    } else {
        (1.0, BORDER_SUBTLE)
    };
    ui.painter()
        .rect_filled(card_rect, CornerRadius::same(10), card_fill);

    let thumb_rect = egui::Rect::from_min_size(
        card_rect.min + egui::vec2(4.0, 4.0),
        egui::vec2(card_w - 8.0, preview_h - 4.0),
    );
    ui.painter()
        .rect_filled(thumb_rect, CornerRadius::same(8), BG_TRACK);

    let rendered_tex = imported_item
        .and_then(|lib_item| texture_lookup(ctx, &lib_item.thumb_ascii_path))
        .or_else(|| {
            if has_thumb {
                thumb_path.as_ref().and_then(|tp| texture_lookup(ctx, tp))
            } else {
                None
            }
        });

    if let Some(tex) = rendered_tex {
        let mut thumb_ui = ui.new_child(egui::UiBuilder::new().max_rect(thumb_rect));
        thumb_ui.add(
            egui::Image::new((tex, thumb_rect.size())).corner_radius(CornerRadius::same(8)),
        );
    } else {
        let placeholder = if community.thumb_pending.contains(&wallpaper_key(item)) {
            "Loading preview…"
        } else {
            match item.media_type {
                MediaType::Image => "Preview",
                MediaType::Video => ">> LOOP VIDEO <<",
            }
        };
        ui.painter().text(
            thumb_rect.center() - egui::vec2(0.0, 6.0),
            egui::Align2::CENTER_CENTER,
            placeholder,
            egui::FontId::monospace(12.0),
            ACCENT_CYAN_TEXT,
        );
        ui.painter().text(
            thumb_rect.center() + egui::vec2(0.0, 12.0),
            egui::Align2::CENTER_CENTER,
            format_bytes(item.size_bytes),
            egui::FontId::proportional(11.0),
            TEXT_MUTED,
        );
    }

    let badge = match item.media_type {
        MediaType::Image => "IMG",
        MediaType::Video => "VID",
    };
    paint_overlay_pill(
        ui.painter(),
        thumb_rect.min + egui::vec2(8.0, 8.0),
        badge,
        Color32::from_rgba_unmultiplied(9, 9, 11, 205),
        BORDER_SUBTLE,
        TEXT_PRIMARY,
    );

    if is_downloading {
        paint_overlay_pill_right(
            ui.painter(),
            thumb_rect.max.x - 8.0,
            thumb_rect.min.y + 8.0,
            "DOWNLOADING",
            ACCENT_CYAN_TINT,
            ACCENT_CYAN,
            ACCENT_CYAN_TEXT,
        );
    } else if imported_item.is_some() {
        paint_overlay_pill_right(
            ui.painter(),
            thumb_rect.max.x - 8.0,
            thumb_rect.min.y + 8.0,
            "INSTALLED",
            ACCENT_CYAN_TINT,
            ACCENT_CYAN,
            ACCENT_CYAN_TEXT,
        );
    } else if is_cached {
        paint_overlay_pill_right(
            ui.painter(),
            thumb_rect.max.x - 8.0,
            thumb_rect.min.y + 8.0,
            "CACHED",
            ACCENT_CYAN_TINT,
            ACCENT_CYAN,
            ACCENT_CYAN_TEXT,
        );
    }

    let footer_rect = egui::Rect::from_min_max(
        egui::pos2(card_rect.min.x + 10.0, card_rect.min.y + preview_h + 4.0),
        egui::pos2(card_rect.max.x - 10.0, card_rect.max.y - 8.0),
    );
    let mut footer_ui = ui.new_child(egui::UiBuilder::new().max_rect(footer_rect));
    footer_ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.add(
            egui::Label::new(
                RichText::new(clean_display_title(&item.name))
                    .strong()
                    .size(12.5)
                    .color(TEXT_PRIMARY),
            )
            .truncate(),
        );
        let subtitle = if show_category {
            format!("{} · {}", item.category, format_bytes(item.size_bytes))
        } else {
            format!(
                "{} · {}",
                if item.media_type == MediaType::Video {
                    "Video"
                } else {
                    "Image"
                },
                format_bytes(item.size_bytes)
            )
        };
        ui.add(
            egui::Label::new(RichText::new(subtitle).size(11.0).color(TEXT_MUTED)).truncate(),
        );
        ui.add_space(2.0);
        if is_downloading {
            let btn = egui::Button::new(
                RichText::new("Downloading…")
                    .size(11.5)
                    .color(ACCENT_CYAN_TEXT),
            )
            .fill(ACCENT_CYAN_TINT)
            .stroke(Stroke::new(1.0, ACCENT_CYAN))
            .corner_radius(CornerRadius::same(6))
            .min_size(egui::vec2(ui.available_width(), 24.0));
            let _ = ui.add_enabled(false, btn);
        } else if let Some(lib_item) = imported_item {
            let row_ws = split_row_widths(ui.available_width(), 2, 6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let apply_btn = egui::Button::new(
                    RichText::new("Apply")
                        .strong()
                        .size(11.5)
                        .color(CTA_TEXT),
                )
                .fill(CTA_FILL)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(row_ws[0], 24.0));
                if ui
                    .add(apply_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    action = CommunityGridAction::ApplyLocal(lib_item.id.clone());
                }

                let lib_btn = egui::Button::new(
                    RichText::new("In Library")
                        .size(11.5)
                        .color(TEXT_PRIMARY),
                )
                .fill(BG_PANEL)
                .stroke(Stroke::new(1.0, BORDER_HOVER))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(row_ws[1], 24.0));
                if ui
                    .add(lib_btn)
                    .on_hover_text("Open this wallpaper in your Library")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    action = CommunityGridAction::SelectLocal(lib_item.id.clone());
                }
            });
        } else {
            let btn_label = if is_cached {
                "Import & Apply"
            } else {
                "Download & Apply"
            };
            let btn = egui::Button::new(
                RichText::new(btn_label)
                    .size(11.5)
                    .color(ACCENT_CYAN_TEXT),
            )
            .fill(ACCENT_CYAN_TINT)
            .stroke(Stroke::new(1.0, ACCENT_CYAN))
            .corner_radius(CornerRadius::same(6))
            .min_size(egui::vec2(ui.available_width(), 24.0));
            if ui
                .add(btn)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                if is_cached {
                    if let Some(cp) = cached_path.clone() {
                        action = CommunityGridAction::ImportCached {
                            wallpaper: item.clone(),
                            cached_path: cp,
                            auto_apply: true,
                        };
                    }
                } else {
                    action = CommunityGridAction::Download {
                        wallpaper: item.clone(),
                        goal: DownloadGoal::ImportAndApply,
                    };
                }
            }
        }
    });

    ui.painter().rect_stroke(
        card_rect,
        CornerRadius::same(10),
        Stroke::new(border_w, border_col),
        egui::StrokeKind::Inside,
    );

    if card_resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        && matches!(action, CommunityGridAction::None)
    {
        action = CommunityGridAction::Select(item.clone());
    }

    action
}

pub fn draw_community_inspector(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    community: &mut CommunityState,
    library: &LibraryManager,
    texture_lookup: &mut dyn FnMut(&egui::Context, &Path) -> Option<egui::TextureId>,
) -> Option<CommunityInspectorAction> {
    if community.selected_wallpaper.is_none() && !community.items.is_empty() {
        community.selected_wallpaper = community.items.first().cloned();
    }

    let mut action = None;
    let Some(item) = community.selected_wallpaper.clone() else {
        egui::Panel::right("community_inspector")
            .exact_size(350.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(BG_PANEL)
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                ui.set_min_width(310.0);
                draw_section_heading(ui, "COMMUNITY PACKS");
                ui.add_space(10.0);
                ui.label(
                    RichText::new(
                        "Browse community wallpaper packs synced directly from GitHub.",
                    )
                    .size(13.0)
                    .color(TEXT_MUTED),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Wallpapers download only on demand and cache locally for offline use.",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            });
        return None;
    };

    let cached_path =
        safe_cached_wallpaper_path(library.data_dir(), &item.pack_id, &item.rel_path).ok();
    let is_cached = cached_path.as_ref().is_some_and(|p| p.is_file());
    let thumb_path =
        safe_community_thumb_path(library.data_dir(), &item.pack_id, &item.rel_path).ok();
    let has_thumb = thumb_path.as_ref().is_some_and(|p| p.is_file());
    let imported_item = cached_path.as_ref().and_then(|cp| {
        let cp_canon = std::fs::canonicalize(cp).unwrap_or_else(|_| cp.clone());
        library
            .store
            .items
            .iter()
            .find(|lib_item| lib_item.source_path == cp_canon || &lib_item.source_path == cp)
    });
    let is_downloading =
        community.downloading_key.as_deref() == Some(wallpaper_key(&item).as_str());
    let pack = community.packs.iter().find(|p| p.id == item.pack_id).cloned();

    if imported_item.is_none() && !has_thumb {
        if item.media_type == MediaType::Image {
            community.enqueue_remote_image_thumb(library.data_dir(), &item);
        } else if is_cached {
            if let Some(cp) = &cached_path {
                community.enqueue_cached_video_thumb(library.data_dir(), &item, cp);
            }
        } else {
            community.enqueue_remote_video_thumb(library.data_dir(), &item);
        }
    }

    egui::Panel::right("community_inspector")
        .exact_size(350.0)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(BG_PANEL)
                .inner_margin(Margin::same(16))
                .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
        )
        .show(ui, |ui| {
            ui.set_min_width(310.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let display_title = clean_display_title(&item.name);
                    let badge_label = match item.media_type {
                        MediaType::Image => "IMG",
                        MediaType::Video => "VID",
                    };
                    ui.horizontal(|ui| {
                        let badge_reserve = 52.0;
                        let title_w = (ui.available_width() - badge_reserve).max(80.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(title_w, 24.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&display_title)
                                            .strong()
                                            .size(16.0)
                                            .color(TEXT_PRIMARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&item.name);
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            draw_pill_badge(
                                ui,
                                badge_label,
                                BG_CARD,
                                BORDER_SUBTLE,
                                ACCENT_CYAN_TEXT,
                                true,
                            );
                        });
                    });
                    ui.add_space(10.0);

                    let preview_w = ui.available_width().max(296.0);
                    let preview_h = (preview_w * 9.0 / 16.0).round().max(168.0);
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(preview_w, preview_h),
                        egui::Sense::hover(),
                    );
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(UI_CARD_RADIUS), BG_TRACK);

                    let preview_tex = imported_item
                        .and_then(|lib_item| texture_lookup(ctx, &lib_item.thumb_ascii_path))
                        .or_else(|| {
                            if has_thumb {
                                thumb_path.as_ref().and_then(|tp| texture_lookup(ctx, tp))
                            } else {
                                None
                            }
                        });

                    if let Some(tex) = preview_tex {
                        let mut pui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                        pui.add_sized(
                            rect.size(),
                            egui::Image::new((tex, rect.size()))
                                .fit_to_exact_size(rect.size())
                                .corner_radius(CornerRadius::same(UI_CARD_RADIUS)),
                        );
                    } else {
                        let msg = if community.thumb_pending.contains(&wallpaper_key(&item)) {
                            "Loading thumbnail preview…"
                        } else if item.media_type == MediaType::Video {
                            "Click Preview below to download\n& extract frame 0"
                        } else {
                            "On-Demand Remote Wallpaper\n(Click below to download & cache)"
                        };
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            msg,
                            egui::FontId::proportional(12.5),
                            TEXT_MUTED,
                        );
                    }
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(UI_CARD_RADIUS),
                        Stroke::new(1.0, BORDER_SUBTLE),
                        egui::StrokeKind::Inside,
                    );

                    ui.add_space(12.0);
                    draw_section_heading(ui, "DETAILS");
                    ui.add_space(6.0);

                    egui::Frame::new()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let type_str = if item.media_type == MediaType::Video {
                                "Looping Video"
                            } else {
                                "Static Image"
                            };
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(type_str).size(12.0).color(TEXT_PRIMARY));
                                ui.label(
                                    RichText::new(format!("· {}", format_bytes(item.size_bytes)))
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                );
                                if item.category != "Misc" {
                                    ui.label(
                                        RichText::new(format!("· {}", item.category))
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                    );
                                }
                            });

                            ui.add_space(6.0);
                            let (status_lbl, status_bg, status_border, status_fg) =
                                if is_downloading {
                                    (
                                        "Downloading…",
                                        ACCENT_CYAN_TINT,
                                        ACCENT_CYAN,
                                        ACCENT_CYAN_TEXT,
                                    )
                                } else if imported_item.is_some() {
                                    (
                                        "Installed in Library",
                                        ACCENT_CYAN_TINT,
                                        ACCENT_CYAN,
                                        ACCENT_CYAN_TEXT,
                                    )
                                } else if is_cached {
                                    (
                                        "Cached Offline",
                                        ACCENT_CYAN_TINT,
                                        ACCENT_CYAN,
                                        ACCENT_CYAN_TEXT,
                                    )
                                } else {
                                    ("On-Demand Remote", BG_PANEL, BORDER_SUBTLE, TEXT_MUTED)
                                };
                            ui.horizontal(|ui| {
                                draw_pill_badge(
                                    ui,
                                    status_lbl,
                                    status_bg,
                                    status_border,
                                    status_fg,
                                    false,
                                );
                                if let Some(p) = &pack {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("GitHub >")
                                                            .size(11.5)
                                                            .color(ACCENT_CYAN_TEXT),
                                                    )
                                                    .fill(BG_PANEL)
                                                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                                                    .corner_radius(CornerRadius::same(6)),
                                                )
                                                .on_hover_text(&p.repo_url)
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                action =
                                                    Some(CommunityInspectorAction::OpenGithubUrl(
                                                        p.repo_url.clone(),
                                                    ));
                                            }
                                        },
                                    );
                                }
                            });
                            if let Some(p) = &pack {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!("Source: @{}", p.owner))
                                        .size(11.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                        });

                    if let Some((notice, is_err)) = &community.status_notice {
                        ui.add_space(8.0);
                        let (bg, border, fg) = if *is_err {
                            (DANGER_RED_BG, DANGER_RED, Color32::from_rgb(252, 165, 165))
                        } else {
                            (ACCENT_CYAN_TINT, ACCENT_CYAN, ACCENT_CYAN_TEXT)
                        };
                        egui::Frame::new()
                            .fill(bg)
                            .stroke(Stroke::new(1.0, border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(notice).small().color(fg));
                            });
                    }

                    ui.add_space(14.0);
                    let avail_w = ui.available_width();
                    if let Some(lib_item) = imported_item {
                        let apply_btn = egui::Button::new(
                            RichText::new("Apply Now")
                                .strong()
                                .size(14.0)
                                .color(CTA_TEXT),
                        )
                        .fill(CTA_FILL)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(avail_w, 40.0));
                        if ui
                            .add(apply_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            action = Some(CommunityInspectorAction::ApplyLocalItem(
                                lib_item.id.clone(),
                            ));
                        }
                        ui.add_space(8.0);
                        let open_btn = egui::Button::new(
                            RichText::new("Open in Library")
                                .size(13.0)
                                .color(TEXT_PRIMARY),
                        )
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(avail_w, 34.0));
                        if ui
                            .add(open_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            action = Some(CommunityInspectorAction::SelectLocalItem(
                                lib_item.id.clone(),
                            ));
                        }
                    } else if is_cached {
                        if let Some(cp) = cached_path {
                            let apply_btn = egui::Button::new(
                                RichText::new("Import & Apply")
                                    .strong()
                                    .size(14.0)
                                    .color(CTA_TEXT),
                            )
                            .fill(CTA_FILL)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(egui::vec2(avail_w, 40.0));
                            if ui
                                .add(apply_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = Some(CommunityInspectorAction::ImportAndApplyCached {
                                    wallpaper: item.clone(),
                                    cached_path: cp.clone(),
                                    auto_apply: true,
                                });
                            }
                            ui.add_space(8.0);
                            let imp_btn = egui::Button::new(
                                RichText::new("Import to Library")
                                    .size(13.0)
                                    .color(TEXT_PRIMARY),
                            )
                            .fill(BG_CARD)
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(egui::vec2(avail_w, 34.0));
                            if ui
                                .add(imp_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = Some(CommunityInspectorAction::ImportAndApplyCached {
                                    wallpaper: item,
                                    cached_path: cp,
                                    auto_apply: false,
                                });
                            }
                        }
                    } else {
                        let apply_btn = egui::Button::new(
                            RichText::new(if is_downloading {
                                "Downloading…"
                            } else {
                                "Download & Apply"
                            })
                            .strong()
                            .size(14.0)
                            .color(CTA_TEXT),
                        )
                        .fill(CTA_FILL)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(avail_w, 40.0));
                        if ui
                            .add_enabled(!is_downloading, apply_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            action = Some(CommunityInspectorAction::Download {
                                wallpaper: item.clone(),
                                goal: DownloadGoal::ImportAndApply,
                            });
                        }

                        ui.add_space(8.0);
                        let dl_btn = egui::Button::new(
                            RichText::new(if is_downloading {
                                "Downloading to Library…"
                            } else {
                                "Download to Library"
                            })
                            .size(13.0)
                            .color(TEXT_PRIMARY),
                        )
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(avail_w, 34.0));
                        if ui
                            .add_enabled(!is_downloading, dl_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            action = Some(CommunityInspectorAction::Download {
                                wallpaper: item.clone(),
                                goal: DownloadGoal::ImportOnly,
                            });
                        }

                        if item.media_type == MediaType::Video && !has_thumb {
                            ui.add_space(8.0);
                            let prev_btn = egui::Button::new(
                                RichText::new(if is_downloading {
                                    "Caching Video…"
                                } else {
                                    "Preview Video Frame"
                                })
                                .size(13.0)
                                .color(ACCENT_CYAN_TEXT),
                            )
                            .fill(ACCENT_CYAN_TINT)
                            .stroke(Stroke::new(1.0, ACCENT_CYAN))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(egui::vec2(avail_w, 34.0));
                            if ui
                                .add_enabled(!is_downloading, prev_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = Some(CommunityInspectorAction::Download {
                                    wallpaper: item,
                                    goal: DownloadGoal::PreviewOnly,
                                });
                            }
                        }
                    }
                });
        });

    action
}
