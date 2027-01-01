use std::path::PathBuf;

use core_render::{
    AutoTuneParams, CellSize, ColorMode, PerformanceMode, RenderConfig, StylePreset, SymbolStyle,
    TransitionType,
};
use serde::{Deserialize, Serialize};

pub const LIBRARY_SCHEMA_VERSION: u32 = 1;

fn default_transition_ms() -> u32 {
    1100
}

fn default_true() -> bool {
    true
}

fn default_playlist_interval_secs() -> u32 {
    900
}

/// Source pool for Auto-Cycle playlists.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistSource {
    #[default]
    AllLibrary,
    ImagesOnly,
    VideosOnly,
}

impl PlaylistSource {
    pub const ALL: [Self; 3] = [Self::AllLibrary, Self::ImagesOnly, Self::VideosOnly];

    pub const fn label(self) -> &'static str {
        match self {
            Self::AllLibrary => "All Library",
            Self::ImagesOnly => "Images Only",
            Self::VideosOnly => "Videos Only",
        }
    }

    pub const fn matches(self, media_type: MediaType) -> bool {
        match self {
            Self::AllLibrary => true,
            Self::ImagesOnly => matches!(media_type, MediaType::Image),
            Self::VideosOnly => matches!(media_type, MediaType::Video),
        }
    }
}

/// Ordering strategy for Auto-Cycle playlists.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistOrder {
    #[default]
    Sequential,
    Shuffle,
}

impl PlaylistOrder {
    pub const ALL: [Self; 2] = [Self::Sequential, Self::Shuffle];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Sequential => "Sequential",
            Self::Shuffle => "Shuffle",
        }
    }
}

/// Persistent Auto-Cycle playlist configuration stored in `library.json`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PlaylistConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub source: PlaylistSource,
    #[serde(default = "default_playlist_interval_secs")]
    pub interval_secs: u32,
    #[serde(default)]
    pub order: PlaylistOrder,
}

impl Default for PlaylistConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            source: PlaylistSource::AllLibrary,
            interval_secs: default_playlist_interval_secs(),
            order: PlaylistOrder::Sequential,
        }
    }
}

/// Media category stored in the library.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaType {
    Image,
    Video,
}

/// Preferred Vulkan ICD backend for standalone Wayland daemon mode (`--gpu`).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuBackend {
    #[default]
    Auto,
    Radeon,
    Intel,
    Nvidia,
}

impl GpuBackend {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Radeon, Self::Intel, Self::Nvidia];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Radeon => "Radeon",
            Self::Intel => "Intel",
            Self::Nvidia => "NVIDIA",
        }
    }

    pub fn cli_arg(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Radeon => "radeon",
            Self::Intel => "intel",
            Self::Nvidia => "nvidia",
        }
    }
}

/// Cell-size detail tier exposed in Studio UI (persisted variants remain backward-compatible).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DetailPreset {
    #[default]
    Micro,
    #[serde(alias = "normal")]
    Fine,
    #[serde(alias = "large")]
    Crisp,
    #[serde(alias = "bold", alias = "balanced", alias = "retro")]
    Sharp,
    Custom,
}

impl DetailPreset {
    pub const ALL: [Self; 5] = [Self::Micro, Self::Fine, Self::Crisp, Self::Sharp, Self::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Micro => "Fine",
            Self::Fine => "Normal",
            Self::Crisp => "Large",
            Self::Sharp => "Bold",
            Self::Custom => "Custom",
        }
    }

    pub fn cell_size(self) -> CellSize {
        match self {
            Self::Micro | Self::Custom => CellSize {
                width: 4,
                height: 8,
            },
            Self::Fine => CellSize {
                width: 5,
                height: 10,
            },
            Self::Crisp => CellSize {
                width: 6,
                height: 12,
            },
            Self::Sharp => CellSize {
                width: 8,
                height: 16,
            },
        }
    }

    pub fn from_cell_size(cs: CellSize) -> Self {
        match cs.width {
            w if w <= 4 => Self::Micro,
            5 => Self::Fine,
            6 => Self::Crisp,
            _ => Self::Sharp,
        }
    }

    /// Returns the optimal default Detail preset when switching to `style`.
    pub const fn default_for_style(style: SymbolStyle) -> Self {
        match style {
            SymbolStyle::ClassicAscii => Self::Micro, // Fine 4x8
            SymbolStyle::BrailleDots => Self::Fine,   // Normal 8x16
            SymbolStyle::PixelBlocks => Self::Micro,  // Fine 6x6
            SymbolStyle::Original => Self::Micro,
        }
    }
}

