use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use core_render::{
    analyze_frames, render_headless_rgba, RgbaFrame, StylePreset, SymbolStyle, TransitionType,
};
use image::{imageops::FilterType, DynamicImage, RgbaImage};
use media_decode::image_decode::decode_image;

use crate::error::LibraryError;
use crate::types::{
    ActiveWallpaperState, DetailPreset, LibraryItem, LibraryStore, MediaType,
    LIBRARY_SCHEMA_VERSION,
};
use crate::video_cli::{extract_frame_at, sample_video_frames_cli};

const THUMB_W: u32 = 480;
const THUMB_H: u32 = 270;

/// Manages persistent wallpaper library metadata, cached thumbnails, active state, and exports.
pub struct LibraryManager {
    data_dir: PathBuf,
    state_dir: PathBuf,
    shader_path: PathBuf,
    pub store: LibraryStore,
}

impl LibraryManager {
    /// Opens (or initializes) the library at `~/.local/share/ascii-wall` and
    /// `~/.local/state/ascii-wall`.
    pub fn open_default() -> Result<Self, LibraryError> {
        let data_root = dirs::data_dir().ok_or(LibraryError::MissingUserDir)?;
        let state_root = dirs::state_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join(".local/state")))
            .ok_or(LibraryError::MissingUserDir)?;
        let data_dir = data_root.join("ascii-wall");
        let state_dir = state_root.join("ascii-wall");
        let shader_path = resolve_default_shader_path(&data_dir);
        Self::open_at(data_dir, state_dir, shader_path)
    }

    /// Opens (or initializes) a library at explicit directories (primarily for testing).
    pub fn open_at(
        data_dir: PathBuf,
        state_dir: PathBuf,
        shader_path: PathBuf,
    ) -> Result<Self, LibraryError> {
        fs::create_dir_all(data_dir.join("thumbs"))?;
        fs::create_dir_all(&state_dir)?;

        let json_path = data_dir.join("library.json");
        let store = if json_path.exists() {
            let bytes = fs::read(&json_path)?;
            serde_json::from_slice(&bytes)?
        } else {
            LibraryStore::default()
        };

        Ok(Self {
            data_dir,
            state_dir,
            shader_path,
            store,
        })
    }

    /// Constructs a `LibraryManager` directly from an in-memory `LibraryStore` snapshot.
    pub fn from_parts(
        data_dir: PathBuf,
        state_dir: PathBuf,
        shader_path: PathBuf,
        store: LibraryStore,
    ) -> Self {
        Self {
            data_dir,
            state_dir,
            shader_path,
            store,
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    pub fn shader_path(&self) -> &Path {
        &self.shader_path
    }

    pub fn library_json_path(&self) -> PathBuf {
        self.data_dir.join("library.json")
    }

    pub fn active_json_path(&self) -> PathBuf {
        self.state_dir.join("active.json")
    }

    /// Persists `library.json` atomically via temp file + rename.
    pub fn save(&self) -> Result<(), LibraryError> {
        fs::create_dir_all(&self.data_dir)?;
        let mut snapshot = self.store.clone();
        snapshot.version = LIBRARY_SCHEMA_VERSION;
        let payload = serde_json::to_vec_pretty(&snapshot)?;
        let tmp_path = self.data_dir.join("library.json.tmp");
        fs::write(&tmp_path, payload)?;
        fs::rename(tmp_path, self.library_json_path())?;
        Ok(())
    }

    /// Imports an image or video, auto-tunes its parameters, generates `480x270` original +
    /// ASCII thumbnails, and saves `library.json`.
    pub fn import_path(&mut self, path: &Path) -> Result<&LibraryItem, LibraryError> {
        let canonical = fs::canonicalize(path)?;
        if let Some(existing_idx) = self
            .store
            .items
            .iter()
            .position(|item| item.source_path == canonical)
        {
            return Ok(&self.store.items[existing_idx]);
        }

        let media_type = detect_media_type(&canonical)?;
        let frames = load_sample_frames(&canonical, media_type)?;
        let auto_params = analyze_frames(&frames).ok_or_else(|| LibraryError::VideoCli {
            path: canonical.clone(),
            message: "no frames could be sampled".to_string(),
        })?;

        let thumb_source = &frames[frames.len() / 2];
        let id = stable_id_for_path(&canonical);
        let title = canonical
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("wallpaper")
            .to_string();

        let thumb_orig_path = self.data_dir.join("thumbs").join(format!("{id}_orig.png"));
        let thumb_ascii_path = self.data_dir.join("thumbs").join(format!("{id}_ascii.png"));
        let poster_path = self.data_dir.join("thumbs").join(format!("{id}_poster.jpg"));

        save_original_thumbnail(thumb_source, &thumb_orig_path)?;

        // Save full-aspect (up to 1920x1080 / 1080x1920) frame-0 poster for instant transition handoff.
        let poster_frame = match media_type {
            MediaType::Image => Some(thumb_source.clone()),
            MediaType::Video => extract_frame_at(&canonical, 0.0).ok().or_else(|| Some(frames[0].clone())),
        };
        let thumb_poster_path = match poster_frame {
            Some(ref frame) if save_poster_image(frame, &poster_path).is_ok() => Some(poster_path),
            _ => None,
        };

        let detail = DetailPreset::default();
        let item = LibraryItem {
            id: id.clone(),
            title,
            media_type,
            source_path: canonical,
            style: StylePreset::Truecolor,
            symbol_style: SymbolStyle::ClassicAscii,
            detail,
            custom_cell_size: None,
            auto_params,
            manual_overrides: None,
            thumb_ascii_path: thumb_ascii_path.clone(),
            thumb_orig_path,
            thumb_poster_path,
            transition_type: TransitionType::AsciiCascade,
            transition_duration_ms: 1100,
            added_at: Utc::now().to_rfc3339(),
        };

        let render_cfg = item.effective_render_config(self.shader_path.clone());
        render_thumbnail_from_frame(thumb_source, &render_cfg, &thumb_ascii_path)?;

        self.store.items.push(item);
        self.save()?;
        Ok(self.store.items.last().expect("just pushed item"))
    }

    /// Re-renders the cached ASCII thumbnail for `id` after style, detail, or override edits.
    pub fn refresh_ascii_thumbnail(&mut self, id: &str) -> Result<(), LibraryError> {
        let idx = self
            .store
            .items
            .iter()
            .position(|i| i.id == id)
            .ok_or_else(|| LibraryError::ItemNotFound(id.to_string()))?;

        let item = &self.store.items[idx];
        let source_frame = if item.thumb_orig_path.exists() {
            decode_image(&item.thumb_orig_path)?
        } else {
            let frames = load_sample_frames(&item.source_path, item.media_type)?;
            frames.into_iter().next().ok_or_else(|| LibraryError::VideoCli {
                path: item.source_path.clone(),
                message: "no frames available".to_string(),
            })?
        };

        let render_cfg = item.effective_render_config(self.shader_path.clone());
        render_thumbnail_from_frame(&source_frame, &render_cfg, &item.thumb_ascii_path)?;
        self.save()?;
        Ok(())
    }

    /// Renders a full-resolution ASCII PNG for `id` into `~/Pictures/ASCII/` (or `output_dir`).
    pub fn export_ascii_png(
        &self,
        id: &str,
        output_dir: Option<&Path>,
    ) -> Result<PathBuf, LibraryError> {
        let item = self
            .store
            .items
            .iter()
            .find(|i| i.id == id)
            .ok_or_else(|| LibraryError::ItemNotFound(id.to_string()))?;

        let frames = load_sample_frames(&item.source_path, item.media_type)?;
        let src = &frames[frames.len() / 2];

        let (out_w, out_h) = if src.height > src.width {
            (1080, 1920)
        } else {
            (1920, 1080)
        };

        let render_cfg = item.effective_render_config(self.shader_path.clone());
        let rendered = render_headless_rgba(src, out_w, out_h, &render_cfg)?;

        let dir = match output_dir {
            Some(d) => d.to_path_buf(),
            None => dirs::picture_dir()
                .or_else(|| dirs::home_dir().map(|h| h.join("Pictures")))
                .ok_or(LibraryError::MissingUserDir)?
                .join("ASCII"),
        };
        fs::create_dir_all(&dir)?;

        let out_path = dir.join(format!("{}_{}.png", item.title, item.style.slug()));
        let img = RgbaImage::from_raw(rendered.width, rendered.height, rendered.data)
            .ok_or_else(|| LibraryError::Io(std::io::Error::other("invalid rendered RGBA frame")))?;
        img.save(&out_path)?;
        Ok(out_path)
    }

    /// Ensures a cached full-aspect frame-0 poster exists on disk for `id` (lazy backfill for
    /// older v0.1.x library items) and returns its path.
    pub fn ensure_poster(&mut self, id: &str) -> Result<PathBuf, LibraryError> {
        let idx = self
            .store
            .items
            .iter()
            .position(|i| i.id == id)
            .ok_or_else(|| LibraryError::ItemNotFound(id.to_string()))?;

        if let Some(existing) = self.store.items[idx]
            .thumb_poster_path
            .as_ref()
            .filter(|p| p.exists())
        {
            return Ok(existing.clone());
        }

        let item = &self.store.items[idx];
        let poster_path = self
            .data_dir
            .join("thumbs")
            .join(format!("{}_poster.jpg", item.id));
        let frame = match item.media_type {
            MediaType::Image => decode_image(&item.source_path)?,
            MediaType::Video => extract_frame_at(&item.source_path, 0.0)?,
        };
        save_poster_image(&frame, &poster_path)?;
        self.store.items[idx].thumb_poster_path = Some(poster_path.clone());
        self.save()?;
        Ok(poster_path)
    }

    /// Increments and persists `transition_nonce` so KDE Plasma reliably triggers Apply transitions.
    pub fn bump_transition_nonce(&mut self) -> Result<u64, LibraryError> {
        self.store.transition_nonce = self.store.transition_nonce.saturating_add(1).max(1);
        let nonce = self.store.transition_nonce;
        self.save()?;
        Ok(nonce)
    }

    /// Removes `id` and its cached thumbnails from the library.
    pub fn remove_item(&mut self, id: &str) -> Result<(), LibraryError> {
        let idx = self
            .store
            .items
            .iter()
            .position(|i| i.id == id)
            .ok_or_else(|| LibraryError::ItemNotFound(id.to_string()))?;
        let removed = self.store.items.remove(idx);
        let _ = fs::remove_file(&removed.thumb_ascii_path);
        let _ = fs::remove_file(&removed.thumb_orig_path);
        if let Some(poster) = &removed.thumb_poster_path {
            let _ = fs::remove_file(poster);
        }
        self.save()?;
        Ok(())
    }

    /// Loads `active.json` if present.
    pub fn load_active_state(&self) -> Option<ActiveWallpaperState> {
        let bytes = fs::read(self.active_json_path()).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Persists active wallpaper state to `~/.local/state/ascii-wall/active.json`.
    pub fn save_active_state(&self, item: &LibraryItem) -> Result<PathBuf, LibraryError> {
        fs::create_dir_all(&self.state_dir)?;
        let prev = self.load_active_state();
        let cfg = item.effective_render_config(self.shader_path.clone());
        let state = ActiveWallpaperState {
            item_id: item.id.clone(),
            source_path: item.source_path.clone(),
            style: item.style,
            symbol_style: item.symbol_style,
            detail: item.detail,
            cell_size: cfg.cell_size,
            use_custom_cell_size: cfg.custom_cell_size,
            contrast: cfg.contrast,
            dark_floor: cfg.dark_floor,
            edge_threshold: cfg.edge_threshold,
            bg_blend: cfg.effective_bg_blend(),
            scanlines: cfg.scanline_strength,
            charset: cfg.charset,
            gpu_backend: self.store.gpu_backend,
            performance_mode: self.store.performance_mode,
            pause_when_covered: self.store.pause_when_covered,
            auto_eco_on_battery: self.store.auto_eco_on_battery,
            manual_paused: self.store.manual_paused,
            transition_type: item.transition_type,
            transition_duration_ms: item.transition_duration_ms,
            transition_poster_path: item.thumb_poster_path.clone(),
            transition_nonce: self.store.transition_nonce,
            prev_source_path: prev.as_ref().map(|p| p.source_path.clone()),
            prev_poster_path: prev.as_ref().and_then(|p| p.transition_poster_path.clone()),
            prev_color_mode: prev.as_ref().map(|p| p.style.color_mode()),
            applied_at: Utc::now().to_rfc3339(),
        };
        let path = self.active_json_path();
        fs::write(&path, serde_json::to_vec_pretty(&state)?)?;
        Ok(path)
    }

    /// Updates `manual_paused` in both `library.json` and `active.json` (if present).
    pub fn set_manual_paused_state(&mut self, paused: bool) -> Result<(), LibraryError> {
        self.store.manual_paused = paused;
        self.save()?;
        if let Some(mut active) = self.load_active_state() {
            active.manual_paused = paused;
            fs::create_dir_all(&self.state_dir)?;
            let path = self.active_json_path();
            let tmp = path.with_extension("json.tmp");
            fs::write(&tmp, serde_json::to_vec_pretty(&active)?)?;
            fs::rename(tmp, path)?;
        }
        Ok(())
    }

    /// Picks the next wallpaper ID matching `store.playlist` rules (`Sequential` or `Shuffle`).
    pub fn pick_next_playlist_item(&self, current_id: Option<&str>, seed: u64) -> Option<String> {
        let candidates: Vec<&LibraryItem> = self
            .store
            .items
            .iter()
            .filter(|i| self.store.playlist.source.matches(i.media_type))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        if candidates.len() == 1 {
            let only = &candidates[0].id;
            return if current_id == Some(only.as_str()) {
                None
            } else {
                Some(only.clone())
            };
        }

        match self.store.playlist.order {
            crate::types::PlaylistOrder::Sequential => {
                let next_idx = match current_id
                    .and_then(|cid| candidates.iter().position(|i| i.id == cid))
                {
                    Some(idx) => (idx + 1) % candidates.len(),
                    None => 0,
                };
                Some(candidates[next_idx].id.clone())
            }
            crate::types::PlaylistOrder::Shuffle => {
                let pool: Vec<&LibraryItem> = candidates
                    .iter()
                    .copied()
                    .filter(|i| Some(i.id.as_str()) != current_id)
                    .collect();
                let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^= z >> 31;
                Some(pool[(z as usize) % pool.len()].id.clone())
            }
        }
    }
}

pub fn detect_media_type(path: &Path) -> Result<MediaType, LibraryError> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" => Ok(MediaType::Image),
        "mp4" | "mkv" | "webm" | "mov" | "avi" => Ok(MediaType::Video),
        _ => Err(LibraryError::UnsupportedMedia(path.to_path_buf())),
    }
}

