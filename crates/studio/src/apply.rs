use library::{LibraryItem, LibraryManager};

pub use library::{
    apply_next_wallpaper, set_manual_paused, sync_runtime_settings, ApplyError,
};

/// Applies `item_id` as the live desktop wallpaper and refreshes Windows startup registration if enabled.
pub fn apply_wallpaper(mgr: &mut LibraryManager, item_id: &str) -> Result<String, ApplyError> {
    let msg = library::apply_wallpaper(mgr, item_id)?;
    #[cfg(target_os = "windows")]
    if is_windows_startup_enabled() {
        if let Some(item) = mgr.store.items.iter().find(|i| i.id == item_id) {
            let _ = set_windows_startup(true, mgr, Some(item));
        }
    }
    Ok(msg)
}

#[cfg(target_os = "windows")]
pub fn is_windows_startup_enabled() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(key) = hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run") else {
        return false;
    };
    let val: Result<String, _> = key.get_value("AsciiWall");
    val.is_ok()
}

#[cfg(target_os = "windows")]
pub fn set_windows_startup(
    enabled: bool,
    mgr: &LibraryManager,
    item: Option<&LibraryItem>,
) -> Result<(), ApplyError> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run")?;
    if !enabled {
        let _ = key.delete_value("AsciiWall");
        return Ok(());
    }

    let Some(item) = item else {
        return Ok(());
    };
    let bin = library::apply::find_ascii_wall_binary();
    let args = library::build_daemon_args(mgr, item, item.transition_type.resolve_random(1));
    let mut parts = vec![quote_windows_arg(&bin.to_string_lossy())];
    for arg in args {
        parts.push(quote_windows_arg(&arg.to_string_lossy()));
    }
    key.set_value("AsciiWall", &parts.join(" "))?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn quote_windows_arg(s: &str) -> String {
    if !s.contains([' ', '\t', '"']) {
        return s.to_string();
    }
    let escaped = s.replace('"', "\\\"");
    format!("\"{escaped}\"")
}

#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
pub fn sync_windows_startup_on_apply(_mgr: &LibraryManager, _item: &LibraryItem) {}
