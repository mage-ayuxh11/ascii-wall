use std::ptr::NonNull;
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_render::{detect_power_state, AsciiRenderer, PerformanceMode, RenderConfig, TransitionType};
use media_decode::MediaSource;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            EventLoop,
        },
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_surface},
    Connection, Proxy, QueueHandle,
};

use crate::error::SurfaceError;
use crate::gpu::{
    create_renderer_for_surface, create_wgpu_instance, init_gpu_for_surface, render_surface_frame,
    trim_process_heap, ActiveRuntimeSync, StartupTransition,
};

struct WaylandApp {
    registry_state: RegistryState,
    output_state: OutputState,
    exit: bool,
    configured: bool,
    trimmed_after_first_draw: bool,
    is_video: bool,
    runtime_sync: ActiveRuntimeSync,
    power_eco_active: bool,
    eco_frozen: bool,
    last_power_check: Instant,
    layer: LayerSurface,
    surface: wgpu::Surface<'static>,
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    surface_config: wgpu::SurfaceConfiguration,
    renderer: AsciiRenderer,
    media: MediaSource,
    transition: StartupTransition,
}

impl WaylandApp {
    fn sync_eco_state(&mut self) -> bool {
        if !self.is_video {
            return false;
        }
        if self.transition.is_active() || !self.transition.has_media_ready() {
            return false;
        }

        let now = Instant::now();
        if now.duration_since(self.last_power_check) >= Duration::from_secs(2) {
            self.last_power_check = now;
            self.runtime_sync.poll();
            if self.runtime_sync.auto_eco_on_battery {
                self.power_eco_active = detect_power_state().is_eco_trigger();
            } else {
                self.power_eco_active = false;
            }
        }

        let should_freeze = self.runtime_sync.manual_paused
            || self.runtime_sync.performance_mode.freezes_video()
            || (self.runtime_sync.auto_eco_on_battery && self.power_eco_active);
        self.media.set_video_paused(should_freeze);
        let woke_up = self.eco_frozen && !should_freeze;
        self.eco_frozen = should_freeze;
        woke_up
    }

    fn redraw(&mut self, force_redraw: bool) {
        if !self.configured {
            return;
        }
        let woke_up = self.sync_eco_state();
        if let Err(err) = render_surface_frame(
            &self.surface,
            &self.device,
            &self.queue,
            &self.surface_config,
            &mut self.renderer,
            &mut self.media,
            &mut self.transition,
            force_redraw || woke_up,
        ) {
            log::warn!("Wayland frame render failed: {err}");
        } else if !self.trimmed_after_first_draw {
            self.trimmed_after_first_draw = true;
            trim_process_heap();
        }
        self.sync_eco_state();
    }
}

impl CompositorHandler for WaylandApp {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for WaylandApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl LayerShellHandler for WaylandApp {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let width = configure.new_size.0.max(1);
        let height = configure.new_size.1.max(1);
        if !self.configured
            || width != self.surface_config.width
            || height != self.surface_config.height
        {
            self.surface_config.width = width;
            self.surface_config.height = height;
            self.surface.configure(&self.device, &self.surface_config);
            self.renderer.resize(width, height);
            self.configured = true;
        }
        self.redraw(true);
    }
}

impl ProvidesRegistryState for WaylandApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState];
}

delegate_registry!(WaylandApp);
smithay_client_toolkit::delegate_dispatch2!(WaylandApp);

