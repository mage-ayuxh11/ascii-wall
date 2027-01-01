pub mod error;
mod gpu;
#[cfg(target_os = "linux")]
pub mod wayland;
#[cfg(target_os = "windows")]
pub mod windows;
#[cfg(feature = "windowed")]
pub mod windowed;

use core_render::{PerformanceMode, RenderConfig, TransitionType};
use media_decode::MediaSource;

pub use error::SurfaceError;

/// Desktop layer target for wallpaper stacking.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum WallpaperLayer {
    #[default]
    Background,
    Bottom,
}

/// Runs the ASCII wallpaper in a local `--windowed` preview or native desktop wallpaper backend
/// (`zwlr_layer_shell_v1` on Linux Wayland, `Progman`/`WorkerW` on Windows 10/11).
#[allow(clippy::too_many_arguments)]
pub fn run_wallpaper(
    media: MediaSource,
    render_config: RenderConfig,
    fps: u32,
    windowed: bool,
    layer: WallpaperLayer,
    transition: TransitionType,
    transition_ms: u32,
    pause_when_covered: bool,
    performance_mode: PerformanceMode,
    auto_eco_on_battery: bool,
) -> Result<(), SurfaceError> {
    if windowed {
        #[cfg(feature = "windowed")]
        {
            let _ = (layer, pause_when_covered, performance_mode, auto_eco_on_battery);
            windowed::run_windowed_preview(media, render_config, fps, transition, transition_ms)
        }
        #[cfg(not(feature = "windowed"))]
        {
            let _ = (
                media,
                render_config,
                fps,
                layer,
                transition,
                transition_ms,
                pause_when_covered,
                performance_mode,
                auto_eco_on_battery,
            );
            Err(SurfaceError::EventLoop(
                "windowed mode disabled; rebuild with `--features windowed`".to_string(),
            ))
        }
    } else {
        #[cfg(target_os = "linux")]
        {
            let _ = pause_when_covered;
            wayland::run_wayland_wallpaper(
                media,
                render_config,
                fps,
                layer,
                transition,
                transition_ms,
                performance_mode,
                auto_eco_on_battery,
            )
        }
        #[cfg(target_os = "windows")]
        {
            let _ = layer;
            windows::run_windows_wallpaper(
                media,
                render_config,
                fps,
                transition,
                transition_ms,
                pause_when_covered,
                performance_mode,
                auto_eco_on_battery,
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (
                media,
                render_config,
                fps,
                layer,
                transition,
                transition_ms,
                pause_when_covered,
                performance_mode,
                auto_eco_on_battery,
            );
            Err(SurfaceError::EventLoop(
                "native wallpaper mode is only supported on Linux Wayland and Windows".to_string(),
            ))
        }
    }
}
