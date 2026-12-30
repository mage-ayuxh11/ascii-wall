use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use core_render::{ColorMode, StylePreset};
use library::{LibraryError, LibraryItem, LibraryManager};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ApplyError {
    #[error("library error: {0}")]
    Library(#[from] LibraryError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("failed to apply KDE Plasma wallpaper via D-Bus: {0}")]
    PlasmaDbus(String),

    #[error("failed to launch ascii-wall daemon: {0}")]
    DaemonLaunch(String),
}

/// Applies `item` as the live desktop wallpaper (KDE Plasma 6 via D-Bus, or standalone
/// `ascii-wall` Wayland `Layer::Background` daemon on Niri/Hyprland) and writes `active.json`.
pub fn apply_wallpaper(mgr: &LibraryManager, item: &LibraryItem) -> Result<String, ApplyError> {
    mgr.save_active_state(item)?;

    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if desktop.to_ascii_uppercase().contains("KDE") {
        apply_kde_plasma(mgr, item)?;
        Ok("Applied to KDE Plasma (local.ascii.wall)".to_string())
    } else {
        apply_standalone_daemon(mgr, item)?;
        Ok(format!(
            "Applied via ascii-wall Layer::Background (--gpu {})",
            mgr.store.gpu_backend.cli_arg()
        ))
    }
}

/// Builds the KDE Plasma `evaluateScript` JS payload with properly JSON-escaped string literals.
pub fn build_plasma_evaluate_script(mgr: &LibraryManager, item: &LibraryItem) -> String {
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
            "    d.writeConfig(\"ColorMode\", {mode});\n",
            "    d.writeConfig(\"Contrast\", {contrast:.3});\n",
            "    d.writeConfig(\"Scanlines\", {scanlines:.3});\n",
            "    d.writeConfig(\"DarkFloor\", {dark_floor:.3});\n",
            "    d.writeConfig(\"EdgeThreshold\", {edge_threshold:.3});\n",
            "    d.writeConfig(\"BgBlend\", {bg_blend:.3});\n",
            "    d.writeConfig(\"Charset\", {charset});\n",
            "    d.reloadConfig();\n",
            "}}"
        ),
        input = input_json,
        cw = cfg.cell_size.width,
        ch = cfg.cell_size.height,
        mode = color_mode_int,
        contrast = cfg.contrast,
        scanlines = cfg.scanline_strength,
        dark_floor = cfg.dark_floor,
        edge_threshold = cfg.edge_threshold,
        bg_blend = cfg.effective_bg_blend(),
        charset = charset_json,
    )
}

fn apply_kde_plasma(mgr: &LibraryManager, item: &LibraryItem) -> Result<(), ApplyError> {
    let script = build_plasma_evaluate_script(mgr, item);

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
                &script,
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
            &script,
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

fn apply_standalone_daemon(mgr: &LibraryManager, item: &LibraryItem) -> Result<(), ApplyError> {
    let pid_file = mgr.state_dir().join("daemon.pid");
    if let Ok(pid_str) = fs::read_to_string(&pid_file) {
        if let Ok(pid) = pid_str.trim().parse::<u32>() {
            let _ = Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status();
        }
    }
    let _ = Command::new("pkill").args(["-x", "ascii-wall"]).status();

    let cfg = item.effective_render_config(mgr.shader_path().to_path_buf());
    let mode_arg = match item.style {
        StylePreset::Mono => "mono",
        _ => match cfg.color_mode {
            ColorMode::Truecolor => "truecolor",
            ColorMode::Matrix => "matrix",
            ColorMode::Amber => "amber",
        },
    };

    let bin = find_ascii_wall_binary()?;
    let child = Command::new(&bin)
        .arg("--input")
        .arg(&item.source_path)
        .args([
            "--layer",
            "background",
            "--gpu",
            mgr.store.gpu_backend.cli_arg(),
            "--cell-size",
            &cfg.cell_size.to_string(),
            "--mode",
            mode_arg,
            "--contrast",
            &format!("{:.3}", cfg.contrast),
            "--dark-floor",
            &format!("{:.3}", cfg.dark_floor),
            "--edge-threshold",
            &format!("{:.3}", cfg.edge_threshold),
            "--bg-blend",
            &format!("{:.3}", cfg.effective_bg_blend()),
            "--scanlines",
            &format!("{:.3}", cfg.scanline_strength),
            "--charset",
            &cfg.charset,
            "--shader",
        ])
        .arg(mgr.shader_path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| ApplyError::DaemonLaunch(format!("{}: {err}", bin.display())))?;

    fs::write(pid_file, child.id().to_string())?;
    Ok(())
}

fn find_ascii_wall_binary() -> Result<PathBuf, ApplyError> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("ascii-wall");
            if sibling.exists() {
                return Ok(sibling);
            }
        }
    }
    let rel_release = Path::new("target/release/ascii-wall");
    if rel_release.exists() {
        return Ok(rel_release.to_path_buf());
    }
    Ok(PathBuf::from("ascii-wall"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_render::{analyze_frame, RgbaFrame};
    use library::{DetailPreset, GpuBackend, LibraryItem, MediaType};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn plasma_script_escapes_single_quotes_without_double_quoting() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ascii_wall_apply_test_{}_{}",
            std::process::id(),
            nanos
        ));
        let mgr = LibraryManager::open_at(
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
            detail: DetailPreset::Micro,
            custom_cell_size: None,
            auto_params: auto,
            manual_overrides: None,
            thumb_ascii_path: root.join("a.png"),
            thumb_orig_path: root.join("o.png"),
            added_at: "2026-01-01T00:00:00Z".to_string(),
        };

        let script = build_plasma_evaluate_script(&mgr, &item);
        assert!(script.contains("d.writeConfig(\"InputPath\", \"/tmp/my wall's \\\"pic\\\".png\");"));
        assert!(script.contains("d.writeConfig(\"Charset\", \" .',:;clodxkO0KXN%@\");"));
        assert!(!script.contains("\"\"/tmp"));
        assert_eq!(GpuBackend::Auto.cli_arg(), "auto");

        let _ = std::fs::remove_dir_all(&root);
    }
}