fn load_sample_frames(path: &Path, media_type: MediaType) -> Result<Vec<RgbaFrame>, LibraryError> {
    match media_type {
        MediaType::Image => Ok(vec![decode_image(path)?]),
        MediaType::Video => sample_video_frames_cli(path),
    }
}

fn save_poster_image(src: &RgbaFrame, dest: &Path) -> Result<(), LibraryError> {
    let img = RgbaImage::from_raw(src.width, src.height, src.data.clone())
        .ok_or_else(|| LibraryError::Io(std::io::Error::other("invalid source RgbaFrame")))?;
    let w = img.width().max(1) as f32;
    let h = img.height().max(1) as f32;
    let (bound_w, bound_h) = if h > w {
        (1080.0_f32, 1920.0_f32)
    } else {
        (1920.0_f32, 1080.0_f32)
    };
    let scale = (bound_w / w).min(bound_h / h).min(1.0);
    let dst_w = (w * scale).round().max(1.0) as u32;
    let dst_h = (h * scale).round().max(1.0) as u32;
    let resized = if dst_w == img.width() && dst_h == img.height() {
        img
    } else {
        image::imageops::resize(&img, dst_w, dst_h, FilterType::Triangle)
    };
    DynamicImage::ImageRgba8(resized).to_rgb8().save(dest)?;
    Ok(())
}