/// Runs the live Wayland `zwlr_layer_shell_v1` wallpaper surface.
#[allow(clippy::too_many_arguments)]
pub fn run_wayland_wallpaper(
    media: MediaSource,
    render_config: RenderConfig,
    fps: u32,
    wallpaper_layer: crate::WallpaperLayer,
    transition_type: TransitionType,
    transition_ms: u32,
    performance_mode: PerformanceMode,
    auto_eco_on_battery: bool,
) -> Result<(), SurfaceError> {
    let conn =
        Connection::connect_to_env().map_err(|err| SurfaceError::WaylandConnect(err.to_string()))?;
    let (globals, event_queue) =
        registry_queue_init(&conn).map_err(|err| SurfaceError::WaylandGlobal(err.to_string()))?;
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh)
        .map_err(|err| SurfaceError::WaylandGlobal(err.to_string()))?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .map_err(|err| SurfaceError::MissingLayerShell(err.to_string()))?;

    let wl_surface = compositor.create_surface(&qh);
    // Create an empty wl_region (0 rects) so pointer input passes straight through the wallpaper.
    let empty_input_region =
        Region::new(&compositor).map_err(|err| SurfaceError::WaylandGlobal(err.to_string()))?;

    let sctk_layer = match wallpaper_layer {
        crate::WallpaperLayer::Background => Layer::Background,
        crate::WallpaperLayer::Bottom => Layer::Bottom,
    };
    let layer = layer_shell.create_layer_surface(
        &qh,
        wl_surface,
        sctk_layer,
        Some("ascii-wall"),
        None,
    );
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.set_size(0, 0);
    layer
        .wl_surface()
        .set_input_region(Some(empty_input_region.wl_region()));
    layer.commit();
    // Wayland copies the pending input region on commit; drop/destroy the wl_region handle now.
    drop(empty_input_region);
    let _ = conn.flush();

    let instance = create_wgpu_instance();
    let display_ptr = NonNull::new(conn.backend().display_ptr() as *mut _)
        .ok_or_else(|| SurfaceError::WaylandConnect("null wl_display pointer".to_string()))?;
    let surface_ptr = NonNull::new(layer.wl_surface().id().as_ptr() as *mut _)
        .ok_or_else(|| SurfaceError::WaylandConnect("null wl_surface pointer".to_string()))?;

    let raw_display_handle = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display_ptr));
    let raw_window_handle = RawWindowHandle::Wayland(WaylandWindowHandle::new(surface_ptr));

    // SAFETY: `conn` and `layer` remain alive for the entire lifetime of `surface`,
    // and `surface` is explicitly dropped before `layer` and `conn` below.
    let surface = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(raw_display_handle),
            raw_window_handle,
        })?
    };

    let mut media = media;
    let is_video = matches!(media, MediaSource::Video(_));
    let runtime_sync = ActiveRuntimeSync::new(performance_mode, auto_eco_on_battery);
    let power_eco_active = if is_video && runtime_sync.auto_eco_on_battery {
        detect_power_state().is_eco_trigger()
    } else {
        false
    };
    let initial_eco_freeze = is_video
        && (runtime_sync.manual_paused
            || runtime_sync.performance_mode.freezes_video()
            || (runtime_sync.auto_eco_on_battery && power_eco_active));
    let transition = StartupTransition::new(transition_type, transition_ms, !is_video);
    if !transition.is_active() && !initial_eco_freeze {
        media.set_video_paused(false);
    }
    let (device, queue, surface_config) = init_gpu_for_surface(&instance, &surface, 1920, 1080)?;
    drop(instance);
    let mut renderer = create_renderer_for_surface(
        device.clone(),
        queue.clone(),
        &surface_config,
        render_config,
        &mut media,
    )?;
    if transition.is_active() {
        renderer.set_transition(transition_type.resolve_random(1), 0.0, None);
    }
    trim_process_heap();
    let base_interval = if is_video {
        Duration::from_secs_f64(1.0 / fps.max(1) as f64)
    } else {
        // Static images submit 0 GPU frames when idle; wake at 1 Hz only to check shader hot-reload.
        Duration::from_secs(1)
    };
    let eco_poll_interval = Duration::from_secs(2);
    let transition_interval = Duration::from_millis(16);

    let mut app = WaylandApp {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        exit: false,
        configured: false,
        trimmed_after_first_draw: false,
        is_video,
        runtime_sync,
        power_eco_active,
        eco_frozen: initial_eco_freeze,
        last_power_check: Instant::now(),
        layer,
        surface,
        device,
        queue,
        surface_config,
        renderer,
        media,
        transition,
    };

    let mut event_loop: EventLoop<WaylandApp> =
        EventLoop::try_new().map_err(|err| SurfaceError::WaylandDispatch(err.to_string()))?;
    let loop_handle = event_loop.handle();

    WaylandSource::new(conn, event_queue)
        .insert(loop_handle.clone())
        .map_err(|err| SurfaceError::WaylandDispatch(err.to_string()))?;

    loop_handle
        .insert_source(Timer::from_duration(transition_interval), move |_, _, state| {
            if state.configured {
                state.redraw(false);
            }
            let next = if state.transition.is_active() || (state.is_video && !state.transition.has_media_ready()) {
                transition_interval
            } else if state.eco_frozen {
                eco_poll_interval
            } else {
                base_interval
            };
            TimeoutAction::ToDuration(next)
        })
        .map_err(|err| SurfaceError::WaylandDispatch(err.to_string()))?;

    while !app.exit {
        event_loop
            .dispatch(None, &mut app)
            .map_err(|err| SurfaceError::WaylandDispatch(err.to_string()))?;
    }

    // Ensure wgpu surface is torn down before the underlying wl_surface / wl_display.
    drop(app.surface);
    drop(app.layer);
    Ok(())
}