/// Extension helper providing `SymbolStyle::default_detail_preset()` for library items & Studio.
pub trait SymbolStyleDetailExt {
    fn default_detail_preset(self) -> DetailPreset;
}

impl SymbolStyleDetailExt for SymbolStyle {
    fn default_detail_preset(self) -> DetailPreset {
        DetailPreset::default_for_style(self)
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
    pub symbol_style: SymbolStyle,
    #[serde(default)]
    pub detail: DetailPreset,
    #[serde(default)]
    pub custom_cell_size: Option<CellSize>,
    pub auto_params: AutoTuneParams,
    pub manual_overrides: Option<ManualOverrides>,
    pub thumb_ascii_path: PathBuf,
    pub thumb_orig_path: PathBuf,
    #[serde(default)]
    pub thumb_poster_path: Option<PathBuf>,
    #[serde(default)]
    pub transition_type: TransitionType,
    #[serde(default = "default_transition_ms")]
    pub transition_duration_ms: u32,
    pub added_at: String,
}

impl LibraryItem {
    /// Returns true if exact custom cell dimensions are active on this item.
    pub fn uses_custom_cell_size(&self) -> bool {
        self.detail == DetailPreset::Custom || self.custom_cell_size.is_some()
    }

    /// Returns the stored/effective base cell size (clamped custom W×H when Custom, else preset base).
    pub fn effective_cell_size(&self) -> CellSize {
        if self.detail == DetailPreset::Custom {
            self.custom_cell_size
                .unwrap_or_else(|| self.symbol_style.scale_cell_size(DetailPreset::Fine.cell_size()))
                .clamp_custom()
        } else if let Some(cs) = self.custom_cell_size {
            cs.clamp_custom()
        } else {
            self.detail.cell_size()
        }
    }

    /// Computes the effective `RenderConfig` combining auto-tuned defaults, style preset,
    /// detail level, and any manual overrides.
    pub fn effective_render_config(&self, shader_path: PathBuf) -> RenderConfig {
        let mut cfg = self.style.to_render_config(&self.auto_params);
        cfg.symbol_style = self.symbol_style;
        cfg.custom_cell_size = self.uses_custom_cell_size();
        cfg.cell_size = self.effective_cell_size();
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
    #[serde(default)]
    pub gpu_backend: GpuBackend,
    #[serde(default)]
    pub performance_mode: PerformanceMode,
    #[serde(default = "default_true")]
    pub pause_when_covered: bool,
    #[serde(default = "default_true")]
    pub auto_eco_on_battery: bool,
    #[serde(default = "default_true")]
    pub check_for_updates: bool,
    #[serde(default)]
    pub playlist: PlaylistConfig,
    #[serde(default)]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub manual_paused: bool,
    #[serde(default)]
    pub seeded_starters: bool,
    #[serde(default)]
    pub transition_nonce: u64,
    pub items: Vec<LibraryItem>,
}

impl Default for LibraryStore {
    fn default() -> Self {
        Self {
            version: LIBRARY_SCHEMA_VERSION,
            gpu_backend: GpuBackend::Auto,
            performance_mode: PerformanceMode::Balanced,
            pause_when_covered: true,
            auto_eco_on_battery: true,
            check_for_updates: true,
            playlist: PlaylistConfig::default(),
            minimize_to_tray: false,
            manual_paused: false,
            seeded_starters: false,
            transition_nonce: 0,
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
    #[serde(default)]
    pub symbol_style: SymbolStyle,
    pub detail: DetailPreset,
    pub cell_size: CellSize,
    #[serde(default)]
    pub use_custom_cell_size: bool,
    pub contrast: f32,
    pub dark_floor: f32,
    pub edge_threshold: f32,
    pub bg_blend: f32,
    pub scanlines: f32,
    pub charset: String,
    #[serde(default)]
    pub gpu_backend: GpuBackend,
    #[serde(default)]
    pub performance_mode: PerformanceMode,
    #[serde(default = "default_true")]
    pub pause_when_covered: bool,
    #[serde(default = "default_true")]
    pub auto_eco_on_battery: bool,
    #[serde(default)]
    pub manual_paused: bool,
    #[serde(default)]
    pub transition_type: TransitionType,
    #[serde(default = "default_transition_ms")]
    pub transition_duration_ms: u32,
    #[serde(default)]
    pub transition_poster_path: Option<PathBuf>,
    #[serde(default)]
    pub transition_nonce: u64,
    #[serde(default)]
    pub prev_source_path: Option<PathBuf>,
    #[serde(default)]
    pub prev_poster_path: Option<PathBuf>,
    #[serde(default)]
    pub prev_color_mode: Option<ColorMode>,
    pub applied_at: String,
}