fn save_original_thumbnail(src: &RgbaFrame, dest: &Path) -> Result<(), LibraryError> {
    let img = RgbaImage::from_raw(src.width, src.height, src.data.clone())
        .ok_or_else(|| LibraryError::Io(std::io::Error::other("invalid source RgbaFrame")))?;
    let resized = image::imageops::resize(&img, THUMB_W, THUMB_H, FilterType::Triangle);
    // Cover-crop cleanly to 480x270 preserving aspect ratio.
    let cropped = cover_crop_rgba(&img, THUMB_W, THUMB_H);
    drop(resized);
    cropped.save(dest)?;
    Ok(())
}

pub(crate) fn cover_crop_rgba(img: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    let src_w = img.width().max(1) as f32;
    let src_h = img.height().max(1) as f32;
    let scale = (dst_w as f32 / src_w).max(dst_h as f32 / src_h);
    let scaled_w = (src_w * scale).round().max(dst_w as f32) as u32;
    let scaled_h = (src_h * scale).round().max(dst_h as f32) as u32;
    let resized = image::imageops::resize(img, scaled_w, scaled_h, FilterType::Triangle);
    let x = (scaled_w.saturating_sub(dst_w)) / 2;
    let y = (scaled_h.saturating_sub(dst_h)) / 2;
    image::imageops::crop_imm(&resized, x, y, dst_w, dst_h).to_image()
}

fn render_thumbnail_from_frame(
    src: &RgbaFrame,
    config: &core_render::RenderConfig,
    dest: &Path,
) -> Result<(), LibraryError> {
    let rendered = render_headless_rgba(src, THUMB_W, THUMB_H, config)?;
    let out = RgbaImage::from_raw(rendered.width, rendered.height, rendered.data)
        .ok_or_else(|| LibraryError::Io(std::io::Error::other("invalid thumbnail RGBA")))?;
    out.save(dest)?;
    Ok(())
}

fn stable_id_for_path(path: &Path) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn resolve_default_shader_path(data_dir: &Path) -> PathBuf {
    let rel = Path::new("shaders/ascii.wgsl");
    if rel.exists() {
        return fs::canonicalize(rel).unwrap_or_else(|_| rel.to_path_buf());
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors() {
            let cand = anc.join(rel);
            if cand.exists() {
                return fs::canonicalize(&cand).unwrap_or(cand);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors() {
            let cand = anc.join(rel);
            if cand.exists() {
                return fs::canonicalize(&cand).unwrap_or(cand);
            }
        }
    }
    let installed = data_dir.join("shaders/ascii.wgsl");
    if installed.exists() {
        return installed;
    }
    rel.to_path_buf()
}
