use std::ptr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_render::{detect_power_state, AsciiRenderer, PerformanceMode, RenderConfig, TransitionType};
use media_decode::MediaSource;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetClientRect, GetForegroundWindow,
    GetSystemMetrics, GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed,
    SendMessageTimeoutW, SetParent, SetWindowLongW, SetWindowPos, ShowWindow, GWL_EXSTYLE,
    GWL_STYLE, HWND_BOTTOM, SMTO_NORMAL, SM_CXSCREEN, SM_CYSCREEN, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, WS_CAPTION, WS_CHILD,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::error::SurfaceError;
use crate::gpu::{
    create_renderer_for_surface, create_wgpu_instance, init_gpu_for_surface, render_surface_frame,
    trim_process_heap, ActiveRuntimeSync, StartupTransition,
};

struct WallpaperHost {
    progman: HWND,
    host_hwnd: HWND,
    defview: HWND,
    width: u32,
    height: u32,
}

#[repr(C)]
struct EnumState {
    defview: HWND,
    workerw: HWND,
}

unsafe extern "system" fn find_workerw_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam as *mut EnumState);
    let defview_cls = wide_null("SHELLDLL_DefView");
    let dv = FindWindowExW(hwnd, ptr::null_mut(), defview_cls.as_ptr(), ptr::null());
    if !dv.is_null() {
        state.defview = dv;
        let worker_cls = wide_null("WorkerW");

        // Classic Windows 10 / 11 (<24H2): top-level WorkerW sibling after the window holding SHELLDLL_DefView.
        let sibling = FindWindowExW(ptr::null_mut(), hwnd, worker_cls.as_ptr(), ptr::null());
        if !sibling.is_null() {
            state.workerw = sibling;
            return 0;
        }

        // Windows 11 24H2+: WorkerW can live as a child inside Progman right behind SHELLDLL_DefView.
        let child_after = FindWindowExW(hwnd, dv, worker_cls.as_ptr(), ptr::null());
        if !child_after.is_null() {
            state.workerw = child_after;
            return 0;
        }

        let any_child = FindWindowExW(hwnd, ptr::null_mut(), worker_cls.as_ptr(), ptr::null());
        if !any_child.is_null() {
            state.workerw = any_child;
            return 0;
        }
    }
    1
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn resolve_wallpaper_host() -> Option<WallpaperHost> {
    let progman_cls = wide_null("Progman");
    let progman = unsafe { FindWindowW(progman_cls.as_ptr(), ptr::null()) };
    if progman.is_null() {
        return None;
    }

    // Trigger Progman to create/raise the desktop WorkerW layer on Windows 10 & Windows 11.
    let mut msg_result: usize = 0;
    unsafe {
        SendMessageTimeoutW(
            progman,
            0x052C,
            0x000D,
            0x0001,
            SMTO_NORMAL,
            1000,
            &mut msg_result,
        );
    }

    let mut state = EnumState {
        defview: ptr::null_mut(),
        workerw: ptr::null_mut(),
    };
    unsafe {
        EnumWindows(
            Some(find_workerw_proc),
            (&mut state as *mut EnumState) as LPARAM,
        );
    }

    if state.workerw.is_null() && !state.defview.is_null() {
        let worker_cls = wide_null("WorkerW");
        unsafe {
            let child = FindWindowExW(progman, state.defview, worker_cls.as_ptr(), ptr::null());
            if !child.is_null() {
                state.workerw = child;
            }
        }
    }

    let host_hwnd = if !state.workerw.is_null() {
        state.workerw
    } else {
        progman
    };

    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let ok = unsafe { GetClientRect(host_hwnd, &mut rect) };
    let (w, h) = if ok != 0 && rect.right > rect.left && rect.bottom > rect.top {
        (
            (rect.right - rect.left) as u32,
            (rect.bottom - rect.top) as u32,
        )
    } else {
        unsafe {
            (
                GetSystemMetrics(SM_CXSCREEN).max(1) as u32,
                GetSystemMetrics(SM_CYSCREEN).max(1) as u32,
            )
        }
    };

    Some(WallpaperHost {
        progman,
        host_hwnd,
        defview: state.defview,
        width: w,
        height: h,
    })
}

