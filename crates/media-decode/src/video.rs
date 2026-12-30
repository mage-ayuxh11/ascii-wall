use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use core_render::RgbaFrame;
use crossbeam_channel::Receiver;

/// Background looping video decoder streaming RGBA8 frames over a bounded channel.
pub struct VideoStream {
    pub receiver: Receiver<RgbaFrame>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl VideoStream {
    /// Pauses or resumes frame emission after the initial frame-0 emission.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }
}

impl Drop for VideoStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        while self.receiver.try_recv().is_ok() {}
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(all(not(feature = "ffmpeg"), not(target_os = "windows")))]
impl VideoStream {
    /// Returns [`MediaError::VideoSupportDisabled`] when built without the `ffmpeg` feature.
    pub fn open(_path: &std::path::Path, _target_fps: u32) -> Result<Self, crate::error::MediaError> {
        Err(crate::error::MediaError::VideoSupportDisabled)
    }

    /// Returns [`MediaError::VideoSupportDisabled`] when built without the `ffmpeg` feature.
    pub fn open_with_pause(
        _path: &std::path::Path,
        _target_fps: u32,
        _start_paused: bool,
    ) -> Result<Self, crate::error::MediaError> {
        Err(crate::error::MediaError::VideoSupportDisabled)
    }
}

#[cfg(all(not(feature = "ffmpeg"), target_os = "windows"))]
mod cli_imp {
    use std::io::Read;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    use core_render::RgbaFrame;
    use crossbeam_channel::{bounded, TrySendError};

    use super::VideoStream;
    use crate::error::MediaError;
    use crate::{hide_console_window, resolve_media_tool};

