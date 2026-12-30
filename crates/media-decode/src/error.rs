use std::path::PathBuf;
use thiserror::Error;

/// Errors produced while opening or decoding image and video media.
#[derive(Debug, Error)]
pub enum MediaError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("unsupported media format for '{path}' (extension: '{extension}')")]
    UnsupportedFormat { path: PathBuf, extension: String },

    #[error("failed to decode image: {0}")]
    Image(#[from] image::ImageError),

    #[error("invalid decoded frame: {0}")]
    InvalidFrame(&'static str),

    #[cfg(feature = "ffmpeg")]
    #[error("FFmpeg error: {0}")]
    Ffmpeg(#[from] ffmpeg_next::Error),

    #[cfg(feature = "ffmpeg")]
    #[error("no video stream found in '{0}'")]
    NoVideoStream(PathBuf),

    #[error("video decoding error: {0}")]
    VideoDecode(String),

    #[error(
        "video playback is disabled because `media-decode` was built without the `ffmpeg` feature; rebuild with `--features ffmpeg`"
    )]
    VideoSupportDisabled,
}
