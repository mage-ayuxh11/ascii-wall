mod app;
mod apply;

use anyhow::Result;
use eframe::egui;

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ASCII Wall Studio")
            .with_inner_size([1180.0, 740.0])
            .with_min_inner_size([840.0, 520.0]),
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
