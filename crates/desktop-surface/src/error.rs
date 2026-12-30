use thiserror::Error;

/// Errors produced by Wayland layer-shell or windowed preview surfaces.
#[derive(Debug, Error)]
pub enum SurfaceError {
    #[error("renderer error: {0}")]
    Render(#[from] core_render::RenderError),

    #[error("failed to connect to Wayland display: {0}")]
    WaylandConnect(String),

    #[error("Wayland global error: {0}")]
    WaylandGlobal(String),

    #[error("Wayland dispatch error: {0}")]
    WaylandDispatch(String),

    #[error("compositor does not support zwlr_layer_shell_v1: {0}")]
    MissingLayerShell(String),

    #[error("failed to create wgpu surface: {0}")]
    CreateSurface(#[from] wgpu::CreateSurfaceError),

    #[error("no compatible Vulkan/GPU adapter found for surface")]
    NoAdapter,

    #[error("failed to request GPU device: {0}")]
    RequestDevice(#[from] wgpu::RequestDeviceError),

    #[error("wgpu surface configuration unsupported (zero formats/present modes)")]
    UnsupportedSurface,

    #[error("surface acquire failed: {0}")]
    SurfaceAcquire(String),

    #[error("windowed event loop error: {0}")]
    EventLoop(String),
}
