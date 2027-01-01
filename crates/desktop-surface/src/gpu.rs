use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use core_render::{AsciiRenderer, PerformanceMode, RenderConfig, TransitionType};
use media_decode::MediaSource;

use crate::error::SurfaceError;

/// Creates the `wgpu::Instance` preferring Vulkan on Linux and DX12/Vulkan on Windows.
pub(crate) fn create_wgpu_instance() -> wgpu::Instance {
    #[cfg(target_os = "linux")]
    let backends = wgpu::Backends::VULKAN;
    #[cfg(target_os = "windows")]
    let backends = wgpu::Backends::DX12 | wgpu::Backends::VULKAN;
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let backends = wgpu::Backends::PRIMARY;

    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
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

/// Drives an intro GPU transition from blank/black to the initial static image or held video frame 0.
pub(crate) struct StartupTransition {
    transition: TransitionType,
    duration: Duration,
    started_at: Option<Instant>,
    has_media_frame: bool,
    completed: bool,
}

impl StartupTransition {
    pub(crate) fn new(transition: TransitionType, duration_ms: u32, is_static: bool) -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        let resolved = transition.resolve_random(seed);
        let completed = resolved == TransitionType::None || duration_ms == 0;
        Self {
            transition: resolved,
            duration: Duration::from_millis(duration_ms.max(1) as u64),
            started_at: None,
            has_media_frame: is_static,
            completed,
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        !self.completed
    }

    pub(crate) fn has_media_ready(&self) -> bool {
        self.has_media_frame
    }

    pub(crate) fn mark_media_ready(&mut self) {
        self.has_media_frame = true;
    }

    fn advance(&mut self, renderer: &mut AsciiRenderer, _media: &mut MediaSource) -> bool {
        if self.completed {
            return false;
        }
        if !self.has_media_frame {
            renderer.set_transition(self.transition, 0.0, None);
            return false;
        }
        let start = *self.started_at.get_or_insert_with(Instant::now);
        let raw = (start.elapsed().as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0);
        if raw >= 1.0 {
            self.completed = true;
            renderer.clear_prev_media();
        } else {
            renderer.set_transition(self.transition, raw, None);
        }
        true
    }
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
    transition: &mut StartupTransition,
    force_redraw: bool,
) -> Result<(), SurfaceError> {
    let mut dirty = force_redraw;
    if let MediaSource::Video(stream) = media {
        if let Some(latest) = stream.receiver.try_iter().last() {
            renderer.update_media(&latest)?;
            transition.mark_media_ready();
            dirty = true;
        }
    }
    if transition.advance(renderer, media) {
        dirty = true;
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

/// Polls `~/.local/state/ascii-wall/active.json` mtime so tray Pause/Resume and Power Mode
/// updates sync cleanly across Linux Wayland and Windows without sockets or signals.
pub(crate) struct ActiveRuntimeSync {
    path: Option<PathBuf>,
    last_modified: Option<SystemTime>,
    pub(crate) manual_paused: bool,
    pub(crate) performance_mode: PerformanceMode,
    pub(crate) auto_eco_on_battery: bool,
}

impl ActiveRuntimeSync {
    pub(crate) fn new(performance_mode: PerformanceMode, auto_eco_on_battery: bool) -> Self {
        let path = dirs::state_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join(".local/state")))
            .map(|p| p.join("ascii-wall").join("active.json"));
        let mut sync = Self {
            path,
            last_modified: None,
            manual_paused: false,
            performance_mode,
            auto_eco_on_battery,
        };
        sync.poll();
        // Preserve explicit CLI flags on initial launch before any live tray edits occur.
        sync.performance_mode = performance_mode;
        sync.auto_eco_on_battery = auto_eco_on_battery;
        sync
    }

    pub(crate) fn poll(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        let Ok(modified) = meta.modified() else {
            return;
        };
        if self.last_modified == Some(modified) {
            return;
        }
        self.last_modified = Some(modified);

        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return;
        };
        if let Some(paused) = val.get("manual_paused").and_then(|v| v.as_bool()) {
            self.manual_paused = paused;
        }
        if let Some(mode_str) = val.get("performance_mode").and_then(|v| v.as_str()) {
            if let Ok(mode) = PerformanceMode::from_str(mode_str) {
                self.performance_mode = mode;
            }
        }
        if let Some(auto_eco) = val.get("auto_eco_on_battery").and_then(|v| v.as_bool()) {
            self.auto_eco_on_battery = auto_eco;
        }
    }
}
