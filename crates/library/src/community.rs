use std::collections::BTreeSet;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageReader};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::store::cover_crop_rgba;
use crate::types::MediaType;
use crate::video_cli::extract_frame_at;

pub const LIVE_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/mage-ayuxh11/ascii-wall/main/community-packs.json";
pub const SUBMIT_ISSUE_BASE_URL: &str =
    "https://github.com/mage-ayuxh11/ascii-wall/issues/new";
pub const BUNDLED_MANIFEST_JSON: &str = include_str!("../../../community-packs.json");

const ALLOWED_HTTPS_HOSTS: &[&str] = &[
    "raw.githubusercontent.com",
    "api.github.com",
    "github.com",
];

const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const MAX_TREE_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 30 * 1024 * 1024;
const MAX_VIDEO_BYTES: usize = 150 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 67_108_864;
const MAX_REDIRECT_HOPS: usize = 3;
const COMMUNITY_THUMB_W: u32 = 320;
const COMMUNITY_THUMB_H: u32 = 180;
const VIDEO_PREFIX_BYTES: usize = 1_572_864;
const VIDEO_FALLBACK_MAX_BYTES: usize = 25 * 1024 * 1024;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Error)]
pub enum CommunityError {
    #[error("network request failed: {0}")]
    Http(String),

    #[error("blocked untrusted or non-HTTPS URL '{0}'")]
    UntrustedUrl(String),

    #[error("invalid GitHub repository URL '{0}' (expected https://github.com/owner/repo)")]
    InvalidRepoUrl(String),

    #[error("unsafe or invalid cache path '{0}'")]
    UnsafePath(String),

    #[error("download exceeded size limit ({limit_mb} MB)")]
    SizeLimitExceeded { limit_mb: usize },

