use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use core_render::{
    detect_power_state, CellSize, ColorMode, PerformanceMode, PowerState, RgbaFrame, StylePreset,
    TransitionPreviewRenderer, TransitionType,
};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
#[cfg(target_os = "linux")]
use library::GpuBackend;
use library::{
    cached_available_update, check_for_updates_now, dismiss_update_tag,
    ensure_starter_wallpapers, needs_daily_update_check, save_custom_packs, validate_release_url,
    AvailableUpdate, DetailPreset, LibraryItem, LibraryManager, ManualOverrides, MediaType,
};

use crate::apply::apply_wallpaper;
use crate::community_ui::{
    draw_community_inspector, draw_community_panel, open_github_url_safely, CommunityEvent,
    CommunityGridAction, CommunityInspectorAction, CommunityState, DownloadGoal,
};
use crate::APP_ICON_PNG;

// Studio color system (#09090B obsidian + #38BDF8 ice-cyan + #F4F4F5 high-contrast primary)
pub(crate) const BG_WINDOW: Color32 = Color32::from_rgb(9, 9, 11);
pub(crate) const BG_PANEL: Color32 = Color32::from_rgb(17, 18, 23);
pub(crate) const BG_TRACK: Color32 = Color32::from_rgb(12, 13, 17);
pub(crate) const BG_CARD: Color32 = Color32::from_rgb(22, 24, 31);
pub(crate) const BG_CARD_HOVER: Color32 = Color32::from_rgb(28, 31, 40);
pub(crate) const BORDER_SUBTLE: Color32 = Color32::from_rgb(36, 39, 49);
pub(crate) const BORDER_HOVER: Color32 = Color32::from_rgb(56, 61, 77);
pub(crate) const TEXT_PRIMARY: Color32 = Color32::from_rgb(244, 244, 245);
pub(crate) const TEXT_MUTED: Color32 = Color32::from_rgb(142, 149, 165);
pub(crate) const CTA_FILL: Color32 = Color32::from_rgb(244, 244, 245);
pub(crate) const CTA_FILL_HOVER: Color32 = Color32::from_rgb(228, 228, 231);
pub(crate) const CTA_TEXT: Color32 = Color32::from_rgb(9, 9, 11);
pub(crate) const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248);
pub(crate) const ACCENT_CYAN_TINT: Color32 = Color32::from_rgb(17, 36, 51);
pub(crate) const ACCENT_CYAN_TEXT: Color32 = Color32::from_rgb(125, 211, 252);
pub(crate) const DANGER_RED: Color32 = Color32::from_rgb(239, 68, 68);
pub(crate) const DANGER_RED_BG: Color32 = Color32::from_rgb(38, 18, 21);

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum MediaFilter {
    All,
    Images,
    Videos,
    Community,
}

struct CachedTexture {
    version: u64,
    handle: egui::TextureHandle,
}

struct PreviewPlayback {
    target_id: String,
    transition: TransitionType,
    duration_ms: u32,
    started_at: Instant,
    last_frame_ms: i64,
    tex: egui::TextureHandle,
}

struct ToastState {
    message: String,
    is_error: bool,
    created_at: Instant,
}

struct UpdateCheckOutcome {
    manual: bool,
    result: Result<Option<AvailableUpdate>, String>,
}

pub struct StudioApp {
    library: LibraryManager,
    selected_id: Option<String>,
    active_id: Option<String>,
    filter: MediaFilter,
    search: String,
    show_original_preview: bool,
    status_message: Option<(String, bool)>,
    textures: HashMap<PathBuf, CachedTexture>,
    logo_tex: Option<egui::TextureHandle>,
    thumb_epoch: u64,
    preview_renderer: Option<TransitionPreviewRenderer>,
    preview_playback: Option<PreviewPlayback>,
    last_selected_source: Option<(PathBuf, ColorMode)>,
    apply_pulse_started: Option<Instant>,
    toast: Option<ToastState>,
    random_seed: u64,
    community: CommunityState,
    power_state: PowerState,
    last_power_poll: Instant,
    available_update: Option<AvailableUpdate>,
    checking_updates: bool,
    update_tx: mpsc::Sender<UpdateCheckOutcome>,
    update_rx: mpsc::Receiver<UpdateCheckOutcome>,
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, anyhow::Error> {
        configure_theme(&cc.egui_ctx);
        let logo_tex = load_logo_texture(&cc.egui_ctx);

        let mut library = LibraryManager::open_default()?;
        if let Err(err) = ensure_starter_wallpapers(&mut library) {
            log::warn!("failed to seed starter wallpapers: {err}");
        }
        let community = CommunityState::new(&library);
        let power_state = detect_power_state();
        let current_ver = env!("CARGO_PKG_VERSION");
        let available_update = cached_available_update(library.state_dir(), current_ver);
        let (update_tx, update_rx) = mpsc::channel();
        let active_id = library.load_active_state().map(|s| s.item_id);
        let selected_id = active_id
            .clone()
            .or_else(|| library.store.items.first().map(|i| i.id.clone()));
        let last_selected_source = selected_id.as_ref().and_then(|id| {
            library
                .store
                .items
                .iter()
                .find(|i| &i.id == id)
                .map(|i| (i.thumb_orig_path.clone(), i.style.color_mode()))
        });

        let mut app = Self {
            library,
            selected_id,
            active_id,
            filter: MediaFilter::All,
            search: String::new(),
            show_original_preview: false,
            status_message: None,
            textures: HashMap::new(),
            logo_tex,
            thumb_epoch: 1,
            preview_renderer: None,
            preview_playback: None,
            last_selected_source,
            apply_pulse_started: None,
            toast: None,
            random_seed: 1,
            community,
            power_state,
            last_power_poll: Instant::now(),
            available_update,
            checking_updates: false,
            update_tx,
            update_rx,
        };

        if app.library.store.check_for_updates
            && needs_daily_update_check(app.library.state_dir())
        {
            app.trigger_update_check(false);
        }

        Ok(app)
    }

    fn trigger_update_check(&mut self, manual: bool) {
        if self.checking_updates {
            return;
        }
        self.checking_updates = true;
        let state_dir = self.library.state_dir().to_path_buf();
        let tx = self.update_tx.clone();
        std::thread::spawn(move || {
            let result = check_for_updates_now(&state_dir, env!("CARGO_PKG_VERSION"), manual);
            let _ = tx.send(UpdateCheckOutcome { manual, result });
        });
    }

    fn poll_update_check(&mut self, ctx: &egui::Context) {
        while let Ok(outcome) = self.update_rx.try_recv() {
            self.checking_updates = false;
            ctx.request_repaint();
            match outcome.result {
                Ok(Some(upd)) => {
                    let tag = upd.tag.clone();
                    self.available_update = Some(upd);
                    if outcome.manual {
                        self.set_status(format!("Update available: {tag}"), false);
                    }
                }
                Ok(None) => {
                    if outcome.manual {
                        self.set_status(
                            format!("You're up to date (v{})", env!("CARGO_PKG_VERSION")),
                            false,
                        );
                    }
                }
                Err(err) => {
                    // Automatic startup checks fail completely silently when offline/rate-limited.
                    if outcome.manual {
                        self.set_status(format!("Update check failed: {err}"), true);
                    } else {
                        log::debug!("silent background update check skipped: {err}");
                    }
                }
            }
        }
    }

    fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        let text = msg.into();
        self.status_message = Some((text.clone(), is_error));
        self.toast = Some(ToastState {
            message: text,
            is_error,
            created_at: Instant::now(),
        });
    }

    fn start_preview_transition(
        &mut self,
        ctx: &egui::Context,
        prev_src: Option<(PathBuf, ColorMode)>,
        item: &LibraryItem,
    ) {
        if self.show_original_preview {
            return;
        }
        self.random_seed = self.random_seed.wrapping_add(1);
        let resolved = item.transition_type.resolve_random(self.random_seed);
        if resolved == TransitionType::None || item.transition_duration_ms == 0 {
            self.preview_playback = None;
            return;
        }

        let cfg = item.effective_render_config(self.library.shader_path().to_path_buf());
        if self.preview_renderer.is_none() {
            match TransitionPreviewRenderer::new(480, 270, cfg.clone()) {
                Ok(r) => self.preview_renderer = Some(r),
                Err(err) => {
                    log::warn!("offscreen preview renderer unavailable: {err}");
                    return;
                }
            }
        }
        let Some(renderer) = self.preview_renderer.as_mut() else {
            return;
        };

        let next_frame = load_rgba_or_obsidian(&item.thumb_orig_path);
        let (prev_frame, prev_mode) = match prev_src {
            Some((path, mode)) => (Some(load_rgba_or_obsidian(&path)), Some(mode)),
            None => (None, Some(item.style.color_mode())),
        };

        if let Err(err) = renderer.prepare(
            prev_frame.as_ref(),
            prev_mode,
            &next_frame,
            cfg,
            resolved,
            0.0,
        ) {
            log::warn!("preview transition prepare failed: {err}");
            return;
        }

        let Ok(first_frame) = renderer.render_frame(resolved, 0.0) else {
            return;
        };
        let color_img = egui::ColorImage::from_rgba_unmultiplied(
            [first_frame.width as usize, first_frame.height as usize],
            first_frame.data.as_slice(),
        );
        let tex = match self.preview_playback.take() {
            Some(mut old) => {
                old.tex.set(color_img, egui::TextureOptions::LINEAR);
                old.tex
            }
            None => ctx.load_texture(
                "inspector_live_preview",
                color_img,
                egui::TextureOptions::LINEAR,
            ),
        };

        self.preview_playback = Some(PreviewPlayback {
            target_id: item.id.clone(),
            transition: resolved,
            duration_ms: item.transition_duration_ms,
            started_at: Instant::now(),
            last_frame_ms: 0,
            tex,
        });
        ctx.request_repaint();
    }

    fn step_preview_transition(&mut self, ctx: &egui::Context) {
        let Some(pb) = self.preview_playback.as_mut() else {
            return;
        };
        if self.selected_id.as_deref() != Some(pb.target_id.as_str()) {
            if let Some(r) = self.preview_renderer.as_mut() {
                r.finish_transition();
            }
            self.preview_playback = None;
            return;
        }

        let elapsed_ms = pb.started_at.elapsed().as_millis() as i64;
        let dur_ms = pb.duration_ms.max(1) as f32;
        let raw = (elapsed_ms as f32 / dur_ms).clamp(0.0, 1.0);

        if elapsed_ms - pb.last_frame_ms >= 8 || raw >= 1.0 {
            if let Some(renderer) = self.preview_renderer.as_mut() {
                if let Ok(frame) = renderer.render_frame(pb.transition, raw) {
                    let color_img = egui::ColorImage::from_rgba_unmultiplied(
                        [frame.width as usize, frame.height as usize],
                        frame.data.as_slice(),
                    );
                    pb.tex.set(color_img, egui::TextureOptions::LINEAR);
                    pb.last_frame_ms = elapsed_ms;
                }
            }
        }

        if raw >= 1.0 {
            if let Some(renderer) = self.preview_renderer.as_mut() {
                renderer.finish_transition();
            }
            self.preview_playback = None;
        } else {
            ctx.request_repaint();
        }
    }

    fn import_files(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut imported = 0usize;
        let mut last_id = None;
        let mut last_err = None;
        for path in paths {
            match self.library.import_path(&path) {
                Ok(item) => {
                    imported += 1;
                    last_id = Some(item.id.clone());
                }
                Err(err) => {
                    last_err = Some(format!("{}: {err}", path.display()));
                }
            }
        }
        if let Some(id) = last_id {
            self.selected_id = Some(id);
            self.thumb_epoch += 1;
        }
        match (imported, last_err) {
            (n, None) if n > 0 => self.set_status(format!("Imported {n} wallpaper(s)"), false),
            (0, Some(err)) => self.set_status(err, true),
            (n, Some(err)) => self.set_status(format!("Imported {n}; {err}"), true),
            _ => {}
        }
    }

    fn open_add_media_dialog(&mut self) {
        if let Some(files) = rfd::FileDialog::new()
            .set_title("Add Wallpapers (Images or Videos)")
            .add_filter(
                "Media",
                &["png", "jpg", "jpeg", "webp", "gif", "mp4", "mkv", "webm"],
            )
            .pick_files()
        {
            self.import_files(files);
        }
    }

    fn texture_for_path(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
    ) -> Option<egui::TextureId> {
        lookup_texture_cached(&mut self.textures, self.thumb_epoch, ctx, path)
    }

    fn media_counts(&self) -> (usize, usize, usize) {
        let total = self.library.store.items.len();
        let images = self
            .library
            .store
            .items
            .iter()
            .filter(|i| i.media_type == MediaType::Image)
            .count();
        let videos = total.saturating_sub(images);
        (total, images, videos)
    }

    fn filtered_item_ids(&self) -> Vec<String> {
        let query = self.search.trim().to_ascii_lowercase();
        self.library
            .store
            .items
            .iter()
            .filter(|item| match self.filter {
                MediaFilter::All | MediaFilter::Community => true,
                MediaFilter::Images => item.media_type == MediaType::Image,
                MediaFilter::Videos => item.media_type == MediaType::Video,
            })
            .filter(|item| {
                if query.is_empty() {
                    true
                } else {
                    item.title.to_ascii_lowercase().contains(&query)
                        || item
                            .source_path
                            .to_string_lossy()
                            .to_ascii_lowercase()
                            .contains(&query)
                }
            })
            .map(|i| i.id.clone())
            .collect()
    }

    fn draw_top_bar(&mut self, ui: &mut egui::Ui) {
        let (total_count, img_count, vid_count) = self.media_counts();

        egui::Panel::top("top_bar")
            .exact_size(56.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_PANEL)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let full_rect = ui.max_rect();

                    // Left zone: 28x28 animated glyph-matrix badge + "ASCII Wall" + subtle "Studio" pill.
                    let mut left_end_x = full_rect.left();
                    let top_ctx = ui.ctx().clone();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        self.draw_header_badge(ui, &top_ctx);
                        ui.label(
                            RichText::new("ASCII Wall")
                                .strong()
                                .size(15.5)
                                .color(TEXT_PRIMARY),
                        );
                        draw_pill_badge(ui, "Studio", BG_CARD, BORDER_SUBTLE, TEXT_MUTED, false);
                        if let Some(upd) = self.available_update.clone() {
                            let upd_btn = egui::Button::new(
                                RichText::new(format!("Update {} >", upd.tag))
                                    .size(11.5)
                                    .color(ACCENT_CYAN_TEXT),
                            )
                            .fill(ACCENT_CYAN_TINT)
                            .stroke(Stroke::new(1.0, ACCENT_CYAN))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(egui::vec2(0.0, 24.0));
                            if ui
                                .add(upd_btn)
                                .on_hover_text("Open GitHub release page")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                if validate_release_url(&upd.url) {
                                    if let Err(err) = open_github_url_safely(&upd.url) {
                                        self.set_status(err, true);
                                    }
                                } else {
                                    self.set_status("Blocked untrusted release URL", true);
                                }
                            }
                            let dismiss_btn = egui::Button::new(
                                RichText::new("×").size(12.0).color(TEXT_MUTED),
                            )
                            .fill(BG_CARD)
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(egui::vec2(20.0, 24.0));
                            if ui
                                .add(dismiss_btn)
                                .on_hover_text("Dismiss update notification")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                dismiss_update_tag(self.library.state_dir(), &upd.tag);
                                self.available_update = None;
                            }
                        }
                        left_end_x = ui.min_rect().right();
                    });

                    // Right zone: rounded search input + clear 'x' + primary "+ Add Media" button.
                    let mut right_start_x = full_rect.right();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;

                        let add_btn = egui::Button::new(
                            RichText::new("+ Add Media")
                                .strong()
                                .size(13.0)
                                .color(CTA_TEXT),
                        )
                        .fill(CTA_FILL)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(114.0, 32.0));
                        if ui
                            .add(add_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.open_add_media_dialog();
                        }

                        // Rounded search container with inline clear button.
                        egui::Frame::new()
                            .fill(BG_TRACK)
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 5))
                            .show(ui, |ui| {
                                ui.set_width(210.0);
                                ui.horizontal(|ui| {
                                    let search_empty = self.search.is_empty();
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.search)
                                            .frame(egui::Frame::NONE)
                                            .hint_text(
                                                RichText::new("Search wallpapers…")
                                                    .color(TEXT_MUTED),
                                            )
                                            .desired_width(if search_empty {
                                                184.0
                                            } else {
                                                162.0
                                            }),
                                    );
                                    if !self.search.is_empty()
                                        && ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×").size(14.0).color(TEXT_MUTED),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                    {
                                        self.search.clear();
                                    }
                                });
                            });

                        right_start_x = ui.min_rect().left();
                    });

                    // Center zone: segmented filter pill track centered cleanly in remaining space.
                    let center_avail = (right_start_x - left_end_x - 24.0).max(0.0);
                    if center_avail >= 240.0 {
                        let half_w = (center_avail.min(396.0) * 0.5).max(120.0);
                        let center_x = full_rect.center().x.clamp(
                            left_end_x + 12.0 + half_w,
                            (right_start_x - 12.0 - half_w).max(left_end_x + 12.0 + half_w),
                        );
                        let center_rect = egui::Rect::from_center_size(
                            egui::pos2(center_x, full_rect.center().y),
                            egui::vec2(center_avail.min(396.0), 34.0),
                        );
                        ui.scope_builder(egui::UiBuilder::new().max_rect(center_rect), |ui| {
                            ui.centered_and_justified(|ui| {
                                egui::Frame::new()
                                    .fill(BG_TRACK)
                                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::same(3))
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.x = 3.0;
                                        ui.spacing_mut().button_padding = egui::vec2(10.0, 4.0);
                                        ui.horizontal(|ui| {
                                            for (filter, text) in [
                                                (MediaFilter::All, format!("All {total_count}")),
                                                (MediaFilter::Images, format!("Images {img_count}")),
                                                (MediaFilter::Videos, format!("Videos {vid_count}")),
                                                (MediaFilter::Community, "Community".to_string()),
                                            ] {
                                                let active = self.filter == filter;
                                                let (fill, stroke_col, text_col) = if active {
                                                    (
                                                        ACCENT_CYAN_TINT,
                                                        ACCENT_CYAN,
                                                        ACCENT_CYAN_TEXT,
                                                    )
                                                } else {
                                                    (Color32::TRANSPARENT, Color32::TRANSPARENT, TEXT_MUTED)
                                                };
                                                let btn = egui::Button::new(
                                                    RichText::new(text)
                                                        .size(12.5)
                                                        .color(text_col),
                                                )
                                                .fill(fill)
                                                .stroke(Stroke::new(1.0, stroke_col))
                                                .corner_radius(CornerRadius::same(6))
                                                .min_size(egui::vec2(0.0, 26.0));
                                                if ui
                                                    .add(btn)
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    self.filter = filter;
                                                    if filter == MediaFilter::Community {
                                                        self.community
                                                            .ensure_initial_sync(&self.library);
                                                    }
                                                }
                                            }
                                        });
                                    });
                            });
                        });
                    }
                });
            });
    }

    fn draw_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(selected_id) = self.selected_id.clone() else {
            return;
        };
        let Some(mut item) = self
            .library
            .store
            .items
            .iter()
            .find(|i| i.id == selected_id)
            .cloned()
        else {
            return;
        };

        let mut needs_thumb_refresh = false;
        let mut metadata_changed = false;
        let mut trigger_replay = false;
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut gpu_backend_changed = false;
        let mut request_apply = false;
        let mut request_export = false;
        let mut request_remove = false;
        let ctx = ui.ctx().clone();

        egui::Panel::right("inspector_panel")
            .exact_size(350.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_PANEL)
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Header: 1-line truncated title on left + non-colliding IMG/VID badge on right.
                        let display_title = clean_display_title(&item.title);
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
                                    .on_hover_text(&item.title);
                                },
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    draw_pill_badge(
                                        ui,
                                        badge_label,
                                        BG_CARD,
                                        BORDER_SUBTLE,
                                        ACCENT_CYAN_TEXT,
                                        true,
                                    );
                                },
                            );
                        });

                        ui.add_space(10.0);

                        // Hero 16:9 Preview with live transition playback + floating Replay / ASCII pills.
                        let preview_w = ui.available_width();
                        let preview_h = (preview_w * 9.0 / 16.0).round();
                        let preview_path = if self.show_original_preview {
                            item.thumb_orig_path.clone()
                        } else {
                            item.thumb_ascii_path.clone()
                        };

                        let (preview_rect, _) = ui.allocate_exact_size(
                            egui::vec2(preview_w, preview_h),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(
                            preview_rect,
                            CornerRadius::same(10),
                            BG_TRACK,
                        );
                        let live_tex_id = if !self.show_original_preview {
                            self.preview_playback
                                .as_ref()
                                .filter(|pb| pb.target_id == item.id)
                                .map(|pb| pb.tex.id())
                        } else {
                            None
                        };
                        if let Some(tex_id) = live_tex_id.or_else(|| self.texture_for_path(&ctx, &preview_path)) {
                            let mut preview_ui =
                                ui.new_child(egui::UiBuilder::new().max_rect(preview_rect));
                            preview_ui.add(
                                egui::Image::new((tex_id, egui::vec2(preview_w, preview_h)))
                                    .corner_radius(CornerRadius::same(10)),
                            );
                        }
                        ui.painter().rect_stroke(
                            preview_rect,
                            CornerRadius::same(10),
                            Stroke::new(1.0, BORDER_SUBTLE),
                            egui::StrokeKind::Inside,
                        );

                        // Floating bottom-left Replay transition pill (when not showing Original).
                        if !self.show_original_preview && item.transition_type != TransitionType::None {
                            let replay_size = egui::vec2(68.0, 24.0);
                            let replay_rect = egui::Rect::from_min_size(
                                egui::pos2(preview_rect.min.x + 8.0, preview_rect.max.y - replay_size.y - 8.0),
                                replay_size,
                            );
                            let mut replay_ui =
                                ui.new_child(egui::UiBuilder::new().max_rect(replay_rect));
                            let replay_btn = egui::Button::new(
                                RichText::new("↻ Replay")
                                    .monospace()
                                    .size(11.0)
                                    .color(ACCENT_CYAN_TEXT),
                            )
                            .fill(Color32::from_rgba_unmultiplied(9, 9, 11, 210))
                            .stroke(Stroke::new(1.0, BORDER_HOVER))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(replay_size);
                            if replay_ui
                                .add(replay_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                trigger_replay = true;
                            }
                        }

                        // Floating bottom-right Original / ASCII pill over the hero preview.
                        let toggle_label = if self.show_original_preview {
                            "Original"
                        } else {
                            "ASCII"
                        };
                        let pill_size = egui::vec2(72.0, 24.0);
                        let pill_rect = egui::Rect::from_min_size(
                            preview_rect.max - pill_size - egui::vec2(8.0, 8.0),
                            pill_size,
                        );
                        let mut pill_ui =
                            ui.new_child(egui::UiBuilder::new().max_rect(pill_rect));
                        let pill_fill = if self.show_original_preview {
                            ACCENT_CYAN_TINT
                        } else {
                            Color32::from_rgba_unmultiplied(9, 9, 11, 210)
                        };
                        let pill_stroke = if self.show_original_preview {
                            ACCENT_CYAN
                        } else {
                            BORDER_HOVER
                        };
                        let pill_btn = egui::Button::new(
                            RichText::new(toggle_label)
                                .monospace()
                                .size(11.0)
                                .color(if self.show_original_preview {
                                    ACCENT_CYAN_TEXT
                                } else {
                                    TEXT_PRIMARY
                                }),
                        )
                        .fill(pill_fill)
                        .stroke(Stroke::new(1.0, pill_stroke))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(pill_size);
                        if pill_ui
                            .add(pill_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.show_original_preview = !self.show_original_preview;
                        }

                        ui.add_space(16.0);
                        draw_section_heading(ui, "STYLE");
                        ui.add_space(6.0);

                        // Uniform 3 + 2 grid for the 5 Style presets.
                        let gap = 8.0;
                        let row1_w = ((ui.available_width() - gap * 2.0) / 3.0).floor();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for preset in [
                                StylePreset::Truecolor,
                                StylePreset::Matrix,
                                StylePreset::Amber,
                            ] {
                                if draw_choice_pill(
                                    ui,
                                    preset.label(),
                                    item.style == preset,
                                    egui::vec2(row1_w, 30.0),
                                ) && item.style != preset
                                {
                                    item.style = preset;
                                    item.manual_overrides = None;
                                    needs_thumb_refresh = true;
                                }
                            }
                        });
                        ui.add_space(gap);
                        let row2_w = ((ui.available_width() - gap) / 2.0).floor();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for preset in [StylePreset::Mono, StylePreset::RetroCrt] {
                                if draw_choice_pill(
                                    ui,
                                    preset.label(),
                                    item.style == preset,
                                    egui::vec2(row2_w, 30.0),
                                ) && item.style != preset
                                {
                                    item.style = preset;
                                    item.manual_overrides = None;
                                    needs_thumb_refresh = true;
                                }
                            }
                        });

                        ui.add_space(16.0);
                        draw_section_heading(ui, "DETAIL");
                        ui.add_space(6.0);

                        // Clean 2x2 grid for Detail presets.
                        let detail_w = ((ui.available_width() - gap) / 2.0).floor();
                        for pair in DetailPreset::ALL.chunks(2) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for &detail in pair {
                                    let active =
                                        item.custom_cell_size.is_none() && item.detail == detail;
                                    if draw_choice_pill(
                                        ui,
                                        detail.label(),
                                        active,
                                        egui::vec2(detail_w, 30.0),
                                    ) && !active
                                    {
                                        item.detail = detail;
                                        item.custom_cell_size = None;
                                        needs_thumb_refresh = true;
                                    }
                                }
                            });
                            ui.add_space(gap);
                        }

                        ui.add_space(8.0);
                        draw_section_heading(ui, "TRANSITION");
                        ui.add_space(6.0);

                        let full_w = ui.available_width();
                        egui::ComboBox::from_id_salt("transition_select")
                            .width(full_w)
                            .selected_text(
                                RichText::new(item.transition_type.label())
                                    .size(12.5)
                                    .color(TEXT_PRIMARY),
                            )
                            .show_ui(ui, |ui| {
                                for &tr in TransitionType::ALL {
                                    let selected = item.transition_type == tr;
                                    if ui
                                        .selectable_label(selected, tr.label())
                                        .clicked()
                                        && !selected
                                    {
                                        item.transition_type = tr;
                                        metadata_changed = true;
                                        trigger_replay = true;
                                    }
                                }
                            });

                        ui.add_space(gap);
                        let dur_w = ((full_w - gap * 3.0) / 4.0).floor();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for (ms, label) in [
                                (800u32, "0.8s"),
                                (1100u32, "1.1s"),
                                (1500u32, "1.5s"),
                                (1800u32, "1.8s"),
                            ] {
                                let active = item.transition_duration_ms == ms;
                                if draw_choice_pill(ui, label, active, egui::vec2(dur_w, 28.0))
                                    && !active
                                {
                                    item.transition_duration_ms = ms;
                                    metadata_changed = true;
                                    trigger_replay = true;
                                }
                            }
                        });

                        ui.add_space(16.0);

                        // Primary CTA: full-width 40px "Apply Wallpaper" with crisp state feedback.
                        let just_applied = self
                            .apply_pulse_started
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(1600));
                        let (cta_text, cta_fill, cta_stroke, cta_text_col) = if just_applied {
                            ctx.request_repaint_after(Duration::from_millis(100));
                            ("Applied ✓", ACCENT_CYAN_TINT, Stroke::new(1.0, ACCENT_CYAN), ACCENT_CYAN_TEXT)
                        } else {
                            ("Apply Wallpaper", CTA_FILL, Stroke::NONE, CTA_TEXT)
                        };
                        let apply_btn = egui::Button::new(
                            RichText::new(cta_text)
                                .strong()
                                .size(14.0)
                                .color(cta_text_col),
                        )
                        .fill(cta_fill)
                        .stroke(cta_stroke)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(ui.available_width(), 40.0));
                        if ui
                            .add(apply_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            request_apply = true;
                        }

                        ui.add_space(8.0);
                        let sec_w = ((ui.available_width() - gap) / 2.0).floor();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            let export_btn = egui::Button::new(
                                RichText::new("Export PNG").size(13.0).color(TEXT_PRIMARY),
                            )
                            .fill(BG_CARD)
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(egui::vec2(sec_w, 34.0));
                            if ui
                                .add(export_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                request_export = true;
                            }

                            // Subtle Remove ghost button that turns muted crimson only on hover.
                            let remove_id = ui.make_persistent_id("remove_btn");
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(sec_w, 34.0),
                                egui::Sense::click(),
                            );
                            let hovered = resp.hovered();
                            ui.painter().rect(
                                rect,
                                CornerRadius::same(8),
                                if hovered { DANGER_RED_BG } else { BG_CARD },
                                Stroke::new(
                                    1.0,
                                    if hovered { DANGER_RED } else { BORDER_SUBTLE },
                                ),
                                egui::StrokeKind::Inside,
                            );
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "Remove",
                                egui::FontId::proportional(13.0),
                                if hovered { DANGER_RED } else { TEXT_MUTED },
                            );
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                request_remove = true;
                            }
                            let _ = remove_id;
                        });

                        if let Some((msg, is_err)) = &self.status_message {
                            ui.add_space(10.0);
                            let (bg, border, fg) = if *is_err {
                                (DANGER_RED_BG, DANGER_RED, Color32::from_rgb(252, 165, 165))
                            } else {
                                (ACCENT_CYAN_TINT, ACCENT_CYAN, ACCENT_CYAN_TEXT)
                            };
                            egui::Frame::new()
                                .fill(bg)
                                .stroke(Stroke::new(1.0, border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(msg).small().color(fg));
                                });
                        }

                        ui.add_space(14.0);
                        egui::CollapsingHeader::new(
                            RichText::new("Advanced (Auto)")
                                .size(13.0)
                                .color(TEXT_MUTED),
                        )
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let current_cs = item.effective_cell_size();
                                let mut cw = current_cs.width;
                                let mut ch = current_cs.height;
                                ui.label(
                                    RichText::new("Custom Cell W×H:")
                                        .small()
                                        .color(TEXT_MUTED),
                                );
                                let w_changed = ui
                                    .add(egui::DragValue::new(&mut cw).range(3..=32).speed(0.2))
                                    .changed();
                                ui.label(RichText::new("×").color(TEXT_MUTED));
                                let h_changed = ui
                                    .add(egui::DragValue::new(&mut ch).range(6..=64).speed(0.2))
                                    .changed();
                                if w_changed || h_changed {
                                    item.custom_cell_size = Some(CellSize {
                                        width: cw.clamp(3, 32),
                                        height: ch.clamp(6, 64),
                                    });
                                    needs_thumb_refresh = true;
                                }
                            });

                            ui.add_space(6.0);
                            let effective = item
                                .effective_render_config(self.library.shader_path().to_path_buf());
                            let mut contrast = effective.contrast;
                            let mut dark_floor = effective.dark_floor;
                            let mut bg_blend = effective.effective_bg_blend();
                            let mut scanlines = effective.scanline_strength;
                            let mut edge_threshold = effective.edge_threshold;

                            let mut changed = false;
                            changed |= ui
                                .add(egui::Slider::new(&mut contrast, 0.5..=2.5).text("Contrast"))
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut dark_floor, 0.0..=0.30)
                                        .text("Dark Floor"),
                                )
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(&mut bg_blend, 0.0..=0.50).text("BG Blend"))
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut scanlines, 0.0..=0.50).text("Scanlines"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut edge_threshold, 0.10..=1.0)
                                        .text("Edge Threshold"),
                                )
                                .changed();

                            if changed {
                                item.manual_overrides = Some(ManualOverrides {
                                    contrast: Some(contrast),
                                    dark_floor: Some(dark_floor),
                                    edge_threshold: Some(edge_threshold),
                                    bg_blend: Some(bg_blend),
                                    scanlines: Some(scanlines),
                                });
                                needs_thumb_refresh = true;
                            }

                            ui.add_space(6.0);
                            let reset_btn = egui::Button::new(
                                RichText::new("Reset to Auto").size(12.0).color(TEXT_PRIMARY),
                            )
                            .fill(BG_CARD)
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(6));
                            if ui
                                .add(reset_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                item.manual_overrides = None;
                                item.custom_cell_size = None;
                                item.detail = DetailPreset::from_cell_size(
                                    item.auto_params.recommended_cell_size,
                                );
                                needs_thumb_refresh = true;
                            }

                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("Performance Profile")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                            ui.add_space(4.0);
                            let perf_w = ((ui.available_width() - 12.0) / 3.0).floor();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for mode in PerformanceMode::ALL {
                                    let active = self.library.store.performance_mode == mode;
                                    if draw_choice_pill(
                                        ui,
                                        mode.label(),
                                        active,
                                        egui::vec2(perf_w, 26.0),
                                    ) && !active
                                    {
                                        self.library.store.performance_mode = mode;
                                        metadata_changed = true;
                                    }
                                }
                            });

                            #[cfg(target_os = "linux")]
                            {
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new("Wayland GPU Backend (Niri/Hyprland)")
                                        .small()
                                        .color(TEXT_MUTED),
                                );
                                ui.add_space(4.0);
                                let gpu_w = ((ui.available_width() - 18.0) / 4.0).floor();
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for backend in GpuBackend::ALL {
                                        let active = self.library.store.gpu_backend == backend;
                                        if draw_choice_pill(
                                            ui,
                                            backend.label(),
                                            active,
                                            egui::vec2(gpu_w, 26.0),
                                        ) && !active
                                        {
                                            self.library.store.gpu_backend = backend;
                                            gpu_backend_changed = true;
                                        }
                                    }
                                });
                            }

                            ui.add_space(8.0);
                            if ui
                                .checkbox(
                                    &mut self.library.store.pause_when_covered,
                                    "Pause video when desktop is covered",
                                )
                                .changed()
                            {
                                metadata_changed = true;
                            }

                            if ui
                                .checkbox(
                                    &mut self.library.store.auto_eco_on_battery,
                                    "Auto Eco freeze on battery / power saver",
                                )
                                .changed()
                            {
                                metadata_changed = true;
                            }

                            let eco_active = self.library.store.performance_mode == PerformanceMode::Eco
                                || (self.library.store.auto_eco_on_battery
                                    && self.power_state.is_eco_trigger());
                            if eco_active {
                                ui.add_space(4.0);
                                let reason = if self.power_state.on_battery {
                                    "ON BATTERY · ECO VIDEO FREEZE (0% GPU IDLE)"
                                } else if self.power_state.battery_saver {
                                    "POWER SAVER · ECO VIDEO FREEZE (0% GPU IDLE)"
                                } else {
                                    "ECO MODE · VIDEO FREEZE (0% GPU IDLE)"
                                };
                                draw_pill_badge(
                                    ui,
                                    reason,
                                    ACCENT_CYAN_TINT,
                                    ACCENT_CYAN,
                                    ACCENT_CYAN_TEXT,
                                    true,
                                );
                            }

                            #[cfg(target_os = "windows")]
                            {
                                let mut run_startup = crate::apply::is_windows_startup_enabled();
                                if ui
                                    .checkbox(
                                        &mut run_startup,
                                        "Launch active wallpaper on Windows startup",
                                    )
                                    .changed()
                                {
                                    let _ = crate::apply::set_windows_startup(
                                        run_startup,
                                        &self.library,
                                        Some(&item),
                                    );
                                }
                            }

                            ui.add_space(8.0);
                            if ui
                                .checkbox(
                                    &mut self.library.store.check_for_updates,
                                    "Check for updates automatically (daily)",
                                )
                                .changed()
                            {
                                metadata_changed = true;
                            }

                            let check_btn = egui::Button::new(
                                RichText::new(if self.checking_updates {
                                    "Checking for Updates…"
                                } else {
                                    "Check for Updates"
                                })
                                .size(12.0)
                                .color(TEXT_PRIMARY),
                            )
                            .fill(BG_CARD)
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(6));
                            if ui
                                .add_enabled(!self.checking_updates, check_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.trigger_update_check(true);
                            }

                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!(
                                    "Auto stats: p50 {:.2} · p95 {:.2} · sobel p90 {:.2}",
                                    item.auto_params.luma_p50,
                                    item.auto_params.luma_p95,
                                    item.auto_params.sobel_p90
                                ))
                                .monospace()
                                .small()
                                .color(TEXT_MUTED),
                            );
                        });
                    });
            });

        if request_remove {
            if let Err(err) = self.library.remove_item(&selected_id) {
                self.set_status(err.to_string(), true);
            } else {
                self.selected_id = self.library.store.items.first().map(|i| i.id.clone());
                self.set_status("Removed wallpaper from library", false);
            }
            return;
        }

        if let Some(slot) = self
            .library
            .store
            .items
            .iter_mut()
            .find(|i| i.id == selected_id)
        {
            *slot = item.clone();
        }

        if needs_thumb_refresh {
            if let Err(err) = self.library.refresh_ascii_thumbnail(&selected_id) {
                self.set_status(format!("Thumbnail refresh failed: {err}"), true);
            } else {
                self.thumb_epoch += 1;
            }
        } else if gpu_backend_changed || metadata_changed {
            if let Err(err) = self.library.save() {
                self.set_status(format!("Failed to save settings: {err}"), true);
            }
        }

        if trigger_replay {
            let prev = self.last_selected_source.clone();
            self.start_preview_transition(&ctx, prev, &item);
        }

        if request_apply {
            self.apply_pulse_started = Some(Instant::now());
            ctx.request_repaint();
            match apply_wallpaper(&mut self.library, &selected_id) {
                Ok(msg) => {
                    self.active_id = Some(item.id.clone());
                    self.set_status(msg, false);
                }
                Err(err) => {
                    self.set_status(format!("Apply failed: {err}"), true);
                }
            }
        }

        if request_export {
            match self.library.export_ascii_png(&selected_id, None) {
                Ok(out) => {
                    self.set_status(format!("Exported {}", out.display()), false);
                }
                Err(err) => {
                    self.set_status(format!("Export failed: {err}"), true);
                }
            }
        }
    }

    fn draw_grid(&mut self, ui: &mut egui::Ui) {
        let ids = self.filtered_item_ids();
        let ctx = ui.ctx().clone();

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_WINDOW)
                    .inner_margin(Margin::same(16)),
            )
            .show(ui, |ui| {
                if ids.is_empty() {
                    self.draw_empty_state(ui);
                    return;
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail_w = ui.available_width();
                        let gap = 14.0;
                        let cols = ((avail_w + gap) / 260.0).floor().clamp(2.0, 5.0) as usize;
                        let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32)
                            .floor()
                            .max(140.0);
                        let thumb_h = (card_w * 9.0 / 16.0).round();

                        for row in ids.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for id in row {
                                    let Some(item) = self
                                        .library
                                        .store
                                        .items
                                        .iter()
                                        .find(|i| &i.id == id)
                                        .cloned()
                                    else {
                                        continue;
                                    };
                                    self.draw_poster_card(ui, &ctx, &item, card_w, thumb_h);
                                }
                            });
                            ui.add_space(gap);
                        }
                    });
            });
    }

    fn draw_empty_state(&mut self, ui: &mut egui::Ui) {
        let has_items = !self.library.store.items.is_empty();
        ui.centered_and_justified(|ui| {
            egui::Frame::new()
                .fill(BG_PANEL)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(36, 32))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        if let Some(logo) = &self.logo_tex {
                            ui.add(
                                egui::Image::new((logo.id(), egui::vec2(48.0, 48.0)))
                                    .corner_radius(CornerRadius::same(10)),
                            );
                            ui.add_space(12.0);
                        }
                        let heading = if has_items {
                            "No matching wallpapers"
                        } else {
                            "Your ASCII Library is Empty"
                        };
                        let sub = if has_items {
                            "Try clearing your search or switching the media filter."
                        } else {
                            "Drag & drop images or videos anywhere here, or click + Add Media."
                        };
                        ui.label(
                            RichText::new(heading)
                                .strong()
                                .size(16.0)
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(6.0);
                        ui.label(RichText::new(sub).size(13.0).color(TEXT_MUTED));
                        if !has_items {
                            ui.add_space(14.0);
                            let add_btn = egui::Button::new(
                                RichText::new("+ Add Media")
                                    .strong()
                                    .size(13.0)
                                    .color(CTA_TEXT),
                            )
                            .fill(CTA_FILL)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(egui::vec2(124.0, 34.0));
                            if ui
                                .add(add_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.open_add_media_dialog();
                            }
                        }
                    });
                });
        });
    }

    fn draw_poster_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        item: &LibraryItem,
        card_w: f32,
        thumb_h: f32,
    ) {
        let is_selected = self.selected_id.as_deref() == Some(item.id.as_str());
        let is_active = self.active_id.as_deref() == Some(item.id.as_str());

        let footer_h = 54.0;
        let card_h = thumb_h + footer_h;
        let (card_rect, card_resp) =
            ui.allocate_exact_size(egui::vec2(card_w, card_h), egui::Sense::click());
        let hovered = card_resp.hovered();
        let hover_t = ctx.animate_bool(card_resp.id.with("hover"), hovered);
        if hover_t > 0.0 && hover_t < 1.0 {
            ctx.request_repaint();
        }

        let card_fill = lerp_color32(BG_CARD, BG_CARD_HOVER, hover_t);
        let (border_w, border_col) = if is_selected {
            (2.0, ACCENT_CYAN)
        } else {
            (1.0, lerp_color32(BORDER_SUBTLE, ACCENT_CYAN, hover_t * 0.35))
        };

        ui.painter()
            .rect_filled(card_rect, CornerRadius::same(10), card_fill);

        // Top 16:9 thumbnail inset cleanly by 4px with clipped 1.0 -> 1.02 hover zoom.
        let thumb_rect = egui::Rect::from_min_size(
            card_rect.min + egui::vec2(4.0, 4.0),
            egui::vec2(card_w - 8.0, thumb_h - 4.0),
        );
        let thumb_path = if self.show_original_preview {
            &item.thumb_orig_path
        } else {
            &item.thumb_ascii_path
        };
        if let Some(tex) = self.texture_for_path(ctx, thumb_path) {
            let zoom = 1.0 + 0.02 * hover_t;
            let half = 0.5 / zoom;
            let uv = egui::Rect::from_min_max(
                egui::pos2(0.5 - half, 0.5 - half),
                egui::pos2(0.5 + half, 0.5 + half),
            );
            let mut thumb_ui = ui.new_child(egui::UiBuilder::new().max_rect(thumb_rect));
            thumb_ui.add(
                egui::Image::new((tex, thumb_rect.size()))
                    .uv(uv)
                    .corner_radius(CornerRadius::same(8)),
            );
        }

        // Floating top-left IMG/VID pill over thumbnail.
        let badge = match item.media_type {
            MediaType::Image => "IMG",
            MediaType::Video => "VID",
        };
        paint_overlay_pill(
            ui.painter(),
            thumb_rect.min + egui::vec2(8.0, 8.0),
            badge,
            Color32::from_rgba_unmultiplied(9, 9, 11, 200),
            BORDER_SUBTLE,
            TEXT_PRIMARY,
        );

        // Floating top-right ACTIVE pill with cyan indicator dot when this wallpaper is applied.
        if is_active {
            let active_w = 64.0;
            let pill_min = egui::pos2(thumb_rect.max.x - active_w - 8.0, thumb_rect.min.y + 8.0);
            paint_active_pill(ui.painter(), pill_min, hover_t);
        }

        // Bottom footer (10px horizontal padding).
        let footer_rect = egui::Rect::from_min_max(
            egui::pos2(card_rect.min.x + 10.0, card_rect.min.y + thumb_h + 6.0),
            egui::pos2(card_rect.max.x - 10.0, card_rect.max.y - 8.0),
        );
        let mut footer_ui = ui.new_child(egui::UiBuilder::new().max_rect(footer_rect));
        footer_ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let clean_title = clean_display_title(&item.title);
            ui.add(
                egui::Label::new(
                    RichText::new(clean_title)
                        .strong()
                        .size(13.0)
                        .color(TEXT_PRIMARY),
                )
                .truncate(),
            );
            let cs = item.effective_cell_size();
            let detail_txt = if item.custom_cell_size.is_some() {
                format!("Custom {}×{}", cs.width, cs.height)
            } else {
                item.detail.label().replace('x', "×")
            };
            ui.add(
                egui::Label::new(
                    RichText::new(format!("{} · {}", item.style.label(), detail_txt))
                        .size(11.5)
                        .color(TEXT_MUTED),
                )
                .truncate(),
            );
        });

        ui.painter().rect_stroke(
            card_rect,
            CornerRadius::same(10),
            Stroke::new(border_w, border_col),
            egui::StrokeKind::Inside,
        );

        let resp = card_resp
            .on_hover_text(&item.title)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() && self.selected_id.as_deref() != Some(item.id.as_str()) {
            let prev = self.last_selected_source.clone();
            self.selected_id = Some(item.id.clone());
            self.last_selected_source =
                Some((item.thumb_orig_path.clone(), item.style.color_mode()));
            self.start_preview_transition(ctx, prev, item);
        }
    }

    fn draw_header_badge(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
        let hover_t = ctx.animate_bool(resp.id.with("badge_hover"), resp.hovered());
        let pulse_t = self
            .apply_pulse_started
            .and_then(|t| {
                let s = t.elapsed().as_secs_f32();
                if s < 0.75 {
                    Some(s / 0.75)
                } else {
                    None
                }
            });

        let animating = (hover_t > 0.0) || pulse_t.is_some();
        if animating {
            ctx.request_repaint();
        }
        let time = ctx.input(|i| i.time) as f32;

        let painter = ui.painter_at(rect);
        let border_col = lerp_color32(
            BORDER_SUBTLE,
            ACCENT_CYAN,
            (hover_t * 0.65).max(pulse_t.map(|p| 1.0 - p).unwrap_or(0.0)),
        );
        painter.rect(
            rect,
            CornerRadius::same(7),
            Color32::from_rgb(11, 13, 18),
            Stroke::new(1.0, border_col),
            egui::StrokeKind::Inside,
        );

        // Upper-left crisp light bars + diagonal cyan cascade frontier + lower-right animated 3x3 glyphs.
        let p = rect.min;
        painter.rect_filled(
            egui::Rect::from_min_size(p + egui::vec2(5.0, 6.0), egui::vec2(10.0, 2.2)),
            CornerRadius::same(1),
            TEXT_PRIMARY,
        );
        painter.rect_filled(
            egui::Rect::from_min_size(p + egui::vec2(5.0, 10.0), egui::vec2(7.0, 2.2)),
            CornerRadius::same(1),
            Color32::from_rgb(200, 204, 214),
        );
        painter.rect_filled(
            egui::Rect::from_min_size(p + egui::vec2(5.0, 14.0), egui::vec2(4.0, 2.2)),
            CornerRadius::same(1),
            TEXT_MUTED,
        );
        painter.line_segment(
            [p + egui::vec2(5.0, 22.0), p + egui::vec2(22.0, 5.0)],
            Stroke::new(1.8, ACCENT_CYAN),
        );

        let glyphs = ['#', '+', ':'];
        for row in 0..3 {
            for col in 0..3 {
                if row + col < 2 {
                    continue;
                }
                let gx = 13.0 + col as f32 * 4.5;
                let gy = 13.0 + row as f32 * 4.5;
                let phase = (time * 5.0 + col as f32 * 0.9 + row as f32 * 0.6).sin() * 0.5 + 0.5;
                let sweep = pulse_t
                    .map(|pt| {
                        let d = (pt * 1.4 - (col + row) as f32 * 0.25).clamp(0.0, 1.0);
                        (1.0 - (d - 0.5).abs() * 2.0).max(0.0)
                    })
                    .unwrap_or(0.0);
                let glow = (hover_t * phase * 0.65).max(sweep);
                let col_c = lerp_color32(Color32::from_rgb(130, 142, 162), ACCENT_CYAN_TEXT, glow);
                let ch = glyphs[(row + col) % glyphs.len()];
                painter.text(
                    p + egui::vec2(gx, gy),
                    egui::Align2::CENTER_CENTER,
                    ch,
                    egui::FontId::monospace(6.5),
                    col_c,
                );
            }
        }
    }

    fn draw_toast(&mut self, ctx: &egui::Context) {
        let Some(toast) = &self.toast else {
            return;
        };
        let elapsed = toast.created_at.elapsed().as_secs_f32();
        let total = 3.1;
        if elapsed >= total {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(16));

        let alpha = if elapsed < 0.18 {
            elapsed / 0.18
        } else if elapsed > total - 0.35 {
            ((total - elapsed) / 0.35).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let slide = (1.0 - (elapsed / 0.20).min(1.0)) * 12.0;
        let a_u8 = (alpha * 255.0).round() as u8;

        let (bg, border, fg) = if toast.is_error {
            (
                Color32::from_rgba_unmultiplied(38, 18, 21, a_u8),
                Color32::from_rgba_unmultiplied(239, 68, 68, a_u8),
                Color32::from_rgba_unmultiplied(252, 165, 165, a_u8),
            )
        } else {
            (
                Color32::from_rgba_unmultiplied(15, 28, 40, a_u8),
                Color32::from_rgba_unmultiplied(56, 189, 248, a_u8),
                Color32::from_rgba_unmultiplied(125, 211, 252, a_u8),
            )
        };

        egui::Area::new(egui::Id::unique("studio_toast"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-368.0, -18.0 + slide))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(bg)
                    .stroke(Stroke::new(1.0, border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&toast.message).size(12.5).color(fg));
                    });
            });
    }
    fn handle_community_events(&mut self, ctx: &egui::Context) {
        let events = self.community.drain_events(&self.library);
        if !events.is_empty() {
            ctx.request_repaint();
        }
        for ev in events {
            match ev {
                CommunityEvent::ManifestLoaded {
                    warning: Some(w), ..
                } => {
                    self.set_status(w, false);
                }
                CommunityEvent::ManifestLoaded { warning: None, .. } => {}
                CommunityEvent::TreeLoaded {
                    result: Err(err), ..
                } => {
                    self.set_status(format!("Community sync failed: {err}"), true);
                }
                CommunityEvent::TreeLoaded { result: Ok(_), .. } => {}
                CommunityEvent::CustomRepoResolved { result: Ok(pack) } => {
                    self.set_status(format!("Added repository {} ({})", pack.name, pack.credit), false);
                }
                CommunityEvent::CustomRepoResolved { result: Err(err) } => {
                    self.set_status(format!("Invalid GitHub repo: {err}"), true);
                }
                CommunityEvent::WallpaperDownloaded {
                    wallpaper,
                    result: Ok(cached_path),
                    goal,
                } => match goal {
                    DownloadGoal::PreviewOnly => {
                        self.set_status(
                            format!("Cached video preview for {}", wallpaper.name),
                            false,
                        );
                    }
                    DownloadGoal::ImportOnly => {
                        self.import_cached_community_wallpaper(&wallpaper, &cached_path, false);
                    }
                    DownloadGoal::ImportAndApply => {
                        self.import_cached_community_wallpaper(&wallpaper, &cached_path, true);
                    }
                },
                CommunityEvent::WallpaperDownloaded {
                    wallpaper,
                    result: Err(err),
                    ..
                } => {
                    self.set_status(format!("Failed to download {}: {err}", wallpaper.name), true);
                }
                CommunityEvent::ThumbReady { .. } => {}
            }
        }
    }

    fn import_cached_community_wallpaper(
        &mut self,
        wallpaper: &library::CommunityWallpaper,
        cached_path: &Path,
        auto_apply: bool,
    ) {
        match self.library.import_path(cached_path) {
            Ok(item) => {
                let item_id = item.id.clone();
                if let Some(slot) = self.library.store.items.iter_mut().find(|i| i.id == item_id) {
                    if slot.title.is_empty() {
                        slot.title = wallpaper.name.clone();
                    }
                }
                let _ = self.library.save();
                self.selected_id = Some(item_id.clone());
                self.thumb_epoch += 1;

                if auto_apply {
                    self.apply_pulse_started = Some(Instant::now());
                    match apply_wallpaper(&mut self.library, &item_id) {
                        Ok(msg) => {
                            self.active_id = Some(item_id);
                            self.set_status(msg, false);
                        }
                        Err(err) => {
                            self.set_status(format!("Apply failed: {err}"), true);
                        }
                    }
                } else {
                    self.set_status(format!("Downloaded & imported {}", wallpaper.name), false);
                }
            }
            Err(err) => {
                self.set_status(format!("Import failed: {err}"), true);
            }
        }
    }
}

