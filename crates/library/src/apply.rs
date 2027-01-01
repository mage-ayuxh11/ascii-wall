use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use core_render::{ColorMode, PerformanceMode, StylePreset, TransitionType};
use thiserror::Error;

use crate::error::LibraryError;
use crate::store::LibraryManager;
use crate::types::LibraryItem;

#[derive(Debug, Error)]
pub enum ApplyError {
    #[error("library error: {0}")]
    Library(#[from] LibraryError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    #[error("failed to apply KDE Plasma wallpaper via D-Bus: {0}")]
    PlasmaDbus(String),

    #[error("failed to launch ascii-wall daemon: {0}")]
    DaemonLaunch(String),

    #[error("no matching wallpapers available in playlist")]
    EmptyPlaylist,
}

/// Applies the item identified by `item_id` as the live desktop wallpaper (KDE Plasma 6 via
/// D-Bus, standalone `ascii-wall` Wayland `Layer::Background` daemon, or Windows desktop host),
/// ensuring its cached frame-0 poster and incrementing `transition_nonce`.
pub fn apply_wallpaper(mgr: &mut LibraryManager, item_id: &str) -> Result<String, ApplyError> {
    let _ = mgr.ensure_poster(item_id);
    let nonce = mgr.bump_transition_nonce()?;

    let item = mgr
        .store
        .items
        .iter()
        .find(|i| i.id == item_id)
        .ok_or_else(|| LibraryError::ItemNotFound(item_id.to_string()))?
        .clone();

    let resolved_transition = item.transition_type.resolve_random(nonce);
    mgr.save_active_state(&item)?;

    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    #[cfg(target_os = "linux")]
    if desktop.to_ascii_uppercase().contains("KDE") {
        apply_kde_plasma(mgr, &item, resolved_transition, nonce)?;
        return Ok(format!(
            "Applied to KDE Plasma · {}",
            resolved_transition.label()
        ));
    }

    let _ = (desktop, nonce);
    apply_standalone_daemon(mgr, &item, resolved_transition)?;
    #[cfg(target_os = "windows")]
    {
        Ok(format!(
            "Applied Windows desktop wallpaper · {}",
            resolved_transition.label()
        ))
    }
    #[cfg(not(target_os = "windows"))]
    Ok(format!(
        "Applied via ascii-wall (--gpu {}, {})",
        mgr.store.gpu_backend.cli_arg(),
        resolved_transition.label()
    ))
}

/// Advances to the next playlist wallpaper matching `mgr.store.playlist` and applies it.
pub fn apply_next_wallpaper(
    mgr: &mut LibraryManager,
    current_id: Option<&str>,
    seed: u64,
) -> Result<(String, String), ApplyError> {
    let resolved_current = current_id
        .map(|s| s.to_string())
        .or_else(|| mgr.load_active_state().map(|a| a.item_id));
    let next_id = mgr
        .pick_next_playlist_item(resolved_current.as_deref(), seed)
        .ok_or(ApplyError::EmptyPlaylist)?;
    let msg = apply_wallpaper(mgr, &next_id)?;
    Ok((next_id, msg))
}

/// Updates manual pause state in `library.json`, `active.json`, and KDE Plasma (when active).
pub fn set_manual_paused(mgr: &mut LibraryManager, paused: bool) -> Result<(), ApplyError> {
    mgr.set_manual_paused_state(paused)?;
    #[cfg(target_os = "linux")]
    if is_kde_plasma_session() {
        let script = format!(
            concat!(
                "var allDesktops = desktops();\n",
                "for (var i = 0; i < allDesktops.length; i++) {{\n",
                "    var d = allDesktops[i];\n",
                "    if (d.wallpaperPlugin === \"local.ascii.wall\") {{\n",
                "        d.currentConfigGroup = [\"Wallpaper\", \"local.ascii.wall\", \"General\"];\n",
                "        d.writeConfig(\"ManualPaused\", {paused});\n",
                "        d.reloadConfig();\n",
                "    }}\n",
                "}}"
            ),
            paused = paused
        );
        let _ = run_plasma_evaluate_script(&script);
    }
    Ok(())
}

/// Syncs runtime performance/power settings to `active.json` and KDE Plasma without changing the
/// current wallpaper or re-triggering its transition.
pub fn sync_runtime_settings(mgr: &LibraryManager) -> Result<(), LibraryError> {
    if let Some(mut active) = mgr.load_active_state() {
        active.performance_mode = mgr.store.performance_mode;
        active.pause_when_covered = mgr.store.pause_when_covered;
        active.auto_eco_on_battery = mgr.store.auto_eco_on_battery;
        active.manual_paused = mgr.store.manual_paused;
        fs::create_dir_all(mgr.state_dir())?;
        let path = mgr.active_json_path();
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(&active)?)?;
        fs::rename(tmp, path)?;
    }
    #[cfg(target_os = "linux")]
    if is_kde_plasma_session() {
        let perf_json = serde_json::to_string(mgr.store.performance_mode.slug())
            .unwrap_or_else(|_| "\"balanced\"".to_string());
        let fps_cap = mgr.store.performance_mode.target_fps();
        let script = format!(
            concat!(
                "var allDesktops = desktops();\n",
                "for (var i = 0; i < allDesktops.length; i++) {{\n",
                "    var d = allDesktops[i];\n",
                "    if (d.wallpaperPlugin === \"local.ascii.wall\") {{\n",
                "        d.currentConfigGroup = [\"Wallpaper\", \"local.ascii.wall\", \"General\"];\n",
                "        d.writeConfig(\"PerformanceMode\", {perf_mode});\n",
                "        d.writeConfig(\"VideoFpsCap\", {fps_cap});\n",
                "        d.writeConfig(\"AutoEcoOnBattery\", {auto_eco});\n",
                "        d.writeConfig(\"PauseWhenCovered\", {pause_covered});\n",
                "        d.reloadConfig();\n",
                "    }}\n",
                "}}"
            ),
            perf_mode = perf_json,
            fps_cap = fps_cap,
            auto_eco = mgr.store.auto_eco_on_battery,
            pause_covered = mgr.store.pause_when_covered,
        );
        let _ = run_plasma_evaluate_script(&script);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn is_kde_plasma_session() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_uppercase()
        .contains("KDE")
}

/// Builds the KDE Plasma `evaluateScript` JS payload with properly JSON-escaped string literals.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn build_plasma_evaluate_script(
    mgr: &LibraryManager,
    item: &LibraryItem,
    resolved_transition: TransitionType,
    nonce: u64,
) -> String {
    let cfg = item.effective_render_config(mgr.shader_path().to_path_buf());
    let color_mode_int = match item.style {
        StylePreset::Mono => 3,
        _ => match cfg.color_mode {
            ColorMode::Truecolor => 0,
            ColorMode::Matrix => 1,
            ColorMode::Amber => 2,
        },
    };

    let input_json = serde_json::to_string(&item.source_path.to_string_lossy().as_ref())
        .unwrap_or_else(|_| "\"\"".to_string());
    let charset_json =
        serde_json::to_string(&cfg.charset).unwrap_or_else(|_| "\" .:-=+*#%@\"".to_string());
    let symbol_style_json =
        serde_json::to_string(item.symbol_style.slug()).unwrap_or_else(|_| "\"classic\"".to_string());
    let transition_json = serde_json::to_string(resolved_transition.slug())
        .unwrap_or_else(|_| "\"ascii_cascade\"".to_string());
    let poster_str = item
        .thumb_poster_path
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let poster_json =
        serde_json::to_string(&poster_str).unwrap_or_else(|_| "\"\"".to_string());
    let perf_json = serde_json::to_string(mgr.store.performance_mode.slug())
        .unwrap_or_else(|_| "\"balanced\"".to_string());
    let fps_cap = mgr.store.performance_mode.target_fps();
    let use_custom_cell = cfg.custom_cell_size;

    format!(
        concat!(
            "var allDesktops = desktops();\n",
            "for (var i = 0; i < allDesktops.length; i++) {{\n",
            "    var d = allDesktops[i];\n",
            "    d.wallpaperPlugin = \"local.ascii.wall\";\n",
            "    d.currentConfigGroup = [\"Wallpaper\", \"local.ascii.wall\", \"General\"];\n",
            "    d.writeConfig(\"InputPath\", {input});\n",
            "    d.writeConfig(\"CellWidth\", {cw});\n",
            "    d.writeConfig(\"CellHeight\", {ch});\n",
            "    d.writeConfig(\"UseCustomCellSize\", {use_custom});\n",
            "    d.writeConfig(\"ColorMode\", {mode});\n",
            "    d.writeConfig(\"SymbolStyle\", {symbol_style});\n",
            "    d.writeConfig(\"Contrast\", {contrast:.3});\n",
            "    d.writeConfig(\"Scanlines\", {scanlines:.3});\n",
            "    d.writeConfig(\"DarkFloor\", {dark_floor:.3});\n",
            "    d.writeConfig(\"EdgeThreshold\", {edge_threshold:.3});\n",
            "    d.writeConfig(\"BgBlend\", {bg_blend:.3});\n",
            "    d.writeConfig(\"Charset\", {charset});\n",
            "    d.writeConfig(\"TransitionType\", {transition});\n",
            "    d.writeConfig(\"TransitionDurationMs\", {transition_ms});\n",
            "    d.writeConfig(\"TransitionPosterPath\", {poster});\n",
            "    d.writeConfig(\"TransitionNonce\", {nonce});\n",
            "    d.writeConfig(\"PauseWhenCovered\", {pause_covered});\n",
            "    d.writeConfig(\"AutoEcoOnBattery\", {auto_eco});\n",
            "    d.writeConfig(\"ManualPaused\", {manual_paused});\n",
            "    d.writeConfig(\"PerformanceMode\", {perf_mode});\n",
            "    d.writeConfig(\"VideoFpsCap\", {fps_cap});\n",
            "    d.reloadConfig();\n",
            "}}"
        ),
        input = input_json,
        cw = cfg.cell_size.width,
        ch = cfg.cell_size.height,
        use_custom = use_custom_cell,
        mode = color_mode_int,
        symbol_style = symbol_style_json,
        contrast = cfg.contrast,
        scanlines = cfg.scanline_strength,
        dark_floor = cfg.dark_floor,
        edge_threshold = cfg.edge_threshold,
        bg_blend = cfg.effective_bg_blend(),
        charset = charset_json,
        transition = transition_json,
        transition_ms = item.transition_duration_ms,
        poster = poster_json,
        nonce = nonce,
        pause_covered = mgr.store.pause_when_covered,
        auto_eco = mgr.store.auto_eco_on_battery,
        manual_paused = mgr.store.manual_paused,
        perf_mode = perf_json,
        fps_cap = fps_cap,
    )
}

