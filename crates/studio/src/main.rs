#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod apply;
mod community_ui;
mod tray;
mod workers;

use std::sync::Arc;

use anyhow::Result;
use eframe::egui;

pub(crate) const APP_ICON_PNG: &[u8] = include_bytes!("../../../packaging/icons/ascii-wall.png");

fn load_app_icon() -> Option<Arc<egui::IconData>> {
    // Use assets/mage-penguin.png if present; otherwise keep packaging/icons/ascii-wall.png.
    let rel_penguin = std::path::Path::new("assets/mage-penguin.png");
    if rel_penguin.is_file() {
        let (rgba, width, height) = tray::load_mascot_icon_rgba(64);
        return Some(Arc::new(egui::IconData {
            rgba,
            width,
            height,
        }));
    }
    let img = image::load_from_memory(APP_ICON_PNG).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(Arc::new(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }))
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ASCII Wall Studio")
        .with_app_id("ascii-wall-studio")
        .with_inner_size([1240.0, 780.0])
        .with_min_inner_size([860.0, 540.0]);

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "ASCII Wall Studio",
        options,
        Box::new(|cc| Ok(Box::new(app::StudioApp::new(cc)?))),
    )
    .map_err(|err| anyhow::anyhow!("eframe error: {err}"))?;

    Ok(())
}