    fn probe_video_dimensions(path: &Path) -> Result<(u32, u32), MediaError> {
        let mut cmd = Command::new(resolve_media_tool("ffprobe"));
        cmd.args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=s=x:p=0",
        ])
        .arg(path);
        hide_console_window(&mut cmd);
        let out = cmd.output().map_err(|err| {
            MediaError::VideoDecode(format!("failed to run ffprobe.exe: {err}"))
        })?;
        if !out.status.success() {
            return Err(MediaError::VideoDecode(format!(
                "ffprobe exited with {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        let line = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let (w_s, h_s) = line.split_once('x').ok_or_else(|| {
            MediaError::VideoDecode(format!("unexpected ffprobe dimensions '{line}'"))
        })?;
        let w = w_s.trim().parse::<u32>().map_err(|_| {
            MediaError::VideoDecode(format!("invalid video width '{w_s}'"))
        })?;
        let h = h_s.trim().parse::<u32>().map_err(|_| {
            MediaError::VideoDecode(format!("invalid video height '{h_s}'"))
        })?;
        if w == 0 || h == 0 {
            return Err(MediaError::VideoDecode(
                "video dimensions must be non-zero".to_string(),
            ));
        }
        Ok((w, h))
    }

    impl VideoStream {
        /// Opens a video file using bundled/PATH `ffmpeg.exe` and streams looping RGBA8 frames.
        pub fn open(path: &Path, target_fps: u32) -> Result<Self, MediaError> {
            Self::open_with_pause(path, target_fps, false)
        }

        /// Opens a video file, optionally pausing after emitting frame 0 until `set_paused(false)`.
        pub fn open_with_pause(
            path: &Path,
            target_fps: u32,
            start_paused: bool,
        ) -> Result<Self, MediaError> {
            let _ = std::fs::metadata(path)?;
            let (width, height) = probe_video_dimensions(path)?;
            let frame_bytes = (width as usize)
                .checked_mul(height as usize)
                .and_then(|px| px.checked_mul(4))
                .ok_or(MediaError::InvalidFrame("video frame size overflow"))?;

            let mut cmd = Command::new(resolve_media_tool("ffmpeg"));
            cmd.args(["-hide_banner", "-loglevel", "error", "-stream_loop", "-1", "-i"])
                .arg(path)
                .args([
                    "-vf",
                    &format!("fps={}", target_fps.max(1)),
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "-",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            hide_console_window(&mut cmd);

            let mut child = cmd.spawn().map_err(|err| {
                MediaError::VideoDecode(format!("failed to spawn ffmpeg.exe: {err}"))
            })?;
            let mut stdout = child.stdout.take().ok_or_else(|| {
                MediaError::VideoDecode("ffmpeg stdout pipe unavailable".to_string())
            })?;

            let (sender, receiver) = bounded::<RgbaFrame>(2);
            let stop = Arc::new(AtomicBool::new(false));
            let paused = Arc::new(AtomicBool::new(start_paused));
            let stop_worker = Arc::clone(&stop);
            let paused_worker = Arc::clone(&paused);
            let frame_interval = Duration::from_secs_f64(1.0 / target_fps.max(1) as f64);

            let worker = thread::Builder::new()
                .name("media-decode-ffmpeg-cli".to_string())
                .spawn(move || {
                    let mut next_frame_time = Instant::now();
                    let mut emitted_first = false;
                    let mut buf = vec![0u8; frame_bytes];

                    while !stop_worker.load(Ordering::Acquire) {
                        if emitted_first && paused_worker.load(Ordering::Acquire) {
                            while paused_worker.load(Ordering::Acquire)
                                && !stop_worker.load(Ordering::Acquire)
                            {
                                thread::sleep(Duration::from_millis(15));
                            }
                            next_frame_time = Instant::now() + frame_interval;
                            continue;
                        }

                        if stdout.read_exact(&mut buf).is_err() {
                            break;
                        }

                        let frame = match RgbaFrame::new(width, height, buf.clone()) {
                            Ok(f) => f,
                            Err(_) => break,
                        };

                        if emitted_first {
                            loop {
                                if stop_worker.load(Ordering::Acquire) {
                                    break;
                                }
                                let now = Instant::now();
                                if now >= next_frame_time {
                                    if now.saturating_duration_since(next_frame_time)
                                        > frame_interval * 2
                                    {
                                        next_frame_time = now + frame_interval;
                                    } else {
                                        next_frame_time += frame_interval;
                                    }
                                    break;
                                }
                                let rem = next_frame_time.saturating_duration_since(now);
                                thread::sleep(rem.min(Duration::from_millis(5)));
                            }
                        } else {
                            emitted_first = true;
                            next_frame_time = Instant::now() + frame_interval;
                        }

                        let mut pending = frame;
                        loop {
                            if stop_worker.load(Ordering::Acquire) {
                                break;
                            }
                            match sender.try_send(pending) {
                                Ok(()) => break,
                                Err(TrySendError::Full(returned)) => {
                                    pending = returned;
                                    thread::sleep(Duration::from_millis(2));
                                }
                                Err(TrySendError::Disconnected(_)) => {
                                    stop_worker.store(true, Ordering::Release);
                                    break;
                                }
                            }
                        }
                    }

                    let _ = child.kill();
                    let _ = child.wait();
                })?;

            Ok(Self {
                receiver,
                stop,
                paused,
                worker: Some(worker),
            })
        }
    }
}

#[cfg(feature = "ffmpeg")]
mod imp {
    use std::ffi::{c_int, c_void};
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, OnceLock};
    use std::thread;
    use std::time::{Duration, Instant};

    use core_render::RgbaFrame;
    use crossbeam_channel::{bounded, Sender, TrySendError};
    use ffmpeg_next::ffi::{
        av_buffer_unref, av_frame_unref, av_hwdevice_ctx_create, av_hwframe_transfer_data,
        avcodec_default_get_format, avcodec_get_hw_config, AVBufferRef, AVCodecContext,
        AVHWDeviceType, AVPixelFormat, AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX,
    };
    use ffmpeg_next::format::Pixel;
    use ffmpeg_next::software::scaling::{Context as SwsContext, Flags as SwsFlags};

    use super::VideoStream;
    use crate::error::MediaError;

    static FFMPEG_INIT: OnceLock<Result<(), ffmpeg_next::Error>> = OnceLock::new();

    const PREFERRED_HW_DEVICES: &[AVHWDeviceType] = &[
        AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
        AVHWDeviceType::AV_HWDEVICE_TYPE_DRM,
        AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA,
        AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN,
        AVHWDeviceType::AV_HWDEVICE_TYPE_VDPAU,
    ];

    fn init_ffmpeg() -> Result<(), MediaError> {
        let res = FFMPEG_INIT.get_or_init(ffmpeg_next::init);
        (*res).map_err(MediaError::Ffmpeg)
    }

    struct VideoDecoderState {
        decoder: ffmpeg_next::codec::decoder::Video,
        hw_pix_fmt: Option<AVPixelFormat>,
    }

    /// Selects the configured hardware pixel format when FFmpeg offers it, otherwise falls back
    /// to FFmpeg's default format negotiation.
    ///
    /// # Safety
    /// Called by libavcodec with a valid `AVCodecContext` and a `AV_PIX_FMT_NONE`-terminated
    /// format list. `ctx.opaque` encodes the target `AVPixelFormat` discriminant as `isize`.
    unsafe extern "C" fn select_hw_pixel_format(
        ctx: *mut AVCodecContext,
        pix_fmts: *const AVPixelFormat,
    ) -> AVPixelFormat {
        if !ctx.is_null() && !pix_fmts.is_null() {
            let target_raw = (*ctx).opaque as isize as i32;
            let mut cursor = pix_fmts;
            while *cursor != AVPixelFormat::AV_PIX_FMT_NONE {
                if *cursor as i32 == target_raw {
                    return *cursor;
                }
                cursor = cursor.add(1);
            }
        }
        avcodec_default_get_format(ctx, pix_fmts)
    }

    fn find_hw_pix_fmt(codec: ffmpeg_next::Codec, dev_type: AVHWDeviceType) -> Option<AVPixelFormat> {
        let mut index = 0;
        loop {
            // SAFETY: `codec.as_ptr()` is a valid `AVCodec` and `avcodec_get_hw_config` returns
            // either a static descriptor pointer or null when `index` is out of range.
            let cfg = unsafe { avcodec_get_hw_config(codec.as_ptr(), index) };
            if cfg.is_null() {
                return None;
            }
            // SAFETY: `cfg` was checked non-null above.
            let cfg_ref = unsafe { &*cfg };
            if (cfg_ref.methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as c_int) != 0
                && cfg_ref.device_type == dev_type
                && cfg_ref.pix_fmt != AVPixelFormat::AV_PIX_FMT_NONE
            {
                return Some(cfg_ref.pix_fmt);
            }
            index += 1;
        }
    }

    fn try_open_hw_decoder(
        params: &ffmpeg_next::codec::Parameters,
        codec: ffmpeg_next::Codec,
        dev_type: AVHWDeviceType,
        hw_pix_fmt: AVPixelFormat,
    ) -> Option<VideoDecoderState> {
        let mut hw_device_ctx: *mut AVBufferRef = ptr::null_mut();
        // SAFETY: `hw_device_ctx` is initialized to null; FFmpeg allocates and populates it on
        // success (return code 0) and leaves it null or unreferenced on failure.
        let rc = unsafe {
            av_hwdevice_ctx_create(
                &mut hw_device_ctx,
                dev_type,
                ptr::null(),
                ptr::null_mut(),
                0,
            )
        };
        if rc < 0 || hw_device_ctx.is_null() {
            if !hw_device_ctx.is_null() {
                // SAFETY: `hw_device_ctx` is valid if non-null.
                unsafe { av_buffer_unref(&mut hw_device_ctx) };
            }
            log::debug!(
                "hardware device {:?} unavailable for codec '{}'",
                dev_type,
                codec.name()
            );
            return None;
        }

        let mut ctx = match ffmpeg_next::codec::context::Context::from_parameters(params.clone()) {
            Ok(c) => c,
            Err(err) => {
                // SAFETY: `ctx` was not created, so we still own `hw_device_ctx`.
                unsafe { av_buffer_unref(&mut hw_device_ctx) };
                log::debug!("failed to allocate codec context for hw decode: {err}");
                return None;
            }
        };

        // SAFETY: `ctx.as_mut_ptr()` is uniquely owned. Ownership of `hw_device_ctx` is moved into
        // `AVCodecContext.hw_device_ctx`, which `avcodec_free_context` unrefs when `ctx` drops.
        // `opaque` encodes the `i32` discriminant of `hw_pix_fmt` without allocating.
        unsafe {
            let raw = ctx.as_mut_ptr();
            (*raw).hw_device_ctx = hw_device_ctx;
            (*raw).opaque = (hw_pix_fmt as i32 as isize) as *mut c_void;
            (*raw).get_format = Some(select_hw_pixel_format);
        }

        match ctx.decoder().open_as(codec).and_then(|o| o.video()) {
            Ok(decoder) => {
                log::info!(
                    "opened hardware video decoder '{}' using {:?}",
                    codec.name(),
                    dev_type
                );
                Some(VideoDecoderState {
                    decoder,
                    hw_pix_fmt: Some(hw_pix_fmt),
                })
            }
            Err(err) => {
                log::debug!(
                    "failed to open hardware decoder '{}' on {:?} ({err}); trying fallback",
                    codec.name(),
                    dev_type
                );
                None
            }
        }
    }

    fn open_software_decoder(
        params: &ffmpeg_next::codec::Parameters,
    ) -> Result<VideoDecoderState, MediaError> {
        let decoder = ffmpeg_next::codec::context::Context::from_parameters(params.clone())?
            .decoder()
            .video()?;
        Ok(VideoDecoderState {
            decoder,
            hw_pix_fmt: None,
        })
    }

    fn open_preferred_decoder(
        params: &ffmpeg_next::codec::Parameters,
    ) -> Result<VideoDecoderState, MediaError> {
        if let Some(codec) = ffmpeg_next::codec::decoder::find(params.id()) {
            for &dev_type in PREFERRED_HW_DEVICES {
                if let Some(hw_pix_fmt) = find_hw_pix_fmt(codec, dev_type) {
                    if let Some(state) = try_open_hw_decoder(params, codec, dev_type, hw_pix_fmt) {
                        return Ok(state);
                    }
                }
            }
        }

        log::info!("using software video decoding for codec {:?}", params.id());
        open_software_decoder(params)
    }

    impl VideoStream {
        /// Opens a video file and spawns a background looping decoder thread synced to `target_fps`.
        pub fn open(path: &Path, target_fps: u32) -> Result<Self, MediaError> {
            Self::open_with_pause(path, target_fps, false)
        }

        /// Opens a video file, optionally pausing after emitting frame 0 until `set_paused(false)`.
        pub fn open_with_pause(
            path: &Path,
            target_fps: u32,
            start_paused: bool,
        ) -> Result<Self, MediaError> {
            let _ = std::fs::metadata(path)?;
            init_ffmpeg()?;

            let ictx = ffmpeg_next::format::input(path)?;
            let stream = ictx
                .streams()
                .best(ffmpeg_next::media::Type::Video)
                .ok_or_else(|| MediaError::NoVideoStream(path.to_path_buf()))?;

            let stream_index = stream.index();
            let stream_params = stream.parameters();
            let decoder_state = open_preferred_decoder(&stream_params)?;

            let (sender, receiver) = bounded::<RgbaFrame>(2);
            let stop = Arc::new(AtomicBool::new(false));
            let paused = Arc::new(AtomicBool::new(start_paused));
            let stop_worker = Arc::clone(&stop);
            let paused_worker = Arc::clone(&paused);
            let path_owned = path.to_path_buf();

            let worker = thread::Builder::new()
                .name("media-decode-video".to_string())
                .spawn(move || {
                    run_decode_loop(
                        path_owned,
                        ictx,
                        stream_index,
                        stream_params,
                        decoder_state,
                        target_fps,
                        sender,
                        stop_worker,
                        paused_worker,
                    );
                })?;

            Ok(Self {
                receiver,
                stop,
                paused,
                worker: Some(worker),
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_decode_loop(
        path: PathBuf,
        mut ictx: ffmpeg_next::format::context::Input,
        stream_index: usize,
        stream_params: ffmpeg_next::codec::Parameters,
        mut state: VideoDecoderState,
        target_fps: u32,
        sender: Sender<RgbaFrame>,
        stop: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
    ) {
        let frame_interval = Duration::from_secs_f64(1.0 / target_fps.max(1) as f64);
        let mut next_frame_time = Instant::now();
        let mut decoded_frame = ffmpeg_next::frame::Video::empty();
        let mut sw_frame = ffmpeg_next::frame::Video::empty();
        let mut rgba_frame = ffmpeg_next::frame::Video::empty();
        let mut scaler: Option<SwsContext> = None;
        let mut emitted_any_frame = false;

        'outer: while !stop.load(Ordering::Acquire) {
            let mut decoded_in_pass = false;

            loop {
                if stop.load(Ordering::Acquire) {
                    break 'outer;
                }

                let mut packet = ffmpeg_next::Packet::empty();
                match packet.read(&mut ictx) {
                    Ok(()) => {
                        if packet.stream() != stream_index {
                            continue;
                        }
                        if let Err(err) = state.decoder.send_packet(&packet) {
                            if state.hw_pix_fmt.is_some() && !emitted_any_frame {
                                log::warn!(
                                    "hardware packet decode failed for '{}' ({err}); falling back to software",
                                    path.display()
                                );
                                if switch_to_software(&mut ictx, &stream_params, &mut state, &mut scaler) {
                                    break;
                                }
                            }
                            log::warn!("send_packet error for '{}': {err}", path.display());
                            continue;
                        }
                    }
                    Err(ffmpeg_next::Error::Eof) => {
                        // Drain buffered frames at end of stream before looping.
                        let _ = state.decoder.send_eof();
                        let drain_ok = drain_decoder(
                            &path,
                            &mut state,
                            &mut decoded_frame,
                            &mut sw_frame,
                            &mut rgba_frame,
                            &mut scaler,
                            frame_interval,
                            &mut next_frame_time,
                            &sender,
                            &stop,
                            &paused,
                            &mut decoded_in_pass,
                            &mut emitted_any_frame,
                        );
                        if !drain_ok {
                            break 'outer;
                        }
                        break;
                    }
                    Err(ffmpeg_next::Error::InvalidData) => continue,
                    Err(err) => {
                        log::error!("demux error for '{}': {err}", path.display());
                        break 'outer;
                    }
                }

                match drain_decoder(
                    &path,
                    &mut state,
                    &mut decoded_frame,
                    &mut sw_frame,
                    &mut rgba_frame,
                    &mut scaler,
                    frame_interval,
                    &mut next_frame_time,
                    &sender,
                    &stop,
                    &paused,
                    &mut decoded_in_pass,
                    &mut emitted_any_frame,
                ) {
                    true => {}
                    false => {
                        if state.hw_pix_fmt.is_some()
                            && !emitted_any_frame
                            && !stop.load(Ordering::Acquire)
                        {
                            log::warn!(
                                "hardware frame processing failed for '{}'; falling back to software",
                                path.display()
                            );
                            if switch_to_software(&mut ictx, &stream_params, &mut state, &mut scaler)
                            {
                                break;
                            }
                        }
                        break 'outer;
                    }
                }
            }

            if stop.load(Ordering::Acquire) {
                break;
            }

            if !decoded_in_pass && emitted_any_frame {
                log::warn!("loop pass produced no frames for '{}'; stopping", path.display());
                break;
            }

            // Rewind to the start of the stream and flush the decoder for seamless looping.
            if let Err(err) = ictx.seek(0, ..0) {
                if let Err(fallback_err) = ictx.seek(0, ..) {
                    log::error!(
                        "failed to seek '{}' back to start for looping ({err}; {fallback_err})",
                        path.display()
                    );
                    break;
                }
            }
            state.decoder.flush();
        }
    }

    fn switch_to_software(
        ictx: &mut ffmpeg_next::format::context::Input,
        stream_params: &ffmpeg_next::codec::Parameters,
        state: &mut VideoDecoderState,
        scaler: &mut Option<SwsContext>,
    ) -> bool {
        match open_software_decoder(stream_params) {
            Ok(sw_state) => {
                *state = sw_state;
                *scaler = None;
                let _ = ictx.seek(0, ..0).or_else(|_| ictx.seek(0, ..));
                true
            }
            Err(err) => {
                log::error!("software decoder fallback failed: {err}");
                false
            }
        }
    }

    /// Receives all currently ready frames from `state.decoder`, converts them to RGBA8, paces
    /// output to `frame_interval`, and sends them to `sender`. Returns `false` if the worker
    /// should stop or fall back.
    #[allow(clippy::too_many_arguments)]
    fn drain_decoder(
        path: &Path,
        state: &mut VideoDecoderState,
        decoded_frame: &mut ffmpeg_next::frame::Video,
        sw_frame: &mut ffmpeg_next::frame::Video,
        rgba_frame: &mut ffmpeg_next::frame::Video,
        scaler: &mut Option<SwsContext>,
        frame_interval: Duration,
        next_frame_time: &mut Instant,
        sender: &Sender<RgbaFrame>,
        stop: &Arc<AtomicBool>,
        paused: &Arc<AtomicBool>,
        decoded_in_pass: &mut bool,
        emitted_any_frame: &mut bool,
    ) -> bool {
        loop {
            if stop.load(Ordering::Acquire) {
                return false;
            }

            match state.decoder.receive_frame(decoded_frame) {
                Ok(()) => {}
                Err(ffmpeg_next::Error::Other { errno }) if errno == ffmpeg_next::error::EAGAIN => {
                    return true;
                }
                Err(ffmpeg_next::Error::Eof) => {
                    return true;
                }
                Err(err) => {
                    log::error!("receive_frame error for '{}': {err}", path.display());
                    return false;
                }
            }

            // Transfer hardware surfaces to system memory before scaling to RGBA.
            // SAFETY: `decoded_frame` and `sw_frame` hold valid `AVFrame` pointers.
            let is_hw_frame = unsafe { !(*decoded_frame.as_ptr()).hw_frames_ctx.is_null() }
                || state.hw_pix_fmt.is_some_and(|fmt| {
                    // SAFETY: `decoded_frame.as_ptr()` is valid.
                    unsafe { (*decoded_frame.as_ptr()).format == fmt as i32 }
                });

            let src_frame: &ffmpeg_next::frame::Video = if is_hw_frame {
                // SAFETY: `sw_frame` is a valid owned `AVFrame`; unref clears any prior frame
                // before `av_hwframe_transfer_data` writes the new host-memory planes.
                let rc = unsafe {
                    av_frame_unref(sw_frame.as_mut_ptr());
                    av_hwframe_transfer_data(sw_frame.as_mut_ptr(), decoded_frame.as_ptr(), 0)
                };
                if rc < 0 {
                    log::error!(
                        "av_hwframe_transfer_data failed for '{}': {}",
                        path.display(),
                        ffmpeg_next::Error::from(rc)
                    );
                    return false;
                }
                sw_frame
            } else {
                decoded_frame
            };

            let width = src_frame.width();
            let height = src_frame.height();
            let format = src_frame.format();
            if width == 0 || height == 0 || format == Pixel::None {
                continue;
            }

            let needs_new_scaler = match scaler.as_ref() {
                Some(existing) => {
                    let input = existing.input();
                    input.format != format || input.width != width || input.height != height
                }
                None => true,
            };

            if needs_new_scaler {
                match SwsContext::get(
                    format,
                    width,
                    height,
                    Pixel::RGBA,
                    width,
                    height,
                    SwsFlags::BILINEAR,
                ) {
                    Ok(ctx) => {
                        *scaler = Some(ctx);
                        *rgba_frame = ffmpeg_next::frame::Video::empty();
                    }
                    Err(err) => {
                        log::error!("failed to create swscale context: {err}");
                        return false;
                    }
                }
            }

            let Some(sws) = scaler.as_mut() else {
                return false;
            };
            if let Err(err) = sws.run(src_frame, rgba_frame) {
                log::error!("swscale run failed for '{}': {err}", path.display());
                return false;
            }

            let frame = match copy_rgba_frame(rgba_frame, width, height) {
                Ok(f) => f,
                Err(err) => {
                    log::error!("invalid scaled frame for '{}': {err}", path.display());
                    return false;
                }
            };

            let was_first_frame = !*emitted_any_frame;
            *decoded_in_pass = true;
            *emitted_any_frame = true;

            if !pace_and_send(frame, frame_interval, next_frame_time, sender, stop) {
                return false;
            }

            if was_first_frame {
                while paused.load(Ordering::Acquire) {
                    if stop.load(Ordering::Acquire) {
                        return false;
                    }
                    thread::sleep(Duration::from_millis(5));
                    *next_frame_time = Instant::now() + frame_interval;
                }
            }
        }
    }

    fn copy_rgba_frame(
        rgba_frame: &ffmpeg_next::frame::Video,
        width: u32,
        height: u32,
    ) -> Result<RgbaFrame, MediaError> {
        let row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or(MediaError::InvalidFrame("frame byte size overflow"))?;
        let stride = rgba_frame.stride(0);
        if stride < row_bytes {
            return Err(MediaError::InvalidFrame("RGBA plane stride smaller than row width"));
        }

        let plane = rgba_frame.data(0);
        let h = height as usize;
        let mut data = Vec::with_capacity(row_bytes * h);
        if stride == row_bytes {
            data.extend_from_slice(&plane[..row_bytes * h]);
        } else {
            for y in 0..h {
                let start = y * stride;
                data.extend_from_slice(&plane[start..start + row_bytes]);
            }
        }

        RgbaFrame::new(width, height, data).map_err(MediaError::InvalidFrame)
    }

    fn pace_and_send(
        mut frame: RgbaFrame,
        frame_interval: Duration,
        next_frame_time: &mut Instant,
        sender: &Sender<RgbaFrame>,
        stop: &Arc<AtomicBool>,
    ) -> bool {
        // Sleep in short slices until the target frame deadline so shutdown stays responsive.
        loop {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            let now = Instant::now();
            if now >= *next_frame_time {
                if now.saturating_duration_since(*next_frame_time) > frame_interval * 2 {
                    *next_frame_time = now + frame_interval;
                } else {
                    *next_frame_time += frame_interval;
                }
                break;
            }
            let remaining = next_frame_time.saturating_duration_since(now);
            thread::sleep(remaining.min(Duration::from_millis(5)));
        }

        loop {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            match sender.try_send(frame) {
                Ok(()) => return true,
                Err(TrySendError::Full(returned)) => {
                    frame = returned;
                    thread::sleep(Duration::from_millis(2));
                }
                Err(TrySendError::Disconnected(_)) => return false,
            }
        }
    }
}