impl eframe::App for StudioApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.step_preview_transition(&ctx);

        if self.last_power_poll.elapsed() >= Duration::from_secs(4) {
            self.last_power_poll = Instant::now();
            self.power_state = detect_power_state();
        }
        self.poll_update_check(&ctx);
        if self.checking_updates {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        self.handle_community_events(&ctx);

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() {
            self.import_files(dropped);
        }

        self.draw_top_bar(ui);
        if self.filter == MediaFilter::Community {
            if self.community.loading_manifest
                || self.community.loading_tree
                || self.community.resolving_repo
                || self.community.downloading_key.is_some()
                || self.community.has_pending_thumbs()
            {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            let thumb_epoch = self.thumb_epoch;
            let textures = &mut self.textures;
            let mut tex_lookup = |c: &egui::Context, p: &Path| {
                lookup_texture_cached(textures, thumb_epoch, c, p)
            };
            let insp_action = draw_community_inspector(
                ui,
                &ctx,
                &mut self.community,
                &self.library,
                &mut tex_lookup,
            );
            let grid_action = draw_community_panel(
                ui,
                &ctx,
                &mut self.community,
                &self.library,
                &self.search,
                &mut tex_lookup,
            );

            if let Some(act) = insp_action {
                match act {
                    CommunityInspectorAction::Download { wallpaper, goal } => {
                        self.community
                            .trigger_download(&self.library, wallpaper, goal);
                    }
                    CommunityInspectorAction::ImportAndApplyCached {
                        wallpaper,
                        cached_path,
                        auto_apply,
                    } => {
                        self.import_cached_community_wallpaper(
                            &wallpaper,
                            &cached_path,
                            auto_apply,
                        );
                    }
                    CommunityInspectorAction::SelectLocalItem(id) => {
                        self.selected_id = Some(id);
                        self.filter = MediaFilter::All;
                    }
                    CommunityInspectorAction::OpenGithubUrl(url) => {
                        if let Err(err) = open_github_url_safely(&url) {
                            self.set_status(err, true);
                        }
                    }
                }
            }

            match grid_action {
                CommunityGridAction::None => {}
                CommunityGridAction::Select(w) => {
                    self.community.selected_wallpaper = Some(w);
                }
                CommunityGridAction::Download { wallpaper, goal } => {
                    self.community.selected_wallpaper = Some(wallpaper.clone());
                    self.community
                        .trigger_download(&self.library, wallpaper, goal);
                }
                CommunityGridAction::ImportCached {
                    wallpaper,
                    cached_path,
                    auto_apply,
                } => {
                    self.community.selected_wallpaper = Some(wallpaper.clone());
                    self.import_cached_community_wallpaper(&wallpaper, &cached_path, auto_apply);
                }
                CommunityGridAction::SelectLocal(id) => {
                    self.selected_id = Some(id);
                    self.filter = MediaFilter::All;
                }
                CommunityGridAction::RefreshSelectedPack => {
                    if let Some(pack) = self.community.selected_pack().cloned() {
                        self.community.trigger_tree_fetch(&self.library, pack, true);
                    }
                }
                CommunityGridAction::SyncManifest => {
                    self.community.trigger_manifest_sync(&self.library);
                    if let Some(pack) = self.community.selected_pack().cloned() {
                        self.community.trigger_tree_fetch(&self.library, pack, true);
                    }
                }
                CommunityGridAction::RemoveCustomPack(id) => {
                    self.community.packs.retain(|p| p.id != id);
                    let _ = save_custom_packs(self.library.data_dir(), &self.community.packs);
                    self.community.selected_pack_id =
                        self.community.packs.first().map(|p| p.id.clone());
                    self.community.selected_category = None;
                    self.community.selected_wallpaper = None;
                    if let Some(pack) = self.community.selected_pack().cloned() {
                        self.community
                            .trigger_tree_fetch(&self.library, pack, false);
                    } else {
                        self.community.items.clear();
                    }
                }
                CommunityGridAction::OpenUrl(url) => {
                    if let Err(err) = open_github_url_safely(&url) {
                        self.set_status(err, true);
                    }
                }
            }
        } else {
            self.draw_inspector(ui);
            self.draw_grid(ui);
        }
        self.draw_toast(&ctx);
    }
}

