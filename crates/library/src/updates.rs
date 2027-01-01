use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::community::fetch_bytes_with_allowlist;

pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/mage-ayuxh11/ascii-wall/releases/latest";
pub const RELEASE_URL_PREFIX: &str =
    "https://github.com/mage-ayuxh11/ascii-wall/releases/";
pub const UPDATE_CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

const UPDATE_ALLOWED_HOSTS: &[&str] = &["api.github.com"];
const MAX_RELEASE_JSON_BYTES: usize = 256 * 1024;
const UPDATE_TIMEOUT_SECS: u64 = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub tag: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateCheckCache {
    #[serde(default)]
    pub last_checked_unix: u64,
    #[serde(default)]
    pub latest_tag: Option<String>,
    #[serde(default)]
    pub release_url: Option<String>,
    #[serde(default)]
    pub dismissed_tag: Option<String>,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct SemverCore {
    major: u64,
    minor: u64,
    patch: u64,
    is_prerelease: bool,
}

/// Verifies a release URL strictly begins with `https://github.com/mage-ayuxh11/ascii-wall/releases/`.
pub fn validate_release_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with(RELEASE_URL_PREFIX)
        && !trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Compares `candidate_tag` (e.g. `"v0.3.1"`) against `current_version` (e.g. `"0.3.0"`).
pub fn is_newer_version(candidate_tag: &str, current_version: &str) -> bool {
    let Some(cand) = parse_semver(candidate_tag) else {
        return false;
    };
    let Some(curr) = parse_semver(current_version) else {
        return false;
    };

    match (cand.major, cand.minor, cand.patch).cmp(&(curr.major, curr.minor, curr.patch)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => !cand.is_prerelease && curr.is_prerelease,
    }
}

fn parse_semver(raw: &str) -> Option<SemverCore> {
    let trimmed = raw.trim();
    let no_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let no_build = no_v.split('+').next()?;
    let (core, is_prerelease) = match no_build.split_once('-') {
        Some((c, pre)) => (c, !pre.is_empty()),
        None => (no_build, false),
    };

    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }

    Some(SemverCore {
        major,
        minor,
        patch,
        is_prerelease,
    })
}

