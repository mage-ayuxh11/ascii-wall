pub mod error;
mod gpu;
pub mod wayland;
#[cfg(feature = "windowed")]
pub mod windowed;

use core_render::{RenderConfig, TransitionType};
use media_decode::MediaSource;

pub use error::SurfaceError;

/// Wayland `zwlr_layer_shell_v1` layer for the wallpaper surface.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum WallpaperLayer {
    #[default]
    Background,
    Bottom,
}

/// Runs the ASCII wallpaper either in a local `--windowed` preview or on Wayland `zwlr_layer_shell_v1`.
pub fn run_wallpaper(
    media: MediaSource,
    render_config: RenderConfig,
    fps: u32,
    windowed: bool,
    layer: WallpaperLayer,
    transition: TransitionType,
    transition_ms: u32,
) -> Result<(), SurfaceError> {
    if windowed {
        #[cfg(feature = "windowed")]
        {
            let _ = layer;
            windowed::run_windowed_preview(media, render_config, fps, transition, transition_ms)
        }
        #[cfg(not(feature = "windowed"))]
        {
            let _ = (media, render_config, fps, layer, transition, transition_ms);
            Err(SurfaceError::EventLoop(
                "windowed mode disabled; rebuild with `--features windowed`".to_string(),
            ))
        }
    } else {
        wayland::run_wayland_wallpaper(media, render_config, fps, layer, transition, transition_ms)
    }
}