fn configure_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_WINDOW;
    visuals.panel_fill = BG_PANEL;
    visuals.extreme_bg_color = BG_TRACK;
    visuals.faint_bg_color = BG_CARD;
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = BG_CARD;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
    visuals.widgets.hovered.bg_fill = BG_CARD_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_HOVER);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    visuals.widgets.active.bg_fill = CTA_FILL_HOVER;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_CYAN);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
    visuals.selection.bg_fill = ACCENT_CYAN_TINT;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_CYAN);
    ctx.set_visuals(visuals);
}

fn load_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color_img = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture("studio_logo", color_img, egui::TextureOptions::LINEAR))
}

fn lookup_texture_cached(
    textures: &mut HashMap<PathBuf, CachedTexture>,
    thumb_epoch: u64,
    ctx: &egui::Context,
    path: &Path,
) -> Option<egui::TextureId> {
    if let Some(cached) = textures.get(path) {
        if cached.version == thumb_epoch {
            return Some(cached.handle.id());
        }
    }
    let img = image::open(path).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color_img = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let handle = ctx.load_texture(
        format!("thumb:{}:{}", path.display(), thumb_epoch),
        color_img,
        egui::TextureOptions::LINEAR,
    );
    let id = handle.id();
    textures.insert(
        path.to_path_buf(),
        CachedTexture {
            version: thumb_epoch,
            handle,
        },
    );
    Some(id)
}