fn attach_window_to_desktop(window: &Window, host: &WallpaperHost) -> HWND {
    let Ok(handle) = window.window_handle() else {
        return ptr::null_mut();
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return ptr::null_mut();
    };
    let hwnd = win32.hwnd.get() as HWND;

    unsafe {
        let mut style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        style &= !(WS_POPUP
            | WS_CAPTION
            | WS_THICKFRAME
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX
            | WS_SYSMENU);
        style |= WS_CHILD | WS_VISIBLE;
        SetWindowLongW(hwnd, GWL_STYLE, style as i32);

        let mut ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        ex_style |= WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT;
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex_style as i32);

        SetParent(hwnd, host.host_hwnd);

        // When falling back to Progman directly, insert immediately behind SHELLDLL_DefView so
        // desktop icons remain visible and interactive in front of the wallpaper.
        if host.host_hwnd == host.progman && !host.defview.is_null() {
            SetWindowPos(
                hwnd,
                host.defview,
                0,
                0,
                host.width as i32,
                host.height as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            );
        } else if host.host_hwnd == host.progman {
            SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                0,
                0,
                host.width as i32,
                host.height as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            );
        } else {
            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                0,
                0,
                host.width as i32,
                host.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            );
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }

    hwnd
}

fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn is_foreground_covering_monitor(our_hwnd: HWND, host: &WallpaperHost) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() || fg == our_hwnd || fg == host.host_hwnd || fg == host.progman {
            return false;
        }
        if IsWindowVisible(fg) == 0 || IsIconic(fg) != 0 {
            return false;
        }
        let cls = window_class_name(fg);
        if matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "ForegroundStaging"
        ) {
            return false;
        }

        if IsZoomed(fg) != 0 {
            return true;
        }

        let mut win_rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(fg, &mut win_rect) == 0 {
            return false;
        }

        let monitor = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return false;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut mi) == 0 {
            return false;
        }
        let mr = mi.rcMonitor;
        let mon_area = ((mr.right - mr.left).max(1) as i64) * ((mr.bottom - mr.top).max(1) as i64);
        let inter_w = (win_rect.right.min(mr.right) - win_rect.left.max(mr.left)).max(0) as i64;
        let inter_h = (win_rect.bottom.min(mr.bottom) - win_rect.top.max(mr.top)).max(0) as i64;
        let inter_area = inter_w * inter_h;
        inter_area * 100 >= mon_area * 95
    }
}

struct WindowsState {
    window: Arc<Window>,
    hwnd: HWND,
    surface: wgpu::Surface<'static>,
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    surface_config: wgpu::SurfaceConfiguration,
    renderer: AsciiRenderer,
}

struct WindowsWallpaperApp {
    render_config: Option<RenderConfig>,
    media: MediaSource,
    transition: StartupTransition,
    host: Option<WallpaperHost>,
    frame_interval: Duration,
    next_tick: Instant,
    next_cover_check: Instant,
    next_power_check: Instant,
    pause_when_covered: bool,
    covered: bool,
    runtime_sync: ActiveRuntimeSync,
    power_eco_active: bool,
    eco_frozen: bool,
    trimmed_after_first_draw: bool,
    state: Option<WindowsState>,
    init_error: Option<SurfaceError>,
}

impl WindowsWallpaperApp {
    fn is_video(&self) -> bool {
        matches!(self.media, MediaSource::Video(_))
    }
}