    #[error("downloaded file failed media validation: {0}")]
    InvalidMedia(String),

    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommunityPack {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub repo: String,
    pub branch: String,
    #[serde(default)]
    pub root_path: String,
    #[serde(default)]
    pub description: String,
    pub credit: String,
    pub repo_url: String,
    #[serde(default)]
    pub official: bool,
    #[serde(default)]
    pub user_added: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommunityManifest {
    pub schema_version: u32,
    pub packs: Vec<CommunityPack>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommunityWallpaper {
    pub pack_id: String,
    pub name: String,
    pub category: String,
    pub repo_path: String,
    pub rel_path: String,
    pub media_type: MediaType,
    pub size_bytes: u64,
    pub raw_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedTreeDocument {
    pack_id: String,
    branch: String,
    root_path: String,
    items: Vec<CommunityWallpaper>,
}

#[derive(Deserialize)]
struct GitHubRepoMeta {
    name: String,
    owner: GitHubOwner,
    default_branch: String,
    description: Option<String>,
    html_url: String,
    private: bool,
}

#[derive(Deserialize)]
struct GitHubOwner {
    login: String,
}

#[derive(Deserialize)]
struct GitHubTreeResponse {
    tree: Vec<GitHubTreeNode>,
}

#[derive(Deserialize)]
struct GitHubTreeNode {
    path: String,
    #[serde(rename = "type")]
    node_type: String,
    #[serde(default)]
    size: Option<u64>,
}

/// Validates that `url` uses HTTPS and targets one of `allowed_hosts`.
pub(crate) fn validate_https_url_with_hosts(
    url: &str,
    allowed_hosts: &[&str],
) -> Result<String, CommunityError> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(CommunityError::UntrustedUrl(url.to_string()));
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err(CommunityError::UntrustedUrl(url.to_string()));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains(':') {
        return Err(CommunityError::UntrustedUrl(url.to_string()));
    }
    let host_lower = authority.to_ascii_lowercase();
    if !allowed_hosts.contains(&host_lower.as_str()) {
        return Err(CommunityError::UntrustedUrl(url.to_string()));
    }
    Ok(trimmed.to_string())
}

/// Validates that `url` uses HTTPS and targets one of the allowlisted GitHub hosts.
pub fn validate_https_allowed_url(url: &str) -> Result<String, CommunityError> {
    validate_https_url_with_hosts(url, ALLOWED_HTTPS_HOSTS)
}

/// Verifies an external browser URL starts strictly with `https://github.com/`.
pub fn validate_github_web_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://github.com/")
        && !trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Parses `https://github.com/owner/repo` (or `github.com/owner/repo`) into `(owner, repo)`.
pub fn parse_github_repo_url(input: &str) -> Result<(String, String), CommunityError> {
    let trimmed = input.trim().trim_end_matches('/');
    let stripped = if let Some(rest) = trimmed.strip_prefix("https://github.com/") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("github.com/") {
        rest
    } else {
        return Err(CommunityError::InvalidRepoUrl(input.to_string()));
    };

    let clean = stripped.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        return Err(CommunityError::InvalidRepoUrl(input.to_string()));
    }
    let owner = parts[0];
    let repo = parts[1].strip_suffix(".git").unwrap_or(parts[1]);

    if !is_valid_github_slug(owner) || !is_valid_github_slug(repo) {
        return Err(CommunityError::InvalidRepoUrl(input.to_string()));
    }

    Ok((owner.to_string(), repo.to_string()))
}

fn is_valid_github_slug(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Builds a pre-filled GitHub issue URL on `mage-ayuxh11/ascii-wall` for sharing a pack.
pub fn build_share_issue_url(pack: &CommunityPack) -> String {
    let enc = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
    let title = format!("[Community Pack] {}", pack.name);
    format!(
        "{SUBMIT_ISSUE_BASE_URL}?template=submit-wallpaper-pack.yml&title={}&repo_url={}&pack_name={}&root_path={}&description={}",
        enc(&title),
        enc(&pack.repo_url),
        enc(&pack.name),
        enc(&pack.root_path),
        enc(&pack.description),
    )
}

pub fn community_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("community")
}

pub fn community_cache_root(data_dir: &Path) -> PathBuf {
    community_dir(data_dir).join("cache")
}

pub fn community_thumbs_root(data_dir: &Path) -> PathBuf {
    community_dir(data_dir).join("thumbs")
}

/// Returns the deterministic local cache path for a wallpaper while guaranteeing strict containment
/// inside `<data_dir>/community/cache/`.
pub fn safe_cached_wallpaper_path(
    data_dir: &Path,
    pack_id: &str,
    rel_path: &str,
) -> Result<PathBuf, CommunityError> {
    let clean_pack = sanitize_pack_id(pack_id)?;
    let safe_segments = sanitize_relative_media_path(rel_path)?;

    let cache_root = community_cache_root(data_dir);
    let mut full = cache_root.join(&clean_pack);
    for seg in safe_segments {
        full.push(seg);
    }

    if !full.starts_with(&cache_root) {
        return Err(CommunityError::UnsafePath(rel_path.to_string()));
    }
    Ok(full)
}

/// Returns the deterministic local thumbnail path (`~320x180` PNG) while guaranteeing strict
/// containment inside `<data_dir>/community/thumbs/`.
pub fn safe_community_thumb_path(
    data_dir: &Path,
    pack_id: &str,
    rel_path: &str,
) -> Result<PathBuf, CommunityError> {
    let clean_pack = sanitize_pack_id(pack_id)?;
    let mut safe_segments = sanitize_relative_media_path(rel_path)?;
    if let Some(last) = safe_segments.last_mut() {
        *last = format!("{last}.thumb.png");
    }

    let thumbs_root = community_thumbs_root(data_dir);
    let mut full = thumbs_root.join(&clean_pack);
    for seg in safe_segments {
        full.push(seg);
    }

    if !full.starts_with(&thumbs_root) {
        return Err(CommunityError::UnsafePath(rel_path.to_string()));
    }
    Ok(full)
}

fn sanitize_pack_id(pack_id: &str) -> Result<String, CommunityError> {
    let cleaned: String = pack_id
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('-').to_string();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." || is_windows_reserved(&cleaned) {
        return Err(CommunityError::UnsafePath(pack_id.to_string()));
    }
    Ok(cleaned)
}

fn sanitize_relative_media_path(rel: &str) -> Result<Vec<String>, CommunityError> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.starts_with('\\')
        || rel.contains('\\')
        || rel.contains(':')
        || rel.contains('\0')
    {
        return Err(CommunityError::UnsafePath(rel.to_string()));
    }

    let mut segments = Vec::new();
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || is_windows_reserved(seg) {
            return Err(CommunityError::UnsafePath(rel.to_string()));
        }
        if seg.chars().any(|c| c.is_control()) {
            return Err(CommunityError::UnsafePath(rel.to_string()));
        }
        segments.push(seg.to_string());
    }

    if segments.is_empty() {
        return Err(CommunityError::UnsafePath(rel.to_string()));
    }

    let path = Path::new(rel);
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(CommunityError::UnsafePath(rel.to_string()));
    }

    Ok(segments)
}

fn is_windows_reserved(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Loads local cached + custom packs immediately without hitting the network.
pub fn load_offline_packs(data_dir: &Path) -> Vec<CommunityPack> {
    let manifest_cache = community_dir(data_dir).join("packs.json");
    let mut packs = fs::read(&manifest_cache)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<CommunityManifest>(&bytes).ok())
        .map(|m| m.packs)
        .unwrap_or_else(|| {
            serde_json::from_str::<CommunityManifest>(BUNDLED_MANIFEST_JSON)
                .map(|m| m.packs)
                .unwrap_or_default()
        });

    let custom = load_custom_packs(data_dir);
    merge_packs(&mut packs, custom);
    packs
}

