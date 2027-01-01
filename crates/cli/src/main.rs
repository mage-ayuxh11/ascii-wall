#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Parser, ValueEnum};
use core_render::{detect_power_state, CellSize, ColorMode, PerformanceMode, RenderConfig, TransitionType};

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliColorMode {
    Truecolor,
    Matrix,
    Amber,
    Mono,
}

impl From<CliColorMode> for ColorMode {
    fn from(mode: CliColorMode) -> Self {
        match mode {
            CliColorMode::Truecolor => ColorMode::Truecolor,
            CliColorMode::Matrix | CliColorMode::Mono => ColorMode::Matrix,
            CliColorMode::Amber => ColorMode::Amber,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum CliGpu {
    Auto,
    Radeon,
    Intel,
    Nvidia,
}

impl CliGpu {
    fn loader_driver_glob(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Radeon => Some("*radeon*"),
            Self::Intel => Some("*intel*"),
            Self::Nvidia => Some("*nvidia*"),
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum CliLayer {
    Background,
    Bottom,
}

impl From<CliLayer> for desktop_surface::WallpaperLayer {
    fn from(layer: CliLayer) -> Self {
        match layer {
            CliLayer::Background => desktop_surface::WallpaperLayer::Background,
            CliLayer::Bottom => desktop_surface::WallpaperLayer::Bottom,
        }
    }
}

/// GPU-accelerated ASCII wallpaper engine for Wayland (wlr-layer-shell).
#[derive(Debug, Parser)]
#[command(name = "ascii-wall", version, about)]
struct Cli {
    /// Path to input image (.png, .jpg, .webp, .gif) or video (.mp4, .mkv, .webm)
    #[arg(long)]
    input: PathBuf,

    /// ASCII character cell dimensions in pixels (WxH)
    #[arg(long, default_value = "8x16")]
    cell_size: CellSize,

    /// Target frame rate for video playback
    #[arg(long, default_value_t = 30)]
    fps: u32,

    /// Color rendering mode
    #[arg(long, value_enum, default_value_t = CliColorMode::Truecolor)]
    mode: CliColorMode,

    /// Luminance contrast multiplier
    #[arg(long, default_value_t = 1.2)]
    contrast: f32,

    /// CRT scanline strength (0.0 to 1.0)
    #[arg(long, default_value_t = 0.1)]
    scanlines: f32,

    /// Normalized Sobel edge threshold (0.0 to 1.0; 1.0 disables edge glyph overrides)
    #[arg(long, default_value_t = 0.28)]
    edge_threshold: f32,

    /// Disable directional edge glyph gradient reads to minimize GPU bandwidth on older iGPUs
    #[arg(long)]
    no_edges: bool,

    /// Raw luma floor below which flat regions drop cleanly to background color (0.0 to 1.0)
    #[arg(long, default_value_t = 0.06)]
    dark_floor: f32,

    /// Fraction of cell average color blended into cell backgrounds (default: 0.08 truecolor, 0.0 matrix/amber)
    #[arg(long)]
    bg_blend: Option<f32>,

    /// Ordered brightness character ramp from darkest to brightest
    #[arg(long, default_value = " .:-=+*#%@")]
    charset: String,

    /// Vulkan GPU driver preference to avoid loading unused ICDs on hybrid laptops
    #[arg(long, value_enum, default_value_t = CliGpu::Auto)]
    gpu: CliGpu,

    /// Wayland wlr-layer-shell layer for wallpaper stacking
    #[arg(long, value_enum, default_value_t = CliLayer::Background)]
    layer: CliLayer,

    /// Run inside a regular preview window instead of Wayland Layer::Background
    #[arg(long)]
    windowed: bool,

    /// Path to WGSL fragment shader
    #[arg(long, default_value = "shaders/ascii.wgsl")]
    shader: PathBuf,

    /// Optional startup transition animation (e.g. ascii_cascade, matrix_rain, none, random)
    #[arg(long, default_value = "none")]
    transition: TransitionType,

    /// Startup transition duration in milliseconds
    #[arg(long, default_value_t = 1100)]
    transition_ms: u32,

    /// Pause video playback when the desktop is covered by a maximized or fullscreen window
    #[arg(long)]
    pause_when_covered: bool,

    /// Performance profile (eco pauses looping video on a static ASCII frame)
    #[arg(long, default_value_t = PerformanceMode::Balanced)]
    performance_mode: PerformanceMode,

    /// Disable automatic Eco video freeze when running on battery or OS power saver
    #[arg(long)]
    no_auto_eco: bool,

    /// Optional path to a monospace TTF/OTF font file
    #[arg(long)]
    font: Option<PathBuf>,
}

fn apply_gpu_icd_filter(gpu: CliGpu) {
    let Some(glob) = gpu.loader_driver_glob() else {
        return;
    };
    let already_filtered = std::env::var_os("VK_LOADER_DRIVERS_SELECT").is_some()
        || std::env::var_os("VK_DRIVER_FILES").is_some()
        || std::env::var_os("VK_ICD_FILENAMES").is_some();
    if !already_filtered {
        // Called on the main thread before initializing wgpu::Instance / Vulkan loader.
        std::env::set_var("VK_LOADER_DRIVERS_SELECT", glob);
    }
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let cli = Cli::parse();
    if cli.fps == 0 {
        bail!("--fps must be at least 1");
    }
    if cli.charset.is_empty() {
        bail!("--charset must contain at least one character");
    }
    if !(0.0..=1.0).contains(&cli.dark_floor) {
        bail!("--dark-floor must be between 0.0 and 1.0");
    }
    if !(0.0..=1.0).contains(&cli.edge_threshold) {
        bail!("--edge-threshold must be between 0.0 and 1.0");
    }
    if let Some(bg_blend) = cli.bg_blend {
        if !(0.0..=1.0).contains(&bg_blend) {
            bail!("--bg-blend must be between 0.0 and 1.0");
        }
    }

    apply_gpu_icd_filter(cli.gpu);

    let (tint_color, bg_color) = if matches!(cli.mode, CliColorMode::Mono) {
        (
            Some([0.92, 0.94, 0.97, 1.0]),
            Some(ColorMode::Truecolor.default_bg()),
        )
    } else {
        (None, None)
    };

    let auto_eco_on_battery = !cli.no_auto_eco;
    let eco_at_start = cli.performance_mode.freezes_video()
        || (auto_eco_on_battery && detect_power_state().is_eco_trigger());
    let edge_threshold = if cli.no_edges || cli.performance_mode == PerformanceMode::Eco {
        1.0
    } else {
        cli.edge_threshold
    };

    let render_config = RenderConfig {
        cell_size: cli.cell_size,
        color_mode: cli.mode.into(),
        contrast: cli.contrast,
        scanline_strength: cli.scanlines,
        dark_floor: cli.dark_floor,
        edge_threshold,
        bg_blend: cli.bg_blend,
        charset: cli.charset,
        tint_color,
        bg_color,
        shader_path: cli.shader,
        font_path: cli.font,
    };

    let start_paused = (cli.transition != TransitionType::None && cli.transition_ms > 0) || eco_at_start;
    log::info!("opening media '{}'", cli.input.display());
    let media = media_decode::open_media_with_pause(&cli.input, cli.fps, start_paused)
        .with_context(|| format!("failed to open media '{}'", cli.input.display()))?;

    desktop_surface::run_wallpaper(
        media,
        render_config,
        cli.fps,
        cli.windowed,
        cli.layer.into(),
        cli.transition,
        cli.transition_ms,
        cli.pause_when_covered,
        cli.performance_mode,
        auto_eco_on_battery,
    )
    .context("failed to run ASCII wallpaper surface")?;

    Ok(())
}