fn cache_file_path(state_dir: &Path) -> PathBuf {
    state_dir.join("update_check.json")
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn load_update_cache(state_dir: &Path) -> UpdateCheckCache {
    fs::read(cache_file_path(state_dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_update_cache(state_dir: &Path, cache: &UpdateCheckCache) -> Result<(), std::io::Error> {
    fs::create_dir_all(state_dir)?;
    let path = cache_file_path(state_dir);
    let tmp = path.with_extension("json.tmp");
    let payload = serde_json::to_vec_pretty(cache).map_err(std::io::Error::other)?;
    fs::write(&tmp, payload)?;
    fs::rename(tmp, path)?;
    Ok(())
}

/// Returns true if more than 24 hours have elapsed since the last update check.
pub fn needs_daily_update_check(state_dir: &Path) -> bool {
    let cache = load_update_cache(state_dir);
    let now = now_unix_secs();
    now.saturating_sub(cache.last_checked_unix) >= UPDATE_CHECK_INTERVAL_SECS
}

/// Returns a cached available update if newer than `current_version` and not dismissed.
pub fn cached_available_update(state_dir: &Path, current_version: &str) -> Option<AvailableUpdate> {
    let cache = load_update_cache(state_dir);
    update_from_cache(&cache, current_version)
}

fn update_from_cache(cache: &UpdateCheckCache, current_version: &str) -> Option<AvailableUpdate> {
    let tag = cache.latest_tag.as_ref()?;
    if cache.dismissed_tag.as_deref() == Some(tag.as_str()) {
        return None;
    }
    if !is_newer_version(tag, current_version) {
        return None;
    }
    let url = cache.release_url.as_ref().filter(|u| validate_release_url(u))?;
    Some(AvailableUpdate {
        tag: normalize_display_tag(tag),
        url: url.clone(),
    })
}

fn normalize_display_tag(tag: &str) -> String {
    let t = tag.trim();
    if t.starts_with('v') || t.starts_with('V') {
        format!("v{}", &t[1..])
    } else {
        format!("v{t}")
    }
}

/// Persists dismissal for `tag` so the top-bar badge stays hidden for that release.
pub fn dismiss_update_tag(state_dir: &Path, tag: &str) {
    let mut cache = load_update_cache(state_dir);
    let target = cache
        .latest_tag
        .clone()
        .filter(|latest| normalize_display_tag(latest) == normalize_display_tag(tag))
        .unwrap_or_else(|| tag.to_string());
    cache.dismissed_tag = Some(target);
    let _ = save_update_cache(state_dir, &cache);
}

/// Queries GitHub's latest release endpoint via `api.github.com` only and updates the 24h cache.
pub fn check_for_updates_now(
    state_dir: &Path,
    current_version: &str,
    clear_dismissed: bool,
) -> Result<Option<AvailableUpdate>, String> {
    let bytes = fetch_bytes_with_allowlist(
        LATEST_RELEASE_API_URL,
        UPDATE_ALLOWED_HOSTS,
        MAX_RELEASE_JSON_BYTES,
        UPDATE_TIMEOUT_SECS,
        true,
        None,
    )
    .map_err(|e| e.to_string())?;

    let release: GitHubRelease =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid release JSON: {e}"))?;

    let mut cache = load_update_cache(state_dir);
    cache.last_checked_unix = now_unix_secs();

    if !release.draft && !release.prerelease && validate_release_url(&release.html_url) {
        let same_tag = cache
            .latest_tag
            .as_deref()
            .is_some_and(|prev| prev == release.tag_name);
        cache.latest_tag = Some(release.tag_name);
        cache.release_url = Some(release.html_url);
        if clear_dismissed || !same_tag {
            cache.dismissed_tag = None;
        }
    }

    let _ = save_update_cache(state_dir, &cache);
    Ok(update_from_cache(&cache, current_version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_accurately() {
        assert!(is_newer_version("v0.3.1", "0.3.0"));
        assert!(is_newer_version("0.4.0", "0.3.9"));
        assert!(is_newer_version("v1.0.0", "0.99.99"));
        assert!(is_newer_version("v0.3.0", "0.3.0-rc.1"));

        assert!(!is_newer_version("v0.3.0", "0.3.0"));
        assert!(!is_newer_version("v0.2.2", "0.3.0"));
        assert!(!is_newer_version("v0.3.0-beta.1", "0.3.0"));
        assert!(!is_newer_version("invalid-tag", "0.3.0"));
    }

    #[test]
    fn validates_release_url_prefix_strictly() {
        assert!(validate_release_url(
            "https://github.com/mage-ayuxh11/ascii-wall/releases/tag/v0.3.0"
        ));
        assert!(!validate_release_url(
            "https://github.com/other/repo/releases/tag/v0.3.0"
        ));
        assert!(!validate_release_url(
            "http://github.com/mage-ayuxh11/ascii-wall/releases/tag/v0.3.0"
        ));
        assert!(!validate_release_url(
            "https://github.com/mage-ayuxh11/ascii-wall/issues/1"
        ));
    }

    #[test]
    fn caches_and_dismisses_updates_persistently() {
        let state_dir = std::env::temp_dir().join(format!(
            "ascii_wall_update_cache_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&state_dir);

        assert!(needs_daily_update_check(&state_dir));
        let cache = UpdateCheckCache {
            last_checked_unix: now_unix_secs(),
            latest_tag: Some("v99.0.0".to_string()),
            release_url: Some(
                "https://github.com/mage-ayuxh11/ascii-wall/releases/tag/v99.0.0".to_string(),
            ),
            dismissed_tag: None,
        };
        save_update_cache(&state_dir, &cache).unwrap();

        assert!(!needs_daily_update_check(&state_dir));
        let avail = cached_available_update(&state_dir, "0.2.2").unwrap();
        assert_eq!(avail.tag, "v99.0.0");

        dismiss_update_tag(&state_dir, "v99.0.0");
        assert!(cached_available_update(&state_dir, "0.2.2").is_none());

        let _ = fs::remove_dir_all(&state_dir);
    }
}
