use std::path::PathBuf;

use thiserror::Error;

/// Errors returned by `core-render` initialization, asset loading, and GPU rendering.
#[derive(Debug, Error)]
pub enum RenderError {
    #[error("failed to acquire a suitable GPU adapter: {0}")]
    AdapterRequest(#[from] wgpu::RequestAdapterError),

    #[error("failed to create GPU device: {0}")]
    DeviceRequest(#[from] wgpu::RequestDeviceError),

    #[error("failed to read WGSL shader at '{path}': {source}")]
    ShaderIo {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("WGSL shader compilation/validation failed for '{path}': {message}")]
    ShaderValidation { path: PathBuf, message: String },

    #[error("failed to initialize shader file watcher for '{path}': {source}")]
    ShaderWatch {
        path: PathBuf,
        #[source]
        source: notify::Error,
    },

    #[error("failed to read font file at '{path}': {source}")]
    FontIo {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse font '{source_name}': {message}")]
    FontParse {
        source_name: String,
        message: String,
    },

    #[error("invalid glyph atlas configuration: {0}")]
    InvalidAtlas(String),

    #[error("invalid frame dimensions or pixel buffer: {0}")]
    InvalidFrame(String),

    #[error("GPU device poll failed: {0}")]
    GpuPoll(#[from] wgpu::PollError),

    #[error("failed to map GPU staging buffer: {0}")]
    BufferMap(#[from] wgpu::BufferAsyncError),

    #[error("surface or headless rendering error: {0}")]
    Surface(String),
}
