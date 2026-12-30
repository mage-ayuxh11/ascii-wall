use std::path::Path;
use std::process::Command;

use core_render::RgbaFrame;
use media_decode::{hide_console_window, resolve_media_tool};

use crate::error::LibraryError;

/// Samples up to 3 frames (~10%, ~50%, ~90% of video duration) using the `ffmpeg` / `ffprobe`
/// CLI tools so video library import works even when `--features ffmpeg` is not enabled.
pub fn sample_video_frames_cli(path: &Path) -> Result<Vec<RgbaFrame>, LibraryError> {
    let duration_secs = probe_duration_secs(path).unwrap_or(10.0).max(0.5);
    let fractions = [0.10_f64, 0.50_f64, 0.90_f64];
    let mut frames = Vec::with_capacity(fractions.len());

    for frac in fractions {
        let ts = (duration_secs * frac).max(0.0);
        if let Ok(frame) = extract_frame_at(path, ts) {
            frames.push(frame);
        }
    }

    if frames.is_empty() {
        // Retry once at timestamp 0.0 in case seeking past a short clip failed.
        frames.push(extract_frame_at(path, 0.0)?);
    }
    Ok(frames)
}

fn probe_duration_secs(path: &Path) -> Option<f64> {
    let mut cmd = Command::new(resolve_media_tool("ffprobe"));
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
    ])
    .arg(path);
    hide_console_window(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim().parse::<f64>().ok().filter(|d| d.is_finite() && *d > 0.0)
}

pub fn extract_frame_at(path: &Path, timestamp_secs: f64) -> Result<RgbaFrame, LibraryError> {
    let ts_str = format!("{timestamp_secs:.3}");
    let mut cmd = Command::new(resolve_media_tool("ffmpeg"));
    cmd.args(["-hide_banner", "-loglevel", "error", "-ss", &ts_str, "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-"]);
    hide_console_window(&mut cmd);
    let out = cmd.output().map_err(|err| LibraryError::VideoCli {
            path: path.to_path_buf(),
            message: format!("failed to spawn ffmpeg CLI: {err}"),
        })?;

    if !out.status.success() || out.stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(LibraryError::VideoCli {
            path: path.to_path_buf(),
            message: if stderr.is_empty() {
                format!("ffmpeg exited with status {}", out.status)
            } else {
                stderr
            },
        });
    }

    let decoded = image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Png)?
        .to_rgba8();
    RgbaFrame::new(decoded.width(), decoded.height(), decoded.into_raw())
        .map_err(|msg| LibraryError::VideoCli {
            path: path.to_path_buf(),
            message: msg.to_string(),
        })
}