/// Fetches the live `community-packs.json` from GitHub, caches it locally, and merges custom packs.
/// Falls back to the cached/bundled manifest when offline.
pub fn sync_manifest(data_dir: &Path) -> (Vec<CommunityPack>, Option<String>) {
    let mut warning = None;
    let mut packs = match fetch_bytes_limited(LIVE_MANIFEST_URL, MAX_MANIFEST_BYTES, 15, false) {
        Ok(bytes) => match serde_json::from_slice::<CommunityManifest>(&bytes) {
            Ok(manifest) => {
                let dir = community_dir(data_dir);
                if fs::create_dir_all(&dir).is_ok() {
                    let _ = atomic_write(&dir.join("packs.json"), &bytes);
                }
                manifest.packs
            }
            Err(err) => {
                warning = Some(format!("Invalid remote community manifest: {err}"));
                load_offline_packs(data_dir)
            }
        },
        Err(err) => {
            warning = Some(format!("Offline mode (using bundled/cached packs): {err}"));
            load_offline_packs(data_dir)
        }
    };

    merge_packs(&mut packs, load_custom_packs(data_dir));
    (packs, warning)
}

pub fn load_custom_packs(data_dir: &Path) -> Vec<CommunityPack> {
    let path = community_dir(data_dir).join("custom-packs.json");
    fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<CommunityPack>>(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_custom_packs(data_dir: &Path, packs: &[CommunityPack]) -> Result<(), CommunityError> {
    let dir = community_dir(data_dir);
    fs::create_dir_all(&dir)?;
    let custom_only: Vec<&CommunityPack> = packs.iter().filter(|p| p.user_added).collect();
    let bytes = serde_json::to_vec_pretty(&custom_only)?;
    atomic_write(&dir.join("custom-packs.json"), &bytes)?;
    Ok(())
}

/// Resolves a public `github.com/owner/repo` URL via the GitHub API and returns a `CommunityPack`
/// with automatic owner credit.
pub fn resolve_custom_github_repo(
    repo_url: &str,
    optional_root_path: &str,
) -> Result<CommunityPack, CommunityError> {
    let (owner_in, repo_in) = parse_github_repo_url(repo_url)?;
    let api_url = format!("https://api.github.com/repos/{owner_in}/{repo_in}");
    let bytes = fetch_bytes_limited(&api_url, MAX_MANIFEST_BYTES, 15, true)?;
    let meta: GitHubRepoMeta = serde_json::from_slice(&bytes)?;
    if meta.private {
        return Err(CommunityError::InvalidRepoUrl(
            "repository must be public".to_string(),
        ));
    }

    let owner = meta.owner.login;
    let repo = meta.name;
    let clean_root = optional_root_path.trim().trim_matches('/').to_string();
    if clean_root.contains("..") || clean_root.contains('\\') {
        return Err(CommunityError::UnsafePath(clean_root));
    }

    let raw_id = format!("{}-{}", owner.to_ascii_lowercase(), repo.to_ascii_lowercase());
    let id = sanitize_pack_id(&raw_id)?;
    let display_name = repo.replace(['-', '_'], " ");
    let description = meta
        .description
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| format!("Community repository {owner}/{repo}."));

    let html_url = if validate_github_web_url(&meta.html_url) {
        meta.html_url
    } else {
        format!("https://github.com/{owner}/{repo}")
    };

    Ok(CommunityPack {
        id,
        name: display_name,
        owner: owner.clone(),
        repo,
        branch: meta.default_branch,
        root_path: clean_root,
        description,
        credit: format!("Curated by {owner}"),
        repo_url: html_url,
        official: false,
        user_added: true,
    })
}

/// Loads a cached GitHub tree for `pack` if available on disk.
pub fn load_cached_pack_tree(data_dir: &Path, pack: &CommunityPack) -> Option<Vec<CommunityWallpaper>> {
    let id = sanitize_pack_id(&pack.id).ok()?;
    let cache_file = community_dir(data_dir).join("trees").join(format!("{id}.json"));
    let bytes = fs::read(cache_file).ok()?;
    let doc: CachedTreeDocument = serde_json::from_slice(&bytes).ok()?;
    if doc.branch == pack.branch && doc.root_path == pack.root_path {
        Some(doc.items)
    } else {
        None
    }
}

/// Fetches the wallpaper file list for `pack` via the GitHub Trees API (or falls back to cache
/// when `force_refresh` is false and cache exists).
pub fn fetch_pack_wallpapers(
    data_dir: &Path,
    pack: &CommunityPack,
    force_refresh: bool,
) -> Result<Vec<CommunityWallpaper>, CommunityError> {
    if !force_refresh {
        if let Some(cached) = load_cached_pack_tree(data_dir, pack) {
            return Ok(cached);
        }
    }

    let branch_enc = utf8_percent_encode(&pack.branch, NON_ALPHANUMERIC).to_string();
    let tree_url = format!(
        "https://api.github.com/repos/{}/{}/git/trees/{branch_enc}?recursive=1",
        pack.owner, pack.repo
    );

    match fetch_bytes_limited(&tree_url, MAX_TREE_BYTES, 20, true) {
        Ok(bytes) => {
            let parsed: GitHubTreeResponse = serde_json::from_slice(&bytes)?;
            let items = parse_tree_response(pack, parsed)?;
            let id = sanitize_pack_id(&pack.id)?;
            let trees_dir = community_dir(data_dir).join("trees");
            if fs::create_dir_all(&trees_dir).is_ok() {
                let doc = CachedTreeDocument {
                    pack_id: pack.id.clone(),
                    branch: pack.branch.clone(),
                    root_path: pack.root_path.clone(),
                    items: items.clone(),
                };
                if let Ok(payload) = serde_json::to_vec(&doc) {
                    let _ = atomic_write(&trees_dir.join(format!("{id}.json")), &payload);
                }
            }
            Ok(items)
        }
        Err(err) => {
            if let Some(cached) = load_cached_pack_tree(data_dir, pack) {
                Ok(cached)
            } else {
                Err(err)
            }
        }
    }
}

fn parse_tree_response(
    pack: &CommunityPack,
    resp: GitHubTreeResponse,
) -> Result<Vec<CommunityWallpaper>, CommunityError> {
    let clean_root = pack.root_path.trim().trim_matches('/');
    let prefix = if clean_root.is_empty() {
        String::new()
    } else {
        format!("{clean_root}/")
    };

    let mut out = Vec::new();
    for node in resp.tree {
        if node.node_type != "blob" {
            continue;
        }
        let rel_path = if prefix.is_empty() {
            node.path.as_str()
        } else if let Some(rest) = node.path.strip_prefix(&prefix) {
            rest
        } else {
            continue;
        };

        let Some(media_type) = detect_supported_media_ext(rel_path) else {
            continue;
        };

        if sanitize_relative_media_path(rel_path).is_err() {
            continue;
        }

        let rel_path_owned = rel_path.to_string();
        let category = match rel_path_owned.split_once('/') {
            Some((dir, _)) if !dir.trim().is_empty() => dir.trim().to_string(),
            _ => "Misc".to_string(),
        };

        let file_name = Path::new(&rel_path_owned)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("wallpaper")
            .to_string();

        let encoded_path = node
            .path
            .split('/')
            .map(|seg| utf8_percent_encode(seg, NON_ALPHANUMERIC).to_string())
            .collect::<Vec<_>>()
            .join("/");
        let encoded_branch = utf8_percent_encode(&pack.branch, NON_ALPHANUMERIC).to_string();
        let raw_url = format!(
            "https://raw.githubusercontent.com/{}/{}/{encoded_branch}/{encoded_path}",
            pack.owner, pack.repo
        );

        out.push(CommunityWallpaper {
            pack_id: pack.id.clone(),
            name: file_name,
            category,
            repo_path: node.path,
            rel_path: rel_path_owned,
            media_type,
            size_bytes: node.size.unwrap_or(0),
            raw_url,
        });
    }

    out.sort_by(|a, b| {
        a.category
            .to_ascii_lowercase()
            .cmp(&b.category.to_ascii_lowercase())
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    Ok(out)
}

pub fn extract_categories(items: &[CommunityWallpaper]) -> Vec<String> {
    let mut cats = BTreeSet::new();
    for item in items {
        cats.insert(item.category.clone());
    }
    cats.into_iter().collect()
}

/// Downloads a wallpaper on demand into `<data_dir>/community/cache/` (or returns existing cached
/// file if already downloaded and valid).
pub fn download_wallpaper_cached(
    data_dir: &Path,
    item: &CommunityWallpaper,
) -> Result<PathBuf, CommunityError> {
    let dest = safe_cached_wallpaper_path(data_dir, &item.pack_id, &item.rel_path)?;
    if dest.is_file() {
        if let Ok(existing) = fs::read(&dest) {
            if validate_media_bytes(&dest, item.media_type, &existing).is_ok() {
                return Ok(dest);
            }
        }
    }

    let max_bytes = match item.media_type {
        MediaType::Image => MAX_IMAGE_BYTES,
        MediaType::Video => MAX_VIDEO_BYTES,
    };
    let timeout_secs = match item.media_type {
        MediaType::Image => 45,
        MediaType::Video => 120,
    };

    let bytes = fetch_bytes_limited(&item.raw_url, max_bytes, timeout_secs, false)?;
    validate_media_bytes(&dest, item.media_type, &bytes)?;

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    atomic_write(&dest, &bytes)?;

    if item.media_type == MediaType::Video {
        let _ = ensure_cached_video_thumbnail(data_dir, item, &dest);
    }
    Ok(dest)
}

/// Lazily fetches a remote community image, validates magic bytes + safe dimensions, and saves a
/// `320x180` PNG thumbnail under `<data_dir>/community/thumbs/` without caching the full image.
pub fn fetch_or_create_image_thumbnail(
    data_dir: &Path,
    item: &CommunityWallpaper,
) -> Result<PathBuf, CommunityError> {
    if item.media_type != MediaType::Image {
        return Err(CommunityError::InvalidMedia(
            "expected image wallpaper for image thumbnail".to_string(),
        ));
    }

    let thumb_path = safe_community_thumb_path(data_dir, &item.pack_id, &item.rel_path)?;
    if thumb_path.is_file() {
        return Ok(thumb_path);
    }

    let cached_full = safe_cached_wallpaper_path(data_dir, &item.pack_id, &item.rel_path)?;
    let bytes = if cached_full.is_file() {
        fs::read(&cached_full)?
    } else {
        fetch_bytes_limited(&item.raw_url, MAX_IMAGE_BYTES, 30, false)?
    };

    validate_media_bytes(&cached_full, MediaType::Image, &bytes)?;
    let decoded = image::load_from_memory(&bytes)
        .map_err(|err| CommunityError::InvalidMedia(err.to_string()))?
        .to_rgba8();
    save_community_thumb_rgba(&decoded, &thumb_path)?;
    Ok(thumb_path)
}

/// Extracts and caches a `320x180` frame-0 PNG thumbnail from an already-cached local video.
pub fn ensure_cached_video_thumbnail(
    data_dir: &Path,
    item: &CommunityWallpaper,
    cached_video_path: &Path,
) -> Result<PathBuf, CommunityError> {
    let thumb_path = safe_community_thumb_path(data_dir, &item.pack_id, &item.rel_path)?;
    if thumb_path.is_file() {
        return Ok(thumb_path);
    }

    let frame = extract_frame_at(cached_video_path, 0.0)
        .map_err(|err| CommunityError::InvalidMedia(err.to_string()))?;
    let rgba = image::RgbaImage::from_raw(frame.width, frame.height, frame.data)
        .ok_or_else(|| CommunityError::InvalidMedia("invalid decoded video frame".to_string()))?;
    save_community_thumb_rgba(&rgba, &thumb_path)?;
    Ok(thumb_path)
}

/// Lazily extracts and caches a `320x180` frame-0 PNG thumbnail for a remote community video.
///
/// Tries a `1.5 MB` HTTP `Range` prefix first; if frame extraction fails (e.g. MP4 `moov` atom at
/// end of file) and the video is `<= 25 MB`, falls back to downloading into a temporary file,
/// extracting frame 0, and deleting the temporary file immediately.
pub fn fetch_or_create_video_thumbnail(
    data_dir: &Path,
    item: &CommunityWallpaper,
) -> Result<PathBuf, CommunityError> {
    if item.media_type != MediaType::Video {
        return Err(CommunityError::InvalidMedia(
            "expected video wallpaper for video thumbnail".to_string(),
        ));
    }

    let thumb_path = safe_community_thumb_path(data_dir, &item.pack_id, &item.rel_path)?;
    if thumb_path.is_file() {
        return Ok(thumb_path);
    }

    let cached_full = safe_cached_wallpaper_path(data_dir, &item.pack_id, &item.rel_path)?;
    if cached_full.is_file() {
        return ensure_cached_video_thumbnail(data_dir, item, &cached_full);
    }

    let ext = Path::new(&item.rel_path)
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("mp4");
    let tmp_dir = community_dir(data_dir).join("tmp");
    fs::create_dir_all(&tmp_dir)?;
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_guard = TempFileGuard(tmp_dir.join(format!(
        "vthumb_{}_{}_{}.{}",
        std::process::id(),
        seq,
        item.pack_id.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect::<String>(),
        ext
    )));

    // Fast path: 1.5 MB prefix range request via hardened ureq client.
    if let Ok(prefix_bytes) = fetch_bytes_with_options(
        &item.raw_url,
        VIDEO_PREFIX_BYTES,
        25,
        false,
        Some(VIDEO_PREFIX_BYTES - 1),
    ) {
        if validate_media_bytes(&tmp_guard.0, MediaType::Video, &prefix_bytes).is_ok()
            && fs::write(&tmp_guard.0, &prefix_bytes).is_ok()
        {
            if let Ok(frame) = extract_frame_at(&tmp_guard.0, 0.0) {
                if let Some(rgba) =
                    image::RgbaImage::from_raw(frame.width, frame.height, frame.data)
                {
                    save_community_thumb_rgba(&rgba, &thumb_path)?;
                    return Ok(thumb_path);
                }
            }
        }
    }

    // Fallback for videos whose container metadata sits at EOF, bounded to 25 MB.
    if item.size_bytes > VIDEO_FALLBACK_MAX_BYTES as u64 {
        return Err(CommunityError::SizeLimitExceeded {
            limit_mb: VIDEO_FALLBACK_MAX_BYTES / (1024 * 1024),
        });
    }

    let full_bytes = fetch_bytes_limited(&item.raw_url, VIDEO_FALLBACK_MAX_BYTES, 45, false)?;
    validate_media_bytes(&tmp_guard.0, MediaType::Video, &full_bytes)?;
    fs::write(&tmp_guard.0, &full_bytes)?;

    let frame = extract_frame_at(&tmp_guard.0, 0.0)
        .map_err(|err| CommunityError::InvalidMedia(err.to_string()))?;
    let rgba = image::RgbaImage::from_raw(frame.width, frame.height, frame.data)
        .ok_or_else(|| CommunityError::InvalidMedia("invalid decoded video frame".to_string()))?;
    save_community_thumb_rgba(&rgba, &thumb_path)?;
    Ok(thumb_path)
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn save_community_thumb_rgba(
    rgba: &image::RgbaImage,
    dest: &Path,
) -> Result<(), CommunityError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let cropped = cover_crop_rgba(rgba, COMMUNITY_THUMB_W, COMMUNITY_THUMB_H);
    let mut encoded = Vec::new();
    DynamicImage::ImageRgba8(cropped)
        .write_to(&mut Cursor::new(&mut encoded), image::ImageFormat::Png)
        .map_err(|err| CommunityError::InvalidMedia(err.to_string()))?;
    atomic_write(dest, &encoded)?;
    Ok(())
}

fn detect_supported_media_ext(path: &str) -> Option<MediaType> {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" => Some(MediaType::Image),
        "mp4" | "mkv" | "webm" | "mov" | "avi" => Some(MediaType::Video),
        _ => None,
    }
}

/// Validates magic bytes (and safe image dimensions for images) before writing/decoding.
pub fn validate_media_bytes(
    path: &Path,
    media_type: MediaType,
    bytes: &[u8],
) -> Result<(), CommunityError> {
    if bytes.is_empty() {
        return Err(CommunityError::InvalidMedia("empty file".to_string()));
    }

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let magic_ok = match (media_type, ext.as_str()) {
        (MediaType::Image, "png") => bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        (MediaType::Image, "jpg" | "jpeg") => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        (MediaType::Image, "webp") => {
            bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP"
        }
        (MediaType::Image, "gif") => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        (MediaType::Video, "mp4" | "mov") => {
            bytes.len() >= 12
                && matches!(&bytes[4..8], b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free")
        }
        (MediaType::Video, "mkv" | "webm") => bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]),
        (MediaType::Video, "avi") => {
            bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"AVI "
        }
        _ => false,
    };

    if !magic_ok {
        return Err(CommunityError::InvalidMedia(format!(
            "file header does not match expected .{ext} signature"
        )));
    }

    if media_type == MediaType::Image {
        let reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|err| CommunityError::InvalidMedia(err.to_string()))?;
        let (w, h) = reader
            .into_dimensions()
            .map_err(|err| CommunityError::InvalidMedia(err.to_string()))?;
        let pixels = u64::from(w) * u64::from(h);
        if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM || pixels > MAX_IMAGE_PIXELS
        {
            return Err(CommunityError::InvalidMedia(format!(
                "unsafe image dimensions {w}x{h}"
            )));
        }
    }

    Ok(())
}