pub(crate) fn draw_section_heading(ui: &mut egui::Ui, label: &str) {
    let spaced: String = label
        .chars()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    ui.label(
        RichText::new(spaced)
            .size(10.5)
            .strong()
            .color(TEXT_MUTED),
    );
}

pub(crate) fn draw_pill_badge(
    ui: &mut egui::Ui,
    text: &str,
    fill: Color32,
    border: Color32,
    fg: Color32,
    monospace: bool,
) {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            let mut rt = RichText::new(text).size(11.0).color(fg);
            if monospace {
                rt = rt.monospace().strong();
            }
            ui.label(rt);
        });
}

pub(crate) fn draw_choice_pill(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    size: egui::Vec2,
) -> bool {
    let (fill, border, fg) = if active {
        (ACCENT_CYAN_TINT, ACCENT_CYAN, ACCENT_CYAN_TEXT)
    } else {
        (BG_CARD, BORDER_SUBTLE, TEXT_PRIMARY)
    };
    let btn = egui::Button::new(RichText::new(label).size(12.5).color(fg))
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(8))
        .min_size(size);
    ui.add(btn)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub(crate) fn paint_overlay_pill(
    painter: &egui::Painter,
    min: egui::Pos2,
    text: &str,
    fill: Color32,
    border: Color32,
    fg: Color32,
) {
    let font = egui::FontId::monospace(10.5);
    let galley = painter.layout_no_wrap(text.to_string(), font, fg);
    let rect = egui::Rect::from_min_size(
        min,
        galley.size() + egui::vec2(12.0, 6.0),
    );
    painter.rect(
        rect,
        CornerRadius::same(6),
        fill,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + egui::vec2(6.0, 3.0), galley, fg);
}