#[cfg(target_os = "linux")]
fn apply_kde_plasma(
    mgr: &LibraryManager,
    item: &LibraryItem,
    resolved_transition: TransitionType,
    nonce: u64,
) -> Result<(), ApplyError> {
    let script = build_plasma_evaluate_script(mgr, item, resolved_transition, nonce);
    run_plasma_evaluate_script(&script)
}

#[cfg(target_os = "linux")]
fn run_plasma_evaluate_script(script: &str) -> Result<(), ApplyError> {
    let qdbus_bins = [
        "qdbus6",
        "/usr/lib/qt6/bin/qdbus",
        "qdbus-qt6",
        "qdbus",
    ];
    let mut errors = Vec::new();
    for bin in qdbus_bins {
        match Command::new(bin)
            .args([
                "org.kde.plasmashell",
                "/PlasmaShell",
                "org.kde.PlasmaShell.evaluateScript",
                script,
            ])
            .output()
        {
            Ok(out) if out.status.success() => return Ok(()),
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let detail = if !stderr.is_empty() { stderr } else { stdout };
                errors.push(format!("{bin} exited {}: {detail}", out.status));
            }
            Err(err) => {
                errors.push(format!("{bin} failed: {err}"));
            }
        }
    }

    match Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.kde.plasmashell",
            "--object-path",
            "/PlasmaShell",
            "--method",
            "org.kde.PlasmaShell.evaluateScript",
            script,
        ])
        .output()
    {
        Ok(out) if out.status.success() => return Ok(()),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            errors.push(format!("gdbus exited {}: {detail}", out.status));
        }
        Err(err) => {
            errors.push(format!("gdbus failed: {err}"));
        }
    }

    Err(ApplyError::PlasmaDbus(errors.join("; ")))
}