fn fetch_bytes_limited(
    initial_url: &str,
    max_bytes: usize,
    timeout_secs: u64,
    github_api: bool,
) -> Result<Vec<u8>, CommunityError> {
    fetch_bytes_with_options(initial_url, max_bytes, timeout_secs, github_api, None)
}

fn fetch_bytes_with_options(
    initial_url: &str,
    max_bytes: usize,
    timeout_secs: u64,
    github_api: bool,
    range_end_inclusive: Option<usize>,
) -> Result<Vec<u8>, CommunityError> {
    fetch_bytes_with_allowlist(
        initial_url,
        ALLOWED_HTTPS_HOSTS,
        max_bytes,
        timeout_secs,
        github_api,
        range_end_inclusive,
    )
}

pub(crate) fn fetch_bytes_with_allowlist(
    initial_url: &str,
    allowed_hosts: &[&str],
    max_bytes: usize,
    timeout_secs: u64,
    github_api: bool,
    range_end_inclusive: Option<usize>,
) -> Result<Vec<u8>, CommunityError> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();

    let mut current_url = validate_https_url_with_hosts(initial_url, allowed_hosts)?;
    for _hop in 0..=MAX_REDIRECT_HOPS {
        let mut req = agent
            .get(&current_url)
            .header("User-Agent", "ascii-wall-studio/0.3.0");
        if github_api {
            req = req
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");
        }
        if let Some(end_byte) = range_end_inclusive {
            req = req.header("Range", &format!("bytes=0-{end_byte}"));
        }

        let resp = req
            .call()
            .map_err(|err| CommunityError::Http(err.to_string()))?;
        let status = resp.status().as_u16();

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) else {
                return Err(CommunityError::Http(format!("HTTP {status} missing Location")));
            };
            let resolved = resolve_redirect_url(&current_url, loc)?;
            current_url = validate_https_url_with_hosts(&resolved, allowed_hosts)?;
            continue;
        }

        if status < 200 || status >= 300 {
            return Err(CommunityError::Http(format!("HTTP {status}")));
        }

        if let Some(len) = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<usize>().ok())
        {
            if len > max_bytes {
                return Err(CommunityError::SizeLimitExceeded {
                    limit_mb: max_bytes / (1024 * 1024),
                });
            }
        }

        let mut reader = resp.into_body().into_reader().take((max_bytes + 1) as u64);
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf)?;
        if buf.len() > max_bytes {
            return Err(CommunityError::SizeLimitExceeded {
                limit_mb: max_bytes / (1024 * 1024),
            });
        }
        return Ok(buf);
    }

    Err(CommunityError::Http("too many redirects".to_string()))
}

