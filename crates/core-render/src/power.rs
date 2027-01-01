use std::path::Path;

/// Snapshot of system AC/battery and OS power-saver state.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct PowerState {
    /// True when the device has a system battery and is currently running unplugged / discharging.
    pub on_battery: bool,
    /// True when the OS power-saver / low-power profile is active.
    pub battery_saver: bool,
}

impl PowerState {
    /// Returns true if automatic Eco video freeze should engage.
    pub const fn is_eco_trigger(self) -> bool {
        self.on_battery || self.battery_saver
    }
}

/// Detects the current platform power state (battery/AC and power-saver profile).
pub fn detect_power_state() -> PowerState {
    #[cfg(target_os = "linux")]
    {
        detect_linux_power_state()
    }
    #[cfg(target_os = "windows")]
    {
        detect_windows_power_state()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        PowerState::default()
    }
}

#[cfg(target_os = "linux")]
fn detect_linux_power_state() -> PowerState {
    let mut state = detect_linux_sysfs(
        Path::new("/sys/class/power_supply"),
        Path::new("/sys/firmware/acpi/platform_profile"),
    );

    if !state.battery_saver && find_in_path("powerprofilesctl") {
        if let Ok(out) = std::process::Command::new("powerprofilesctl")
            .arg("get")
            .output()
        {
            if out.status.success() {
                let profile = String::from_utf8_lossy(&out.stdout);
                if profile.trim().eq_ignore_ascii_case("power-saver") {
                    state.battery_saver = true;
                }
            }
        }
    }

    if !state.on_battery && !has_linux_system_power_supply(Path::new("/sys/class/power_supply")) {
        if find_in_path("gdbus") {
            if let Ok(out) = std::process::Command::new("gdbus")
                .args([
                    "call",
                    "--system",
                    "--dest",
                    "org.freedesktop.UPower",
                    "--object-path",
                    "/org/freedesktop/UPower",
                    "--method",
                    "org.freedesktop.DBus.Properties.Get",
                    "org.freedesktop.UPower",
                    "OnBattery",
                ])
                .output()
            {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout);
                    if text.contains("true") {
                        state.on_battery = true;
                    }
                }
            }
        }
    }

    state
}

#[cfg(target_os = "linux")]
fn find_in_path(binary: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| {
        let candidate = dir.join(binary);
        candidate.is_file()
    })
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn has_linux_system_power_supply(power_supply_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(power_supply_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let kind = read_trimmed(&p.join("type")).unwrap_or_default();
        let scope = read_trimmed(&p.join("scope")).unwrap_or_default();
        if kind.eq_ignore_ascii_case("Battery") && !scope.eq_ignore_ascii_case("Device") {
            return true;
        }
    }
    false
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn detect_linux_sysfs(power_supply_dir: &Path, acpi_profile_path: &Path) -> PowerState {
    let mut has_system_battery = false;
    let mut any_battery_discharging = false;
    let mut any_mains_online = false;
    let mut saw_mains = false;

    if let Ok(entries) = std::fs::read_dir(power_supply_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let kind = read_trimmed(&p.join("type")).unwrap_or_default();
            let scope = read_trimmed(&p.join("scope")).unwrap_or_default();

            if kind.eq_ignore_ascii_case("Mains") {
                saw_mains = true;
                if read_trimmed(&p.join("online")).as_deref() == Some("1") {
                    any_mains_online = true;
                }
            } else if kind.eq_ignore_ascii_case("Battery")
                && !scope.eq_ignore_ascii_case("Device")
            {
                has_system_battery = true;
                if let Some(status) = read_trimmed(&p.join("status")) {
                    if status.eq_ignore_ascii_case("Discharging") {
                        any_battery_discharging = true;
                    }
                }
            }
        }
    }

    let on_battery = has_system_battery && (any_battery_discharging || (saw_mains && !any_mains_online));
    let battery_saver = read_trimmed(acpi_profile_path)
        .is_some_and(|prof| prof.eq_ignore_ascii_case("low-power"));

    PowerState {
        on_battery,
        battery_saver,
    }
}

fn read_trimmed(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(target_os = "windows")]
fn detect_windows_power_state() -> PowerState {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
    }

    let mut status = SystemPowerStatus {
        ac_line_status: 255,
        battery_flag: 255,
        battery_life_percent: 255,
        system_status_flag: 0,
        battery_life_time: u32::MAX,
        battery_full_life_time: u32::MAX,
    };

    // SAFETY: `status` is a properly aligned stack-allocated `SYSTEM_POWER_STATUS` struct
    // matching the Win32 ABI, and `GetSystemPowerStatus` writes only to that struct.
    let ok = unsafe { GetSystemPowerStatus(&mut status) };
    if ok == 0 {
        return PowerState::default();
    }

    let has_battery = (status.battery_flag & 128) == 0 && status.battery_flag != 255;
    let on_battery = has_battery && status.ac_line_status == 0;
    let battery_saver = (status.system_status_flag & 1) != 0;

    PowerState {
        on_battery,
        battery_saver,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "ascii_wall_power_test_{}_{}_{}",
            std::process::id(),
            nanos,
            name
        ))
    }

    #[test]
    fn sysfs_ignores_peripheral_device_battery_on_desktop() {
        let root = temp_dir("desktop");
        let ps = root.join("power_supply");
        let mouse = ps.join("hidpp_battery_0");
        fs::create_dir_all(&mouse).unwrap();
        fs::write(mouse.join("type"), "Battery\n").unwrap();
        fs::write(mouse.join("scope"), "Device\n").unwrap();
        fs::write(mouse.join("status"), "Discharging\n").unwrap();

        let state = detect_linux_sysfs(&ps, &root.join("platform_profile"));
        assert!(!state.on_battery);
        assert!(!state.battery_saver);
        assert!(!state.is_eco_trigger());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sysfs_detects_unplugged_laptop_and_low_power_profile() {
        let root = temp_dir("laptop");
        let ps = root.join("power_supply");
        let ac = ps.join("AC0");
        let bat = ps.join("BAT0");
        fs::create_dir_all(&ac).unwrap();
        fs::create_dir_all(&bat).unwrap();
        fs::write(ac.join("type"), "Mains\n").unwrap();
        fs::write(ac.join("online"), "0\n").unwrap();
        fs::write(bat.join("type"), "Battery\n").unwrap();
        fs::write(bat.join("scope"), "System\n").unwrap();
        fs::write(bat.join("status"), "Discharging\n").unwrap();

        let prof = root.join("platform_profile");
        fs::write(&prof, "low-power\n").unwrap();

        let state = detect_linux_sysfs(&ps, &prof);
        assert!(state.on_battery);
        assert!(state.battery_saver);
        assert!(state.is_eco_trigger());

        // Plugging AC back in clears on_battery.
        fs::write(ac.join("online"), "1\n").unwrap();
        fs::write(bat.join("status"), "Charging\n").unwrap();
        fs::write(&prof, "balanced\n").unwrap();
        let plugged = detect_linux_sysfs(&ps, &prof);
        assert!(!plugged.on_battery);
        assert!(!plugged.battery_saver);
        assert!(!plugged.is_eco_trigger());

        let _ = fs::remove_dir_all(&root);
    }
}
