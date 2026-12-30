use std::collections::HashMap;
use std::path::{Path, PathBuf};

use core_render::{CellSize, StylePreset};
use eframe::egui;
use library::{DetailPreset, GpuBackend, LibraryItem, LibraryManager, ManualOverrides, MediaType};

use crate::apply::apply_wallpaper;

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
    thumb_epoch: u64,
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, anyhow::Error> {
        configure_theme(&cc.egui_ctx);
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
            (n, Some(err)) => self.set_status(format!("Imported {n}; error: {err}"), true),
            _ => {}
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
        egui::Panel::top("top_bar")
            .frame(
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(14, 14, 18))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(32, 32, 42))),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("ASCII WALL STUDIO")
                            .monospace()
                            .strong()
                            .size(16.0)
                            .color(egui::Color32::from_rgb(92, 225, 230)),
                    );
                    ui.add_space(12.0);

                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("+ Add Media").strong().color(
                                    egui::Color32::from_rgb(10, 10, 12),
                                ),
                            )
                            .fill(egui::Color32::from_rgb(46, 255, 89)),
                        )
                        .clicked()
                    {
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

                    ui.separator();
                    for (filter, label) in [
                        (MediaFilter::All, "All"),
                        (MediaFilter::Images, "Images"),
                        (MediaFilter::Videos, "Videos"),
                    ] {
                        if ui.selectable_label(self.filter == filter, label).clicked() {
                            self.filter = filter;
                        }
                    }

                    ui.separator();
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text("Search wallpapers...")
                            .desired_width(220.0),
                    );

                    if let Some((msg, is_err)) = &self.status_message {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let color = if *is_err {
                                egui::Color32::from_rgb(255, 110, 110)
                            } else {
                                egui::Color32::from_rgb(120, 240, 160)
                            };
                            ui.label(egui::RichText::new(msg).small().color(color));
                        });
                    }
                });
            });
    }

    fn draw_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(selected_id) = self.selected_id.clone() else {
            return;
        };

        let mut item_clone: Option<LibraryItem> = self
            .library
            .store
            .items
            .iter()
            .find(|i| i.id == selected_id)
            .cloned();

        let Some(mut item) = item_clone.take() else {
            return;
        };

        let mut needs_thumb_refresh = false;
        let mut gpu_backend_changed = false;
        let mut request_apply = false;
        let mut request_export = false;
        let mut request_remove = false;

        let ctx = ui.ctx().clone();
        egui::Panel::right("inspector_panel")
            .exact_size(340.0)
            .frame(
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(14, 14, 18))
                    .inner_margin(egui::Margin::same(14))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(32, 32, 42))),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading(egui::RichText::new(&item.title).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let badge = match item.media_type {
                                MediaType::Image => "IMG",
                                MediaType::Video => "VID",
                            };
                            ui.label(
                                egui::RichText::new(badge)
                                    .monospace()
                                    .small()
                                    .color(egui::Color32::from_rgb(92, 225, 230)),
                            );
                        });
                    });

                    ui.add_space(6.0);
                    let preview_path = if self.show_original_preview {
                        item.thumb_orig_path.clone()
                    } else {
                        item.thumb_ascii_path.clone()
                    };
                    if let Some(tex_id) = self.texture_for_path(&ctx, &preview_path) {
                        let w = ui.available_width();
                        let h = w * (270.0 / 480.0);
                        ui.image((tex_id, egui::vec2(w, h)));
                    }

                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.show_original_preview, "Compare Original");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "p50 {:.2} | sobel {:.2}",
                                    item.auto_params.luma_p50, item.auto_params.sobel_p90
                                ))
                                .monospace()
                                .small()
                                .color(egui::Color32::GRAY),
                            );
                        });
                    });

                    ui.add_space(10.0);
                    ui.label(egui::RichText::new("Style").strong());
                    ui.horizontal_wrapped(|ui| {
                        for preset in StylePreset::ALL {
                            if ui
                                .selectable_label(item.style == preset, preset.label())
                                .clicked()
                                && item.style != preset
                            {
                                item.style = preset;
                                item.manual_overrides = None;
                                needs_thumb_refresh = true;
                            }
                        }
                    });

                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Detail").strong());
                    ui.horizontal_wrapped(|ui| {
                        for detail in DetailPreset::ALL {
                            let active = item.custom_cell_size.is_none() && item.detail == detail;
                            if ui.selectable_label(active, detail.label()).clicked() && !active {
                                item.detail = detail;
                                item.custom_cell_size = None;
                                needs_thumb_refresh = true;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        let current_cs = item.effective_cell_size();
                        let mut cw = current_cs.width;
                        let mut ch = current_cs.height;
                        ui.label(egui::RichText::new("Cell W×H:").small().color(egui::Color32::GRAY));
                        let w_changed = ui
                            .add(egui::DragValue::new(&mut cw).range(3..=32).speed(0.2))
                            .changed();
                        ui.label("×");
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

                    ui.add_space(14.0);
                    if ui
                        .add_sized(
                            [ui.available_width(), 36.0],
                            egui::Button::new(
                                egui::RichText::new("Apply Wallpaper")
                                    .strong()
                                    .size(14.0)
                                    .color(egui::Color32::from_rgb(10, 10, 12)),
                            )
                            .fill(egui::Color32::from_rgb(46, 255, 89)),
                        )
                        .clicked()
                    {
                        request_apply = true;
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Export ASCII PNG").clicked() {
                            request_export = true;
                        }
                        if ui
                            .button(
                                egui::RichText::new("Remove")
                                    .color(egui::Color32::from_rgb(255, 120, 120)),
                            )
                            .clicked()
                        {
                            request_remove = true;
                        }
                    });

                    ui.add_space(12.0);
                    egui::CollapsingHeader::new("Advanced (Auto)")
                        .default_open(false)
                        .show(ui, |ui| {
                            let effective =
                                item.effective_render_config(self.library.shader_path().to_path_buf());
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

                            if ui.button("Reset to Auto").clicked() {
                                item.manual_overrides = None;
                                item.custom_cell_size = None;
                                item.detail = DetailPreset::from_cell_size(
                                    item.auto_params.recommended_cell_size,
                                );
                                needs_thumb_refresh = true;
                            }

                            ui.separator();
                            ui.label(
                                egui::RichText::new("Wayland GPU Backend (Niri/Hyprland)")
                                    .small()
                                    .color(egui::Color32::GRAY),
                            );
                            ui.horizontal_wrapped(|ui| {
                                for backend in GpuBackend::ALL {
                                    let active = self.library.store.gpu_backend == backend;
                                    if ui.selectable_label(active, backend.label()).clicked()
                                        && !active
                                    {
                                        self.library.store.gpu_backend = backend;
                                        gpu_backend_changed = true;
                                    }
                                }
                            });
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
                    .fill(egui::Color32::from_rgb(10, 10, 12))
                    .inner_margin(egui::Margin::same(14)),
            )
            .show(ui, |ui| {
                if ids.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            egui::RichText::new(
                                "Library is empty.\nClick '+ Add Media' or drag & drop images/videos here.",
                            )
                            .color(egui::Color32::GRAY)
                            .size(15.0),
                        );
                    });
                    return;
                }

                egui::ScrollArea::vertical().show(ui, |ui| {
                    let avail = ui.available_width();
                    let spacing = 12.0;
                    let cols = ((avail / 250.0).floor() as usize).max(1);
                    let card_w = ((avail - spacing * (cols.saturating_sub(1) as f32)) / cols as f32)
                        .max(180.0);
                    let thumb_h = card_w * (270.0 / 480.0);

                    for row in ids.chunks(cols) {
                        ui.horizontal(|ui| {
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
                                let is_selected = self.selected_id.as_deref() == Some(id);
                                let is_active = self.active_id.as_deref() == Some(id);

                                let border_color = if is_active {
                                    egui::Color32::from_rgb(46, 255, 89)
                                } else if is_selected {
                                    egui::Color32::from_rgb(92, 225, 230)
                                } else {
                                    egui::Color32::from_rgb(32, 32, 42)
                                };

                                let frame = egui::Frame::new()
                                    .fill(egui::Color32::from_rgb(16, 16, 21))
                                    .stroke(egui::Stroke::new(
                                        if is_active || is_selected { 2.0 } else { 1.0 },
                                        border_color,
                                    ))
                                    .corner_radius(6.0)
                                    .inner_margin(egui::Margin::same(6));

                                let resp = frame.show(ui, |ui| {
                                    ui.set_width(card_w - 14.0);
                                    let thumb_w = card_w - 14.0;
                                    let thumb_path = if self.show_original_preview {
                                        &item.thumb_orig_path
                                    } else {
                                        &item.thumb_ascii_path
                                    };
                                    if let Some(tex) = self.texture_for_path(&ctx, thumb_path) {
                                        let img_resp = ui.add(
                                            egui::Image::new((tex, egui::vec2(thumb_w, thumb_h)))
                                                .sense(egui::Sense::click()),
                                        );
                                        if img_resp.hovered() && !self.show_original_preview {
                                            if let Some(orig_tex) =
                                                self.texture_for_path(&ctx, &item.thumb_orig_path)
                                            {
                                                ui.painter().image(
                                                    orig_tex,
                                                    img_resp.rect,
                                                    egui::Rect::from_min_max(
                                                        egui::pos2(0.0, 0.0),
                                                        egui::pos2(1.0, 1.0),
                                                    ),
                                                    egui::Color32::WHITE,
                                                );
                                            }
                                        }
                                        if img_resp.clicked() {
                                            self.selected_id = Some(item.id.clone());
                                        }
                                    }

                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        let badge = match item.media_type {
                                            MediaType::Image => "IMG",
                                            MediaType::Video => "VID",
                                        };
                                        ui.label(
                                            egui::RichText::new(badge)
                                                .monospace()
                                                .small()
                                                .color(egui::Color32::from_rgb(92, 225, 230)),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&item.title).strong(),
                                            )
                                            .truncate(),
                                        );
                                    });
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} • {}",
                                            item.style.label(),
                                            item.detail.label()
                                        ))
                                        .small()
                                        .color(egui::Color32::GRAY),
                                    );
                                });

                                if resp.response.interact(egui::Sense::click()).clicked() {
                                    self.selected_id = Some(item.id);
                                }
                            }
                        });
                        ui.add_space(spacing);
                    }
                });
            });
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
    visuals.window_fill = egui::Color32::from_rgb(10, 10, 12);
    visuals.panel_fill = egui::Color32::from_rgb(14, 14, 18);
    visuals.extreme_bg_color = egui::Color32::from_rgb(8, 8, 10);
    ctx.set_visuals(visuals);
}