fn resolve_redirect_url(current_url: &str, location: &str) -> Result<String, CommunityError> {
    let loc = location.trim();
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return Ok(loc.to_string());
    }
    if loc.starts_with('/') {
        let rest = current_url
            .strip_prefix("https://")
            .ok_or_else(|| CommunityError::UntrustedUrl(current_url.to_string()))?;
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        return Ok(format!("https://{authority}{loc}"));
    }
    Err(CommunityError::UntrustedUrl(loc.to_string()))
}

fn merge_packs(base: &mut Vec<CommunityPack>, extra: Vec<CommunityPack>) {
    for pack in extra {
        let exists = base.iter().any(|p| {
            p.id == pack.id
                || (p.owner.eq_ignore_ascii_case(&pack.owner)
                    && p.repo.eq_ignore_ascii_case(&pack.repo))
        });
        if !exists {
            base.push(pack);
        }
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_https_allowlist_and_blocks_other_hosts() {
        assert!(validate_https_allowed_url(
            "https://raw.githubusercontent.com/zenyxsa/Zen-Wallpaper-Collection/main/a.png"
        )
        .is_ok());
        assert!(validate_https_allowed_url("https://api.github.com/repos/a/b").is_ok());
        assert!(validate_https_allowed_url("https://github.com/a/b").is_ok());

        assert!(validate_https_allowed_url("http://github.com/a/b").is_err());
        assert!(validate_https_allowed_url("https://evil.example.com/a.png").is_err());
        assert!(validate_https_allowed_url("https://github.com.evil.com/a/b").is_err());
        assert!(validate_https_allowed_url("https://user@github.com/a/b").is_err());
        assert!(validate_https_allowed_url("https://github.com:8443/a/b").is_err());
    }

    #[test]
    fn parses_github_repo_urls_safely() {
        assert_eq!(
            parse_github_repo_url("https://github.com/zenyxsa/Zen-Wallpaper-Collection/").unwrap(),
            ("zenyxsa".to_string(), "Zen-Wallpaper-Collection".to_string())
        );
        assert_eq!(
            parse_github_repo_url("github.com/owner/repo.git").unwrap(),
            ("owner".to_string(), "repo".to_string())
        );
        assert!(parse_github_repo_url("https://gitlab.com/owner/repo").is_err());
        assert!(parse_github_repo_url("https://github.com/../repo").is_err());
    }

    #[test]
    fn blocks_path_traversal_and_reserved_names_in_cache() {
        let data_dir = Path::new("/tmp/ascii-wall-test-data");
        let ok = safe_cached_wallpaper_path(data_dir, "zenyxsa-pack", "Anime/sky_01.png").unwrap();
        assert!(ok.starts_with(community_cache_root(data_dir)));
        let thumb_ok =
            safe_community_thumb_path(data_dir, "zenyxsa-pack", "Anime/sky_01.png").unwrap();
        assert!(thumb_ok.starts_with(community_thumbs_root(data_dir)));

        assert!(safe_cached_wallpaper_path(data_dir, "pack", "../secret.png").is_err());
        assert!(safe_community_thumb_path(data_dir, "pack", "../secret.png").is_err());
        assert!(safe_cached_wallpaper_path(data_dir, "pack", "Anime/../../x.png").is_err());
        assert!(safe_cached_wallpaper_path(data_dir, "pack", "/etc/passwd.png").is_err());
        assert!(safe_cached_wallpaper_path(data_dir, "pack", "Anime/CON.png").is_err());
        assert!(safe_cached_wallpaper_path(data_dir, "pack", "Anime\\wall.png").is_err());
    }

    #[test]
    fn validates_magic_bytes_and_rejects_spoofed_media() {
        let png = image::ImageBuffer::from_fn(4, 4, |_, _| image::Rgba([10u8, 20, 30, 255]));
        let mut encoded = Vec::new();
        png.write_to(&mut Cursor::new(&mut encoded), image::ImageFormat::Png)
            .unwrap();
        assert!(validate_media_bytes(Path::new("wall.png"), MediaType::Image, &encoded).is_ok());
        assert!(
            validate_media_bytes(Path::new("wall.png"), MediaType::Image, b"<html>nope</html>")
                .is_err()
        );
        assert!(
            validate_media_bytes(Path::new("clip.mp4"), MediaType::Video, b"\x00\x00\x00\x18ftypmp42")
                .is_ok()
        );
        assert!(
            validate_media_bytes(Path::new("clip.mp4"), MediaType::Video, b"not-a-video").is_err()
        );
    }

    #[test]
    fn builds_valid_share_issue_url() {
        let pack = CommunityPack {
            id: "owner-pack".to_string(),
            name: "Cool Pack".to_string(),
            owner: "owner".to_string(),
            repo: "pack".to_string(),
            branch: "main".to_string(),
            root_path: "Wallpapers".to_string(),
            description: "Crisp dark walls".to_string(),
            credit: "Curated by owner".to_string(),
            repo_url: "https://github.com/owner/pack".to_string(),
            official: false,
            user_added: true,
        };
        let url = build_share_issue_url(&pack);
        assert!(validate_github_web_url(&url));
        assert!(url.contains("template=submit-wallpaper-pack.yml"));
        assert!(url.contains("repo_url="));
    }

    #[test]
    fn parses_bundled_manifest_and_extracts_categories() {
        let manifest: CommunityManifest = serde_json::from_str(BUNDLED_MANIFEST_JSON).unwrap();
        assert_eq!(manifest.packs.len(), 1);
        assert_eq!(manifest.packs[0].owner, "zenyxsa");

        let tree = GitHubTreeResponse {
            tree: vec![
                GitHubTreeNode {
                    path: "Wallpapers/Anime/01.png".to_string(),
                    node_type: "blob".to_string(),
                    size: Some(12345),
                },
                GitHubTreeNode {
                    path: "Wallpapers/Cars/02.jpg".to_string(),
                    node_type: "blob".to_string(),
                    size: Some(54321),
                },
                GitHubTreeNode {
                    path: "README.md".to_string(),
                    node_type: "blob".to_string(),
                    size: Some(500),
                },
            ],
        };
        let items = parse_tree_response(&manifest.packs[0], tree).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(extract_categories(&items), vec!["Anime", "Cars"]);
    }

    #[test]
    fn temp_file_guard_cleans_up_on_drop() {
        let p = std::env::temp_dir().join(format!("ascii_wall_guard_test_{}.tmp", std::process::id()));
        fs::write(&p, b"temp").unwrap();
        assert!(p.exists());
        {
            let _guard = TempFileGuard(p.clone());
        }
        assert!(!p.exists());
    }

    #[test]
    fn video_thumbnail_rejects_image_items() {
        let data_dir = std::env::temp_dir().join(format!("ascii_wall_vthumb_test_{}", std::process::id()));
        let item = CommunityWallpaper {
            pack_id: "test-pack".to_string(),
            name: "sample".to_string(),
            category: "Misc".to_string(),
            repo_path: "Wallpapers/sample.png".to_string(),
            rel_path: "sample.png".to_string(),
            media_type: MediaType::Image,
            size_bytes: 100,
            raw_url: "https://raw.githubusercontent.com/a/b/main/sample.png".to_string(),
        };
        assert!(fetch_or_create_video_thumbnail(&data_dir, &item).is_err());
    }

    #[test]
    #[ignore = "requires live internet access to GitHub API"]
    fn live_https_fetches_zenyxsa_pack() {
        let pack = resolve_custom_github_repo(
            "https://github.com/zenyxsa/Zen-Wallpaper-Collection",
            "Wallpapers",
        )
        .expect("resolve zenyxsa/Zen-Wallpaper-Collection over HTTPS");
        assert_eq!(pack.owner, "zenyxsa");
        assert_eq!(pack.repo, "Zen-Wallpaper-Collection");
        assert_eq!(pack.credit, "Curated by zenyxsa");

        let temp_dir = std::env::temp_dir().join(format!("ascii_wall_live_{}", std::process::id()));
        let items = fetch_pack_wallpapers(&temp_dir, &pack, true)
            .expect("fetch GitHub tree over HTTPS");
        assert!(!items.is_empty(), "expected wallpaper items in pack");
        println!(
            "Fetched {} items across categories {:?}",
            items.len(),
            extract_categories(&items)
        );

        if let Some(vid) = items.iter().find(|i| i.media_type == MediaType::Video) {
            let thumb = fetch_or_create_video_thumbnail(&temp_dir, vid)
                .expect("extract video thumbnail from GitHub video");
            assert!(thumb.is_file());
            println!("Extracted video thumbnail for {} -> {}", vid.name, thumb.display());
        }
        let _ = fs::remove_dir_all(&temp_dir);
    }
}
