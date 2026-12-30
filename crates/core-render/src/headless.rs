use std::sync::{mpsc, Arc};

use crate::error::RenderError;
use crate::renderer::AsciiRenderer;
use crate::types::{RenderConfig, RgbaFrame};

/// Renders an input `RgbaFrame` to an offscreen `Rgba8UnormSrgb` texture via Vulkan
/// (falling back to `Backends::PRIMARY` if needed) and reads back the RGBA pixels.
pub fn render_headless_rgba(
    frame: &RgbaFrame,
    output_width: u32,
    output_height: u32,
    config: &RenderConfig,
) -> Result<RgbaFrame, RenderError> {
    if output_width == 0 || output_height == 0 {
        return Err(RenderError::InvalidFrame(
            "output dimensions must be non-zero".to_string(),
        ));
    }

    let adapter = request_headless_adapter()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("core-render-headless-device"),
        ..Default::default()
    }))?;
    let device = Arc::new(device);
    let queue = Arc::new(queue);

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = AsciiRenderer::new(
        Arc::clone(&device),
        Arc::clone(&queue),
        format,
        output_width,
        output_height,
        config.clone(),
    )?;
    renderer.update_media(frame)?;

    let target_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("headless-ascii-target"),
        size: wgpu::Extent3d {
            width: output_width,
            height: output_height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let target_view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());

    renderer.render(&target_view)?;

    let unpadded_bytes_per_row = output_width
        .checked_mul(4)
        .ok_or_else(|| RenderError::InvalidFrame("output row stride overflow".to_string()))?;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
    let buffer_size = (padded_bytes_per_row as u64) * (output_height as u64);

    let staging_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("headless-ascii-staging"),
        size: buffer_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("headless-copy-encoder"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target_texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging_buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
                rows_per_image: Some(output_height),
            },
        },
        wgpu::Extent3d {
            width: output_width,
            height: output_height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));

    let slice = staging_buffer.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device.poll(wgpu::PollType::wait_indefinitely())?;
    rx.recv()
        .map_err(|e| RenderError::Surface(format!("staging buffer map channel failed: {e}")))??;

    let mapped = slice
        .get_mapped_range()
        .map_err(|e| RenderError::Surface(format!("failed to read mapped staging buffer: {e}")))?;
    let mut pixels = Vec::with_capacity((unpadded_bytes_per_row as usize) * (output_height as usize));
    for row in 0..output_height as usize {
        let start = row * (padded_bytes_per_row as usize);
        let end = start + (unpadded_bytes_per_row as usize);
        pixels.extend_from_slice(&mapped[start..end]);
    }
    drop(mapped);
    staging_buffer.unmap();

    RgbaFrame::new(output_width, output_height, pixels)
        .map_err(|e| RenderError::InvalidFrame(e.to_string()))
}

pub(crate) fn request_headless_adapter() -> Result<wgpu::Adapter, RenderError> {
    #[cfg(target_os = "windows")]
    let attempts = [
        (wgpu::Backends::PRIMARY, false),
        (wgpu::Backends::VULKAN, false),
        (wgpu::Backends::PRIMARY, true),
        (wgpu::Backends::VULKAN, true),
    ];
    #[cfg(not(target_os = "windows"))]
    let attempts = [
        (wgpu::Backends::VULKAN, false),
        (wgpu::Backends::VULKAN, true),
        (wgpu::Backends::PRIMARY, false),
        (wgpu::Backends::PRIMARY, true),
    ];

    let mut last_err = None;
    for (backends, force_fallback_adapter) in attempts {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let res = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter,
            compatible_surface: None,
            apply_limit_buckets: false,
        }));
        match res {
            Ok(adapter) => return Ok(adapter),
            Err(err) => last_err = Some(err),
        }
    }

    Err(RenderError::AdapterRequest(
        last_err.expect("at least one adapter attempt is executed"),
    ))
}