pub fn build_daemon_args(
    mgr: &LibraryManager,
    item: &LibraryItem,
    resolved_transition: TransitionType,
) -> Vec<std::ffi::OsString> {
    let cfg = item.effective_render_config(mgr.shader_path().to_path_buf());
    let mode_arg = match item.style {
        StylePreset::Mono => "mono",
        _ => match cfg.color_mode {
            ColorMode::Truecolor => "truecolor",
            ColorMode::Matrix => "matrix",
            ColorMode::Amber => "amber",
        },
    };
    let target_fps = mgr.store.performance_mode.target_fps();

    let mut args: Vec<std::ffi::OsString> = vec![
        "--input".into(),
        item.source_path.as_os_str().to_os_string(),
        "--layer".into(),
        "background".into(),
        "--gpu".into(),
        mgr.store.gpu_backend.cli_arg().into(),
        "--fps".into(),
        target_fps.to_string().into(),
        "--cell-size".into(),
        cfg.cell_size.to_string().into(),
        "--mode".into(),
        mode_arg.into(),
        "--symbol-style".into(),
        item.symbol_style.slug().into(),
        "--contrast".into(),
        format!("{:.3}", cfg.contrast).into(),
        "--dark-floor".into(),
        format!("{:.3}", cfg.dark_floor).into(),
        "--edge-threshold".into(),
        format!("{:.3}", cfg.edge_threshold).into(),
        "--bg-blend".into(),
        format!("{:.3}", cfg.effective_bg_blend()).into(),
        "--scanlines".into(),
        format!("{:.3}", cfg.scanline_strength).into(),
        "--transition".into(),
        resolved_transition.slug().into(),
        "--transition-ms".into(),
        item.transition_duration_ms.to_string().into(),
        "--charset".into(),
        cfg.charset.into(),
        "--shader".into(),
        mgr.shader_path().as_os_str().to_os_string(),
        "--performance-mode".into(),
        mgr.store.performance_mode.slug().into(),
    ];
    if cfg.custom_cell_size {
        args.push("--cell-width".into());
        args.push(cfg.cell_size.width.to_string().into());
        args.push("--cell-height".into());
        args.push(cfg.cell_size.height.to_string().into());
        args.push("--custom-cell-size".into());
    }
    if mgr.store.performance_mode == PerformanceMode::Eco {
        args.push("--no-edges".into());
    }
    if mgr.store.pause_when_covered {
        args.push("--pause-when-covered".into());
    }
    if !mgr.store.auto_eco_on_battery {
        args.push("--no-auto-eco".into());
    }
    args
}

