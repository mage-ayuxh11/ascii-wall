pub mod error;
pub mod image_decode;
pub mod video;

use std::path::{Path, PathBuf};
use std::process::Command;

pub use core_render::RgbaFrame;
pub use error::MediaError;
pub use video::VideoStream;

/// Resolves an external media CLI helper (`ffmpeg` / `ffprobe`) by checking the executable's
/// own directory first (bundled portable / installer layout), then falling back to `PATH`.
pub fn resolve_media_tool(tool_name: &str) -> PathBuf {
    let exe_name = if cfg!(target_os = "windows") {
        format!("{tool_name}.exe")
    } else {
        tool_name.to_string()
    };

    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(dir) = current_exe.parent() {
            let direct = dir.join(&exe_name);
            if direct.is_file() {
                return direct;
            }
            let nested = dir.join("bin").join(&exe_name);
            if nested.is_file() {
                return nested;
            }
        }
    }

    PathBuf::from(exe_name)
}

/// Applies `CREATE_NO_WINDOW` on Windows when spawning helper CLI tools (`ffmpeg.exe`/`ffprobe.exe`).
#[cfg(target_os = "windows")]
pub fn hide_console_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

/// No-op on non-Windows platforms.
#[cfg(not(target_os = "windows"))]
pub fn hide_console_window(_cmd: &mut Command) {}

/// Decoded media input ready for upload or streaming to the GPU renderer.
pub enum MediaSource {
    Static(RgbaFrame),
    /// Static frame already uploaded to the GPU texture; CPU pixel buffer freed.
    Uploaded,
    Video(VideoStream),
}

impl MediaSource {
    /// Takes ownership of a static frame so its CPU buffer can be dropped right after GPU upload.
    pub fn take_static(&mut self) -> Option<RgbaFrame> {
        if matches!(self, Self::Static(_)) {
            match std::mem::replace(self, Self::Uploaded) {
                Self::Static(frame) => Some(frame),
                _ => None,
            }
        } else {
            None
        }
    }

    /// Pauses or resumes video playback after frame 0 (no-op for static images).
    pub fn set_video_paused(&self, paused: bool) {
        if let Self::Video(stream) = self {
            stream.set_paused(paused);
        }
    }
}

/// Opens an image or looping video from `path`, pacing video playback to `target_fps`.
pub fn open_media(path: &Path, target_fps: u32) -> Result<MediaSource, MediaError> {
    open_media_with_pause(path, target_fps, false)
}

/// Opens an image or looping video from `path`, optionally holding videos paused on frame 0.
pub fn open_media_with_pause(
    path: &Path,
    target_fps: u32,
    start_paused: bool,
) -> Result<MediaSource, MediaError> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" => {
            image_decode::decode_image(path).map(MediaSource::Static)
        }
        "mp4" | "mkv" | "webm" | "mov" | "avi" => {
            if cfg!(all(not(feature = "ffmpeg"), not(target_os = "windows"))) {
                return Err(MediaError::VideoSupportDisabled);
            }
            VideoStream::open_with_pause(path, target_fps, start_paused).map(MediaSource::Video)
        }
        _ => Err(MediaError::UnsupportedFormat {
            path: path.to_path_buf(),
            extension: ext,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_path(filename: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "ascii_wall_media_decode_{}_{}_{}",
            std::process::id(),
            nanos,
            filename
        ))
    }

    #[test]
    fn decodes_png_to_static_rgba_frame() {
        let path = unique_temp_path("sample.png");
        let img = ImageBuffer::from_fn(2, 2, |x, y| match (x, y) {
            (0, 0) => Rgba([255u8, 0, 0, 255]),
            (1, 0) => Rgba([0u8, 255, 0, 255]),
            (0, 1) => Rgba([0u8, 0, 255, 255]),
            _ => Rgba([255u8, 255, 255, 128]),
        });
        img.save(&path).expect("write temp png");

        let result = open_media(&path, 30);
        let _ = std::fs::remove_file(&path);

        match result.expect("open_media should decode png") {
            MediaSource::Static(frame) => {
                assert_eq!(frame.width, 2);
                assert_eq!(frame.height, 2);
                assert_eq!(
                    frame.data,
                    vec![
                        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128,
                    ]
                );
            }
            MediaSource::Video(_) | MediaSource::Uploaded => panic!("expected static image variant"),
        }
    }

    #[test]
    fn missing_file_returns_io_error() {
        let path = unique_temp_path("does_not_exist.png");
        let err = match open_media(&path, 30) {
            Ok(_) => panic!("missing file should fail"),
            Err(err) => err,
        };
        assert!(
            matches!(err, MediaError::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::NotFound),
            "expected NotFound Io error, got {err:?}"
        );
    }

    #[test]
    fn unsupported_extension_returns_error() {
        let path = unique_temp_path("unsupported.bmp");
        let err = match open_media(&path, 30) {
            Ok(_) => panic!("unsupported extension should fail"),
            Err(err) => err,
        };
        assert!(
            matches!(
                err,
                MediaError::UnsupportedFormat { ref extension, .. } if extension == "bmp"
            ),
            "expected UnsupportedFormat for bmp, got {err:?}"
        );
    }

    #[cfg(all(not(feature = "ffmpeg"), not(target_os = "windows")))]
    #[test]
    fn video_extension_without_ffmpeg_feature_returns_disabled_error() {
        let path = unique_temp_path("clip.mp4");
        let err = match open_media(&path, 30) {
            Ok(_) => panic!("video without ffmpeg feature should fail"),
            Err(err) => err,
        };
        assert!(matches!(err, MediaError::VideoSupportDisabled));
    }

    #[test]
    fn resolve_media_tool_falls_back_to_tool_name() {
        let resolved = resolve_media_tool("definitely_nonexistent_ffmpeg_tool");
        let expected = if cfg!(target_os = "windows") {
            "definitely_nonexistent_ffmpeg_tool.exe"
        } else {
            "definitely_nonexistent_ffmpeg_tool"
        };
        assert_eq!(resolved, PathBuf::from(expected));
    }
}
