use std::path::PathBuf;

use core_render::{AutoTuneParams, CellSize, RenderConfig, StylePreset};
use serde::{Deserialize, Serialize};

pub const LIBRARY_SCHEMA_VERSION: u32 = 1;

/// Media category stored in the library.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaType {
    Image,
    Video,
}

/// Cell-size detail level preset exposed in Studio UI.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DetailPreset {
    Sharp,
    #[default]
    Balanced,
    Retro,
}

impl DetailPreset {
    pub const ALL: [Self; 3] = [Self::Sharp, Self::Balanced, Self::Retro];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sharp => "Sharp 6x12",
            Self::Balanced => "Balanced 8x16",
            Self::Retro => "Retro 10x20",
        }
    }

    pub fn cell_size(self) -> CellSize {
        match self {
            Self::Sharp => CellSize {
                width: 6,
                height: 12,
            },
            Self::Balanced => CellSize {
                width: 8,
                height: 16,
            },
            Self::Retro => CellSize {
                width: 10,
                height: 20,
            },
        }
    }

    pub fn from_cell_size(cs: CellSize) -> Self {
        if cs.width <= 6 {
            Self::Sharp
        } else if cs.width >= 10 {
            Self::Retro
        } else {
            Self::Balanced
        }
    }
}

/// Optional user slider overrides layered over preset + auto-tuned values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ManualOverrides {
    pub contrast: Option<f32>,
    pub dark_floor: Option<f32>,
    pub edge_threshold: Option<f32>,
    pub bg_blend: Option<f32>,
    pub scanlines: Option<f32>,
}

/// Single wallpaper entry persisted in `library.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibraryItem {
    pub id: String,
    pub title: String,
    pub media_type: MediaType,
    pub source_path: PathBuf,
    pub style: StylePreset,
    #[serde(default)]
    pub detail: DetailPreset,
    pub auto_params: AutoTuneParams,
    pub manual_overrides: Option<ManualOverrides>,
    pub thumb_ascii_path: PathBuf,
    pub thumb_orig_path: PathBuf,
    pub added_at: String,
}

impl LibraryItem {
    /// Computes the effective `RenderConfig` combining auto-tuned defaults, style preset,
    /// detail level, and any manual overrides.
    pub fn effective_render_config(&self, shader_path: PathBuf) -> RenderConfig {
        let mut cfg = self.style.to_render_config(&self.auto_params);
        cfg.cell_size = self.detail.cell_size();
        cfg.shader_path = shader_path;

        if let Some(ov) = &self.manual_overrides {
            if let Some(c) = ov.contrast {
                cfg.contrast = c;
            }
            if let Some(df) = ov.dark_floor {
                cfg.dark_floor = df;
            }
            if let Some(et) = ov.edge_threshold {
                cfg.edge_threshold = et;
            }
            if let Some(bb) = ov.bg_blend {
                cfg.bg_blend = Some(bb);
            }
            if let Some(sc) = ov.scanlines {
                cfg.scanline_strength = sc;
            }
        }
        cfg
    }
}

/// Root JSON document persisted at `~/.local/share/ascii-wall/library.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryStore {
    pub version: u32,
    pub items: Vec<LibraryItem>,
}

impl Default for LibraryStore {
    fn default() -> Self {
        Self {
            version: LIBRARY_SCHEMA_VERSION,
            items: Vec::new(),
        }
    }
}

/// Active wallpaper snapshot persisted at `~/.local/state/ascii-wall/active.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActiveWallpaperState {
    pub item_id: String,
    pub source_path: PathBuf,
    pub style: StylePreset,
    pub detail: DetailPreset,
    pub cell_size: CellSize,
    pub contrast: f32,
    pub dark_floor: f32,
    pub edge_threshold: f32,
    pub bg_blend: f32,
    pub scanlines: f32,
    pub charset: String,
    pub applied_at: String,
}