pub(crate) fn clean_display_title(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [".1920x1080", ".3840x2160", ".2560x1440", ".1280x720", "_1920x1080"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            if !stripped.is_empty() {
                s = stripped.to_string();
            }
        }
    }
    s.replace('_', " ")
}

fn load_rgba_or_obsidian(path: &Path) -> RgbaFrame {
    if let Ok(img) = image::open(path) {
        let rgba = img.to_rgba8();
        if let Ok(frame) = RgbaFrame::new(rgba.width(), rgba.height(), rgba.into_raw()) {
            return frame;
        }
    }
    RgbaFrame::new(64, 64, [10, 10, 12, 255].repeat(64 * 64)).expect("fallback 64x64")
}

fn lerp_color32(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

fn paint_active_pill(painter: &egui::Painter, min: egui::Pos2, hover_t: f32) {
    let font = egui::FontId::monospace(10.5);
    let galley = painter.layout_no_wrap("ACTIVE".to_string(), font, ACCENT_CYAN_TEXT);
    let rect = egui::Rect::from_min_size(min, galley.size() + egui::vec2(22.0, 6.0));
    painter.rect(
        rect,
        CornerRadius::same(6),
        ACCENT_CYAN_TINT,
        Stroke::new(1.0, ACCENT_CYAN),
        egui::StrokeKind::Inside,
    );
    let dot_center = egui::pos2(rect.min.x + 8.5, rect.center().y);
    let glow_r = 4.5 + hover_t * 1.2;
    painter.circle_filled(
        dot_center,
        glow_r,
        Color32::from_rgba_unmultiplied(56, 189, 248, 70),
    );
    painter.circle_filled(dot_center, 2.5, ACCENT_CYAN);
    painter.galley(rect.min + egui::vec2(15.0, 3.0), galley, ACCENT_CYAN_TEXT);
}
