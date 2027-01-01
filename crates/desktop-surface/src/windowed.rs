use std::sync::Arc;
use std::time::{Duration, Instant};

use core_render::{AsciiRenderer, RenderConfig, TransitionType};
use media_decode::MediaSource;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::error::SurfaceError;
use crate::gpu::{
    create_renderer_for_surface, create_wgpu_instance, init_gpu_for_surface, render_surface_frame,
    trim_process_heap, StartupTransition,
};

fn compute_initial_window_size(media: &MediaSource) -> LogicalSize<f64> {
    const MAX_W: f64 = 1280.0;
    const MAX_H: f64 = 900.0;
    const MIN_DIM: f64 = 240.0;

    match media {
        MediaSource::Static(frame) => {
            let w = frame.width.max(1) as f64;
            let h = frame.height.max(1) as f64;
            let scale = (MAX_W / w).min(MAX_H / h).min(1.0);
            LogicalSize::new((w * scale).max(MIN_DIM), (h * scale).max(MIN_DIM))
        }
        MediaSource::Uploaded | MediaSource::Video(_) => LogicalSize::new(1280.0, 720.0),
    }
}

struct WindowedState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    surface_config: wgpu::SurfaceConfiguration,
    renderer: AsciiRenderer,
}

struct WindowedApp {
    render_config: Option<RenderConfig>,
    media: MediaSource,
    transition: StartupTransition,
    frame_interval: Duration,
    next_tick: Instant,
    state: Option<WindowedState>,
    init_error: Option<SurfaceError>,
}

impl WindowedApp {
    fn is_video(&self) -> bool {
        matches!(self.media, MediaSource::Video(_))
    }
}

impl ApplicationHandler for WindowedApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() || self.init_error.is_some() {
            return;
        }

        let attrs = Window::default_attributes()
            .with_title("ascii-wall preview")
            .with_inner_size(compute_initial_window_size(&self.media));

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                self.init_error = Some(SurfaceError::EventLoop(err.to_string()));
                event_loop.exit();
                return;
            }
        };

        let size = window.inner_size();
        let instance = create_wgpu_instance();
        let surface = match instance.create_surface(window.clone()) {
            Ok(s) => s,
            Err(err) => {
                self.init_error = Some(SurfaceError::CreateSurface(err));
                event_loop.exit();
                return;
            }
        };

        let (device, queue, surface_config) =
            match init_gpu_for_surface(&instance, &surface, size.width, size.height) {
                Ok(ok) => ok,
                Err(err) => {
                    self.init_error = Some(err);
                    event_loop.exit();
                    return;
                }
            };
        drop(instance);

        let config = self
            .render_config
            .take()
            .expect("render_config only consumed once");
        let renderer = match create_renderer_for_surface(
            device.clone(),
            queue.clone(),
            &surface_config,
            config,
            &mut self.media,
        ) {
            Ok(r) => r,
            Err(err) => {
                self.init_error = Some(err);
                event_loop.exit();
                return;
            }
        };
        trim_process_heap();

        window.request_redraw();
        self.state = Some(WindowedState {
            window,
            surface,
            device,
            queue,
            surface_config,
            renderer,
        });
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(new_size) => {
                if new_size.width > 0 && new_size.height > 0 {
                    state.surface_config.width = new_size.width;
                    state.surface_config.height = new_size.height;
                    state
                        .surface
                        .configure(&state.device, &state.surface_config);
                    state.renderer.resize(new_size.width, new_size.height);
                    state.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(err) = render_surface_frame(
                    &state.surface,
                    &state.device,
                    &state.queue,
                    &state.surface_config,
                    &mut state.renderer,
                    &mut self.media,
                    &mut self.transition,
                    true,
                ) {
                    log::warn!("Windowed frame render failed: {err}");
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let is_video = self.is_video();
        let Some(state) = self.state.as_mut() else {
            return;
        };

        let now = Instant::now();
        if self.transition.is_active() {
            let step = Duration::from_millis(16);
            if now >= self.next_tick {
                self.next_tick = now + step;
                state.window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_tick));
        } else if is_video {
            self.media.set_video_paused(false);
            if now >= self.next_tick {
                self.next_tick = now + self.frame_interval;
                state.window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_tick));
        } else {
            if state.renderer.poll_shader_reload() {
                state.window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_secs(1)));
        }
    }
}

/// Runs a local `winit` preview window (`--windowed`) for fast testing.
pub fn run_windowed_preview(
    media: MediaSource,
    render_config: RenderConfig,
    fps: u32,
    transition_type: TransitionType,
    transition_ms: u32,
) -> Result<(), SurfaceError> {
    let event_loop = EventLoop::new().map_err(|err| SurfaceError::EventLoop(err.to_string()))?;
    let frame_interval = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
    let is_static = !matches!(media, MediaSource::Video(_));
    let transition = StartupTransition::new(transition_type, transition_ms, is_static);
    if !transition.is_active() {
        media.set_video_paused(false);
    }

    let mut app = WindowedApp {
        render_config: Some(render_config),
        media,
        transition,
        frame_interval,
        next_tick: Instant::now() + frame_interval,
        state: None,
        init_error: None,
    };

    event_loop
        .run_app(&mut app)
        .map_err(|err| SurfaceError::EventLoop(err.to_string()))?;

    if let Some(err) = app.init_error {
        return Err(err);
    }
    Ok(())
}