pub fn find_ascii_wall_binary() -> PathBuf {
    let bin_name = if cfg!(target_os = "windows") {
        "ascii-wall.exe"
    } else {
        "ascii-wall"
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(bin_name);
            if sibling.exists() {
                return sibling;
            }
        }
    }
    let rel_release = Path::new("target/release").join(bin_name);
    if rel_release.exists() {
        return rel_release;
    }
    PathBuf::from(bin_name)
}

fn terminate_previous_daemon(pid_file: &Path) {
    let saved_pid = fs::read_to_string(pid_file)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok());

    #[cfg(target_os = "windows")]
    {
        if let Some(pid) = saved_pid {
            let mut cmd = Command::new("taskkill");
            cmd.args(["/PID", &pid.to_string(), "/F"]);
            hide_console(&mut cmd);
            let _ = cmd.status();
        }
        let mut fallback = Command::new("taskkill");
        fallback.args(["/IM", "ascii-wall.exe", "/F"]);
        hide_console(&mut fallback);
        let _ = fallback.status();
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Some(pid) = saved_pid {
            let _ = Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status();
        }
        let _ = Command::new("pkill").args(["-x", "ascii-wall"]).status();
    }
}

#[cfg(target_os = "windows")]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(target_os = "windows"))]
fn hide_console(_cmd: &mut Command) {}