impl ApplicationHandler for WindowsWallpaperApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() || self.init_error.is_some() {
            return;
        }

        let host = resolve_wallpaper_host();
        let (init_w, init_h) = host
            .as_ref()
            .map(|h| (h.width, h.height))
            .unwrap_or((1920, 1080));

        let attrs = Window::default_attributes()
            .with_title("ascii-wall")
            .with_decorations(false)
            .with_inner_size(PhysicalSize::new(init_w, init_h))
            .with_position(PhysicalPosition::new(0, 0));

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                self.init_error = Some(SurfaceError::EventLoop(err.to_string()));
                event_loop.exit();
                return;
            }
        };

        let hwnd = if let Some(ref h) = host {
            attach_window_to_desktop(&window, h)
        } else {
            ptr::null_mut()
        };
        self.host = host;

        let instance = create_wgpu_instance();
        let surface = match instance.create_surface(window.clone()) {
            Ok(s) => s,
            Err(err) => {
                self.init_error = Some(SurfaceError::CreateSurface(err));
                event_loop.exit();
                return;
            }
        };

        let size = window.inner_size();
        let (device, queue, surface_config) = match init_gpu_for_surface(
            &instance,
            &surface,
            size.width.max(init_w),
            size.height.max(init_h),
        ) {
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
        self.state = Some(WindowsState {
            window,
            hwnd,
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
                let force = self.transition.is_active() || !self.trimmed_after_first_draw;
                if let Err(err) = render_surface_frame(
                    &state.surface,
                    &state.device,
                    &state.queue,
                    &state.surface_config,
                    &mut state.renderer,
                    &mut self.media,
                    &mut self.transition,
                    force,
                ) {
                    log::warn!("Windows wallpaper frame render failed: {err}");
                } else if !self.trimmed_after_first_draw {
                    self.trimmed_after_first_draw = true;
                    trim_process_heap();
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
        let ready = !self.transition.is_active() && self.transition.has_media_ready();

        if ready && is_video && now >= self.next_power_check {
            self.next_power_check = now + Duration::from_secs(2);
            self.runtime_sync.poll();
            if self.runtime_sync.auto_eco_on_battery {
                self.power_eco_active = detect_power_state().is_eco_trigger();
            } else {
                self.power_eco_active = false;
            }
        }

        let prev_frozen = self.covered || self.eco_frozen;
        if ready && is_video {
            self.eco_frozen = self.runtime_sync.manual_paused
                || self.runtime_sync.performance_mode.freezes_video()
                || (self.runtime_sync.auto_eco_on_battery && self.power_eco_active);
        }

        if self.pause_when_covered
            && is_video
            && ready
            && now >= self.next_cover_check
        {
            self.next_cover_check = now + Duration::from_millis(500);
            self.covered = match self.host.as_ref() {
                Some(host) => is_foreground_covering_monitor(state.hwnd, host),
                None => false,
            };
        }

        let now_frozen = self.covered || self.eco_frozen;
        if ready && is_video && now_frozen != prev_frozen {
            self.media.set_video_paused(now_frozen);
            if !now_frozen {
                self.next_tick = now;
            }
        } else if ready && is_video && !now_frozen {
            self.media.set_video_paused(false);
        }

        if self.transition.is_active() {
            let step = Duration::from_millis(16);
            if now >= self.next_tick {
                self.next_tick = now + step;
                state.window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_tick));
        } else if is_video && !now_frozen {
            if now >= self.next_tick {
                self.next_tick = now + self.frame_interval;
                state.window.request_redraw();
            }
            let wakeup = self
                .next_tick
                .min(self.next_cover_check)
                .min(self.next_power_check);
            event_loop.set_control_flow(ControlFlow::WaitUntil(wakeup));
        } else if is_video && now_frozen {
            let wakeup = if self.pause_when_covered {
                self.next_cover_check.min(self.next_power_check)
            } else {
                self.next_power_check
            };
            event_loop.set_control_flow(ControlFlow::WaitUntil(wakeup));
        } else {
            if state.renderer.poll_shader_reload() {
                state.window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_secs(1)));
        }
    }
}

/// Runs the live Windows 10/11 (`Progman` + `WorkerW`) desktop wallpaper behind icons.
#[allow(clippy::too_many_arguments)]
pub fn run_windows_wallpaper(
    media: MediaSource,
    render_config: RenderConfig,
    fps: u32,
    transition_type: TransitionType,
    transition_ms: u32,
    pause_when_covered: bool,
    performance_mode: PerformanceMode,
    auto_eco_on_battery: bool,
) -> Result<(), SurfaceError> {
    let event_loop = EventLoop::new().map_err(|err| SurfaceError::EventLoop(err.to_string()))?;
    let frame_interval = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
    let is_video = matches!(media, MediaSource::Video(_));
    let is_static = !is_video;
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
    let transition = StartupTransition::new(transition_type, transition_ms, is_static);
    if !transition.is_active() && !initial_eco_freeze {
        media.set_video_paused(false);
    }

    let now = Instant::now();
    let mut app = WindowsWallpaperApp {
        render_config: Some(render_config),
        media,
        transition,
        host: None,
        frame_interval,
        next_tick: now + frame_interval,
        next_cover_check: now + Duration::from_millis(500),
        next_power_check: now + Duration::from_secs(2),
        pause_when_covered,
        covered: false,
        runtime_sync,
        power_eco_active,
        eco_frozen: initial_eco_freeze,
        trimmed_after_first_draw: false,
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
