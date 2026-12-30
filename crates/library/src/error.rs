use std::path::PathBuf;
use thiserror::Error;

/// Errors produced by library storage, thumbnailing, and export operations.
#[derive(Debug, Error)]
pub enum LibraryError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("media decode error: {0}")]
    Decode(#[from] media_decode::MediaError),

    #[error("renderer error: {0}")]
    Render(#[from] core_render::RenderError),

    #[error("image error: {0}")]
    Image(#[from] image::ImageError),

    #[error("video sampling via ffmpeg failed for '{path}': {message}")]
    VideoCli { path: PathBuf, message: String },

    #[error("unsupported media extension for '{0}'")]
    UnsupportedMedia(PathBuf),

    #[error("unable to locate user data/state directory")]
    MissingUserDir,

    #[error("library item '{0}' not found")]
    ItemNotFound(String),
}
