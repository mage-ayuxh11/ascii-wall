use std::collections::HashMap;
use std::path::{Path, PathBuf};

use core_render::{CellSize, StylePreset};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use library::{DetailPreset, GpuBackend, LibraryItem, LibraryManager, ManualOverrides, MediaType};

use crate::apply::apply_wallpaper;
use crate::APP_ICON_PNG;

// Studio color system (#09090B obsidian + #38BDF8 ice-cyan + #F4F4F5 high-contrast primary)
const BG_WINDOW: Color32 = Color32::from_rgb(9, 9, 11);
const BG_PANEL: Color32 = Color32::from_rgb(17, 18, 23);
const BG_TRACK: Color32 = Color32::from_rgb(12, 13, 17);
const BG_CARD: Color32 = Color32::from_rgb(22, 24, 31);
const BG_CARD_HOVER: Color32 = Color32::from_rgb(28, 31, 40);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(36, 39, 49);
const BORDER_HOVER: Color32 = Color32::from_rgb(56, 61, 77);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(244, 244, 245);
const TEXT_MUTED: Color32 = Color32::from_rgb(142, 149, 165);
const CTA_FILL: Color32 = Color32::from_rgb(244, 244, 245);
const CTA_FILL_HOVER: Color32 = Color32::from_rgb(228, 228, 231);
const CTA_TEXT: Color32 = Color32::from_rgb(9, 9, 11);
const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248);
const ACCENT_CYAN_TINT: Color32 = Color32::from_rgb(17, 36, 51);
const ACCENT_CYAN_TEXT: Color32 = Color32::from_rgb(125, 211, 252);
const DANGER_RED: Color32 = Color32::from_rgb(239, 68, 68);
const DANGER_RED_BG: Color32 = Color32::from_rgb(38, 18, 21);

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum MediaFilter {
    All,
    Images,
    Videos,
}

struct CachedTexture {
    version: u64,
    handle: egui::TextureHandle,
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
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, anyhow::Error> {
        configure_theme(&cc.egui_ctx);
        let logo_tex = load_logo_texture(&cc.egui_ctx);

        let library = LibraryManager::open_default()?;
        let active_id = library.load_active_state().map(|s| s.item_id);
        let selected_id = active_id
            .clone()
            .or_else(|| library.store.items.first().map(|i| i.id.clone()));

        Ok(Self {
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
        })
    }

    fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_message = Some((msg.into(), is_error));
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
        if let Some(cached) = self.textures.get(path) {
            if cached.version == self.thumb_epoch {
                return Some(cached.handle.id());
            }
        }
        let img = image::open(path).ok()?.to_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        let color_img = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
        let handle = ctx.load_texture(
            format!("thumb:{}:{}", path.display(), self.thumb_epoch),
            color_img,
            egui::TextureOptions::LINEAR,
        );
        let id = handle.id();
        self.textures.insert(
            path.to_path_buf(),
            CachedTexture {
                version: self.thumb_epoch,
                handle,
            },
        );
        Some(id)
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
                MediaFilter::All => true,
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

                    // Left zone: 24x24 app logo + "ASCII Wall" + subtle "Studio" pill.
                    let mut left_end_x = full_rect.left();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if let Some(logo) = &self.logo_tex {
                            ui.add(
                                egui::Image::new((logo.id(), egui::vec2(24.0, 24.0)))
                                    .corner_radius(CornerRadius::same(6)),
                            );
                        }
                        ui.label(
                            RichText::new("ASCII Wall")
                                .strong()
                                .size(15.5)
                                .color(TEXT_PRIMARY),
                        );
                        draw_pill_badge(ui, "Studio", BG_CARD, BORDER_SUBTLE, TEXT_MUTED, false);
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
                    if center_avail >= 210.0 {
                        let center_x = full_rect.center().x.clamp(
                            left_end_x + 12.0 + 130.0,
                            (right_start_x - 12.0 - 130.0).max(left_end_x + 12.0 + 130.0),
                        );
                        let center_rect = egui::Rect::from_center_size(
                            egui::pos2(center_x, full_rect.center().y),
                            egui::vec2(center_avail.min(280.0), 34.0),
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
                                        ui.horizontal(|ui| {
                                            for (filter, label, count) in [
                                                (MediaFilter::All, "All", total_count),
                                                (MediaFilter::Images, "Images", img_count),
                                                (MediaFilter::Videos, "Videos", vid_count),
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
                                                let text = format!("{label} {count}");
                                                let btn = egui::Button::new(
                                                    RichText::new(text)
                                                        .size(12.5)
                                                        .color(text_col),
                                                )
                                                .fill(fill)
                                                .stroke(Stroke::new(1.0, stroke_col))
                                                .corner_radius(CornerRadius::same(6))
                                                .min_size(egui::vec2(64.0, 26.0));
                                                if ui
                                                    .add(btn)
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    self.filter = filter;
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

                        // Hero 16:9 Preview with floating Original/ASCII toggle pill.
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
                        if let Some(tex_id) = self.texture_for_path(&ctx, &preview_path) {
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

                        ui.add_space(10.0);

                        // Primary CTA: full-width 40px "Apply Wallpaper" (#F4F4F5 on #09090B).
                        let apply_btn = egui::Button::new(
                            RichText::new("Apply Wallpaper")
                                .strong()
                                .size(14.0)
                                .color(CTA_TEXT),
                        )
                        .fill(CTA_FILL)
                        .stroke(Stroke::NONE)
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
        } else if gpu_backend_changed {
            if let Err(err) = self.library.save() {
                self.set_status(format!("Failed to save GPU preference: {err}"), true);
            }
        }

        if request_apply {
            match apply_wallpaper(&self.library, &item) {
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

        let card_fill = if hovered { BG_CARD_HOVER } else { BG_CARD };
        let (border_w, border_col) = if is_selected {
            (2.0, ACCENT_CYAN)
        } else if hovered {
            (1.0, BORDER_HOVER)
        } else {
            (1.0, BORDER_SUBTLE)
        };

        ui.painter()
            .rect_filled(card_rect, CornerRadius::same(10), card_fill);

        // Top 16:9 thumbnail inset cleanly by 4px with rounded corners.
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
            let mut thumb_ui = ui.new_child(egui::UiBuilder::new().max_rect(thumb_rect));
            thumb_ui.add(
                egui::Image::new((tex, thumb_rect.size())).corner_radius(CornerRadius::same(8)),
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

        // Floating top-right ACTIVE pill when this wallpaper is applied.
        if is_active {
            let active_w = 56.0;
            paint_overlay_pill(
                ui.painter(),
                egui::pos2(thumb_rect.max.x - active_w - 8.0, thumb_rect.min.y + 8.0),
                "ACTIVE",
                ACCENT_CYAN_TINT,
                ACCENT_CYAN,
                ACCENT_CYAN_TEXT,
            );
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
        if resp.clicked() {
            self.selected_id = Some(item.id.clone());
        }
    }
}

impl eframe::App for StudioApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let dropped: Vec<PathBuf> = ui.ctx().input(|i| {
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
        self.draw_inspector(ui);
        self.draw_grid(ui);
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

fn draw_section_heading(ui: &mut egui::Ui, label: &str) {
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

fn draw_pill_badge(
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

fn draw_choice_pill(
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

fn paint_overlay_pill(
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

fn clean_display_title(raw: &str) -> String {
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