fn apply_standalone_daemon(
    mgr: &LibraryManager,
    item: &LibraryItem,
    resolved_transition: TransitionType,
) -> Result<(), ApplyError> {
    let pid_file = mgr.state_dir().join("daemon.pid");
    terminate_previous_daemon(&pid_file);

    let bin = find_ascii_wall_binary();
    let args = build_daemon_args(mgr, item, resolved_transition);
    let mut cmd = Command::new(&bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut cmd);

    let child = cmd
        .spawn()
        .map_err(|err| ApplyError::DaemonLaunch(format!("{}: {err}", bin.display())))?;

    fs::write(pid_file, child.id().to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{DetailPreset, GpuBackend, LibraryItem, MediaType, PlaylistConfig, PlaylistOrder, PlaylistSource};
    use core_render::{analyze_frame, RgbaFrame, SymbolStyle};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn plasma_script_escapes_and_includes_symbol_style_and_pause() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ascii_wall_apply_test_{}_{}",
            std::process::id(),
            nanos
        ));
        let mut mgr = LibraryManager::open_at(
            root.join("data"),
            root.join("state"),
            PathBuf::from("shaders/ascii.wgsl"),
        )
        .unwrap();

        let frame = RgbaFrame::new(8, 8, vec![128u8; 8 * 8 * 4]).unwrap();
        let auto = analyze_frame(&frame);
        let item = LibraryItem {
            id: "test".to_string(),
            title: "test".to_string(),
            media_type: MediaType::Image,
            source_path: PathBuf::from("/tmp/my wall's \"pic\".png"),
            style: StylePreset::Truecolor,
            symbol_style: SymbolStyle::BrailleDots,
            detail: DetailPreset::Micro,
            custom_cell_size: None,
            auto_params: auto,
            manual_overrides: None,
            thumb_ascii_path: root.join("a.png"),
            thumb_orig_path: root.join("o.png"),
            thumb_poster_path: Some(root.join("poster.jpg")),
            transition_type: TransitionType::AsciiCascade,
            transition_duration_ms: 1100,
            added_at: "2026-01-01T00:00:00Z".to_string(),
        };

        let script = build_plasma_evaluate_script(&mgr, &item, TransitionType::AsciiCascade, 7);
        assert!(script.contains("d.writeConfig(\"InputPath\", \"/tmp/my wall's \\\"pic\\\".png\");"));
        assert!(script.contains("d.writeConfig(\"SymbolStyle\", \"braille\");"));
        assert!(script.contains("d.writeConfig(\"UseCustomCellSize\", false);"));
        assert!(script.contains("d.writeConfig(\"ManualPaused\", false);"));
        assert!(script.contains("d.writeConfig(\"AutoEcoOnBattery\", true);"));
        assert_eq!(GpuBackend::Auto.cli_arg(), "auto");

        // Verify Custom Detail preserves exact clamped WxH without preset scaling.
        let mut custom_item = item.clone();
        custom_item.detail = DetailPreset::Custom;
        custom_item.custom_cell_size = Some(core_render::CellSize {
            width: 50,
            height: 1,
        });
        let custom_cfg = custom_item.effective_render_config(PathBuf::from("shaders/ascii.wgsl"));
        assert!(custom_cfg.custom_cell_size);
        assert_eq!(
            custom_cfg.effective_cell_size(),
            core_render::CellSize {
                width: 24,
                height: 2,
            }
        );
        let custom_script =
            build_plasma_evaluate_script(&mgr, &custom_item, TransitionType::AsciiCascade, 8);
        assert!(custom_script.contains("d.writeConfig(\"UseCustomCellSize\", true);"));
        assert!(custom_script.contains("d.writeConfig(\"CellWidth\", 24);"));
        assert!(custom_script.contains("d.writeConfig(\"CellHeight\", 2);"));
        let daemon_args = build_daemon_args(&mgr, &custom_item, TransitionType::AsciiCascade);
        assert!(daemon_args.iter().any(|a| a == "--custom-cell-size"));
        assert!(daemon_args.iter().any(|a| a == "--cell-width"));
        assert!(daemon_args.iter().any(|a| a == "--cell-height"));

        // Verify sequential & shuffle playlist selection.
        let mut item2 = item.clone();
        item2.id = "test2".to_string();
        item2.media_type = MediaType::Video;
        mgr.store.items = vec![item, item2];
        mgr.store.playlist = PlaylistConfig {
            enabled: true,
            source: PlaylistSource::AllLibrary,
            interval_secs: 300,
            order: PlaylistOrder::Sequential,
        };
        assert_eq!(
            mgr.pick_next_playlist_item(Some("test"), 1).as_deref(),
            Some("test2")
        );
        assert_eq!(
            mgr.pick_next_playlist_item(Some("test2"), 1).as_deref(),
            Some("test")
        );
        mgr.store.playlist.source = PlaylistSource::ImagesOnly;
        assert_eq!(mgr.pick_next_playlist_item(Some("test"), 1), None);
        mgr.store.playlist.source = PlaylistSource::AllLibrary;
        mgr.store.playlist.order = PlaylistOrder::Shuffle;
        assert_eq!(
            mgr.pick_next_playlist_item(Some("test"), 99).as_deref(),
            Some("test2")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn v022_json_deserializes_with_serde_defaults() {
        let legacy_json = r#"{
            "version": 1,
            "items": []
        }"#;
        let parsed: crate::types::LibraryStore = serde_json::from_str(legacy_json).unwrap();
        assert!(!parsed.playlist.enabled);
        assert_eq!(parsed.playlist.interval_secs, 900);
        assert!(!parsed.minimize_to_tray);
        assert!(!parsed.manual_paused);
        assert!(parsed.auto_eco_on_battery);
        assert!(parsed.check_for_updates);

        let removed_katakana: SymbolStyle = serde_json::from_str("\"katakana\"").unwrap();
        assert_eq!(removed_katakana, SymbolStyle::ClassicAscii);
        assert_eq!("katakana".parse::<SymbolStyle>().unwrap(), SymbolStyle::ClassicAscii);

        use crate::types::SymbolStyleDetailExt;
        assert_eq!(SymbolStyle::ClassicAscii.default_detail_preset(), DetailPreset::Micro);
        assert_eq!(SymbolStyle::BrailleDots.default_detail_preset(), DetailPreset::Fine);
        assert_eq!(SymbolStyle::PixelBlocks.default_detail_preset(), DetailPreset::Micro);
    }
}
