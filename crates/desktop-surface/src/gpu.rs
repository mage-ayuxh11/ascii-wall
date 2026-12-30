use std::sync::Arc;

use core_render::{AsciiRenderer, RenderConfig};
use media_decode::MediaSource;

use crate::error::SurfaceError;

/// Creates the `wgpu::Instance` preferring the Vulkan backend as required by AGENTS.md.
pub(crate) fn create_wgpu_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

/// Selects an adapter, device, queue, and initial swapchain configuration for `surface`.
pub(crate) fn init_gpu_for_surface(
    instance: &wgpu::Instance,
    surface: &wgpu::Surface<'_>,
    width: u32,
    height: u32,
) -> Result<(Arc<wgpu::Device>, Arc<wgpu::Queue>, wgpu::SurfaceConfiguration), SurfaceError> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: Some(surface),
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .map_err(|_| SurfaceError::NoAdapter)?;

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ascii-wall-device"),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))?;

    let caps = surface.get_capabilities(&adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| {
            matches!(
                f,
                wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
            )
        })
        .or_else(|| caps.formats.first().copied())
        .ok_or(SurfaceError::UnsupportedSurface)?;

    let alpha_mode = caps
        .alpha_modes
        .iter()
        .copied()
        .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
        .or_else(|| caps.alpha_modes.first().copied())
        .ok_or(SurfaceError::UnsupportedSurface)?;

    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        color_space: wgpu::SurfaceColorSpace::Auto,
        width: width.max(1),
        height: height.max(1),
        present_mode: wgpu::PresentMode::Fifo,
        alpha_mode,
        view_formats: vec![],
        desired_maximum_frame_latency: 1,
    };
    surface.configure(&device, &config);

    Ok((Arc::new(device), Arc::new(queue), config))
}

/// Constructs an `AsciiRenderer` and uploads the initial static frame if applicable.
pub(crate) fn create_renderer_for_surface(
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    surface_config: &wgpu::SurfaceConfiguration,
    render_config: RenderConfig,
    media: &mut MediaSource,
) -> Result<AsciiRenderer, SurfaceError> {
    let mut renderer = AsciiRenderer::new(
        device,
        queue,
        surface_config.format,
        surface_config.width,
        surface_config.height,
        render_config,
    )?;

    if let Some(frame) = media.take_static() {
        renderer.update_media(&frame)?;
    }
    Ok(renderer)
}

/// Returns unused glibc heap arenas (e.g. naga WGSL compiler and image decoder buffers)
/// back to the OS to keep daemon RSS low.
pub(crate) fn trim_process_heap() {
    #[cfg(target_env = "gnu")]
    // SAFETY: `malloc_trim(0)` is thread-safe in glibc and releases free top/heap pages.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Polls for any latest decoded video frame and hot-reloaded shader, then renders and presents.
///
/// When `force_redraw` is `false`, redundant presents are skipped unless a new video frame
/// arrived or the shader was hot-reloaded.
pub(crate) fn render_surface_frame(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    surface_config: &wgpu::SurfaceConfiguration,
    renderer: &mut AsciiRenderer,
    media: &mut MediaSource,
    force_redraw: bool,
) -> Result<(), SurfaceError> {
    let mut dirty = force_redraw;
    if let MediaSource::Video(stream) = media {
        if let Some(latest) = stream.receiver.try_iter().last() {
            renderer.update_media(&latest)?;
            dirty = true;
        }
    }
    if renderer.poll_shader_reload() {
        dirty = true;
    }
    if !dirty {
        return Ok(());
    }

    let output = match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(frame)
        | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
        wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
            surface.configure(device, surface_config);
            match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame)
                | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    return Ok(())
                }
                other => {
                    return Err(SurfaceError::SurfaceAcquire(format!("{other:?}")));
                }
            }
        }
        wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
            return Ok(())
        }
        wgpu::CurrentSurfaceTexture::Validation => {
            return Err(SurfaceError::SurfaceAcquire(
                "wgpu surface validation error".to_string(),
            ))
        }
    };

    let view = output
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    renderer.render(&view)?;
    queue.present(output);
    Ok(())
}
