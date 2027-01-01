use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// Raw RGBA8 frame buffer shared between media decoding and GPU rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbaFrame {
    /// Creates a validated RGBA8 frame buffer.
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Result<Self, &'static str> {
        if width == 0 || height == 0 {
            return Err("frame dimensions must be non-zero");
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or("frame byte size overflow")?;
        if data.len() != expected {
            return Err("frame buffer length does not match width * height * 4");
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }
}

pub const CUSTOM_CELL_MIN_W: u32 = 2;
pub const CUSTOM_CELL_MAX_W: u32 = 24;
pub const CUSTOM_CELL_MIN_H: u32 = 2;
pub const CUSTOM_CELL_MAX_H: u32 = 32;

/// ASCII character cell dimensions in pixels.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellSize {
    pub width: u32,
    pub height: u32,
}

impl CellSize {
    /// Clamps custom cell dimensions into safe non-zero shader bounds (`2..=24` × `2..=32`).
    pub const fn clamp_custom(self) -> Self {
        let w = if self.width < CUSTOM_CELL_MIN_W {
            CUSTOM_CELL_MIN_W
        } else if self.width > CUSTOM_CELL_MAX_W {
            CUSTOM_CELL_MAX_W
        } else {
            self.width
        };
        let h = if self.height < CUSTOM_CELL_MIN_H {
            CUSTOM_CELL_MIN_H
        } else if self.height > CUSTOM_CELL_MAX_H {
            CUSTOM_CELL_MAX_H
        } else {
            self.height
        };
        Self {
            width: w,
            height: h,
        }
    }
}

impl Default for CellSize {
    fn default() -> Self {
        Self {
            width: 8,
            height: 16,
        }
    }
}

impl fmt::Display for CellSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

impl FromStr for CellSize {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (w_str, h_str) = s
            .split_once(['x', 'X'])
            .ok_or_else(|| format!("invalid cell size '{s}', expected WxH (e.g. 8x16)"))?;
        let width: u32 = w_str
            .trim()
            .parse()
            .map_err(|_| format!("invalid cell width in '{s}'"))?;
        let height: u32 = h_str
            .trim()
            .parse()
            .map_err(|_| format!("invalid cell height in '{s}'"))?;
        if width == 0 || height == 0 {
            return Err("cell width and height must be greater than zero".to_string());
        }
        Ok(Self { width, height })
    }
}

/// Color rendering mode matching `shaders/ascii.wgsl` `color_mode`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorMode {
    #[default]
    Truecolor,
    Matrix,
    Amber,
}

/// Converts a single sRGB channel (`0.0..=1.0`) to linear light (`0.0..=1.0`).
pub fn srgb_channel_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts an sRGB RGBA color to linear light when `target_is_srgb` is true.
pub fn encode_color_for_target(srgb: [f32; 4], target_is_srgb: bool) -> [f32; 4] {
    if target_is_srgb {
        [
            srgb_channel_to_linear(srgb[0]),
            srgb_channel_to_linear(srgb[1]),
            srgb_channel_to_linear(srgb[2]),
            srgb[3],
        ]
    } else {
        srgb
    }
}

impl ColorMode {
    /// Numeric value expected by `Uniforms.color_mode` in `shaders/ascii.wgsl`.
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Truecolor => 0,
            Self::Matrix => 1,
            Self::Amber => 2,
        }
    }

    /// Default foreground tint in perceptual sRGB space for tinted modes.
    pub fn default_tint(self) -> [f32; 4] {
        match self {
            Self::Truecolor => [1.0, 1.0, 1.0, 1.0],
            Self::Matrix => [0.18, 1.0, 0.35, 1.0],
            Self::Amber => [1.0, 0.70, 0.14, 1.0],
        }
    }

    /// Default background color in perceptual sRGB space (`#0A0A0C` obsidian for truecolor).
    pub fn default_bg(self) -> [f32; 4] {
        match self {
            Self::Truecolor => [10.0 / 255.0, 10.0 / 255.0, 12.0 / 255.0, 1.0],
            Self::Matrix => [4.0 / 255.0, 11.0 / 255.0, 6.0 / 255.0, 1.0],
            Self::Amber => [12.0 / 255.0, 7.0 / 255.0, 2.0 / 255.0, 1.0],
        }
    }

    /// Default fraction of cell average color blended into the cell background.
    pub fn default_bg_blend(self) -> f32 {
        match self {
            Self::Truecolor => 0.08,
            Self::Matrix | Self::Amber => 0.0,
        }
    }
}

/// Available GPU-accelerated wallpaper transition effects.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionType {
    None = 0,
    #[default]
    AsciiCascade = 1,
    MatrixRain = 2,
    GlyphDecode = 3,
    RadialShockwave = 4,
    CrtSweep = 5,
    LuminanceBloom = 6,
    OrderedDither = 7,
    DiagonalCurtain = 8,
    Typewriter = 9,
    AsciiBlinds = 10,
    GlitchSlice = 11,
    Random = 12,
}

impl TransitionType {
    /// Ordered list of selectable transition modes for UI dropdowns/pills.
    pub const ALL: &'static [Self] = &[
        Self::AsciiCascade,
        Self::MatrixRain,
        Self::GlyphDecode,
        Self::RadialShockwave,
        Self::CrtSweep,
        Self::LuminanceBloom,
        Self::OrderedDither,
        Self::DiagonalCurtain,
        Self::Typewriter,
        Self::AsciiBlinds,
        Self::GlitchSlice,
        Self::Random,
        Self::None,
    ];

    /// Numeric shader ID (`0..=11`; `Random` maps to `AsciiCascade` unless resolved first).
    pub const fn as_u32(self) -> u32 {
        match self {
            Self::None => 0,
            Self::AsciiCascade | Self::Random => 1,
            Self::MatrixRain => 2,
            Self::GlyphDecode => 3,
            Self::RadialShockwave => 4,
            Self::CrtSweep => 5,
            Self::LuminanceBloom => 6,
            Self::OrderedDither => 7,
            Self::DiagonalCurtain => 8,
            Self::Typewriter => 9,
            Self::AsciiBlinds => 10,
            Self::GlitchSlice => 11,
        }
    }

    /// Canonical snake_case identifier used in CLI, JSON, and KDE Plasma config.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::AsciiCascade => "ascii_cascade",
            Self::MatrixRain => "matrix_rain",
            Self::GlyphDecode => "glyph_decode",
            Self::RadialShockwave => "radial_shockwave",
            Self::CrtSweep => "crt_sweep",
            Self::LuminanceBloom => "luminance_bloom",
            Self::OrderedDither => "ordered_dither",
            Self::DiagonalCurtain => "diagonal_curtain",
            Self::Typewriter => "typewriter",
            Self::AsciiBlinds => "ascii_blinds",
            Self::GlitchSlice => "glitch_slice",
            Self::Random => "random",
        }
    }

    /// Human-readable display label for Studio and Plasma settings UI.
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::AsciiCascade => "ASCII Cascade",
            Self::MatrixRain => "Matrix Rain",
            Self::GlyphDecode => "Glyph Decode",
            Self::RadialShockwave => "Radial Shockwave",
            Self::CrtSweep => "CRT Sweep",
            Self::LuminanceBloom => "Luminance Bloom",
            Self::OrderedDither => "Ordered Dither",
            Self::DiagonalCurtain => "Diagonal Curtain",
            Self::Typewriter => "Typewriter",
            Self::AsciiBlinds => "ASCII Blinds",
            Self::GlitchSlice => "Glitch Slice",
            Self::Random => "Random",
        }
    }

    /// Resolves `Random` deterministically into one of the 11 animated shader modes (`1..=11`).
    pub fn resolve_random(self, seed: u64) -> Self {
        if self != Self::Random {
            return self;
        }
        const ANIMATED: [TransitionType; 11] = [
            TransitionType::AsciiCascade,
            TransitionType::MatrixRain,
            TransitionType::GlyphDecode,
            TransitionType::RadialShockwave,
            TransitionType::CrtSweep,
            TransitionType::LuminanceBloom,
            TransitionType::OrderedDither,
            TransitionType::DiagonalCurtain,
            TransitionType::Typewriter,
            TransitionType::AsciiBlinds,
            TransitionType::GlitchSlice,
        ];
        // SplitMix64-style mix so sequential nonces distribute well.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        ANIMATED[(z as usize) % ANIMATED.len()]
    }
}

impl fmt::Display for TransitionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

impl FromStr for TransitionType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let norm = s.trim().to_ascii_lowercase().replace('-', "_");
        match norm.as_str() {
            "none" | "off" | "0" => Ok(Self::None),
            "ascii_cascade" | "cascade" | "1" => Ok(Self::AsciiCascade),
            "matrix_rain" | "matrix" | "2" => Ok(Self::MatrixRain),
            "glyph_decode" | "decode" | "3" => Ok(Self::GlyphDecode),
            "radial_shockwave" | "shockwave" | "4" => Ok(Self::RadialShockwave),
            "crt_sweep" | "crt" | "5" => Ok(Self::CrtSweep),
            "luminance_bloom" | "bloom" | "6" => Ok(Self::LuminanceBloom),
            "ordered_dither" | "dither" | "7" => Ok(Self::OrderedDither),
            "diagonal_curtain" | "curtain" | "8" => Ok(Self::DiagonalCurtain),
            "typewriter" | "9" => Ok(Self::Typewriter),
            "ascii_blinds" | "blinds" | "10" => Ok(Self::AsciiBlinds),
            "glitch_slice" | "glitch" | "11" => Ok(Self::GlitchSlice),
            "random" | "12" => Ok(Self::Random),
            other => Err(format!("invalid transition '{other}'")),
        }
    }
}

/// Video & shader performance profile trading visual edge detail / FPS for lower iGPU load.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PerformanceMode {
    Eco,
    #[default]
    Balanced,
    Smooth,
}

impl PerformanceMode {
    pub const ALL: [Self; 3] = [Self::Eco, Self::Balanced, Self::Smooth];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Eco => "eco",
            Self::Balanced => "balanced",
            Self::Smooth => "smooth",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Eco => "Eco (Freeze)",
            Self::Balanced => "Balanced",
            Self::Smooth => "Smooth",
        }
    }

    /// Returns true if video playback should freeze on a single static ASCII frame.
    pub const fn freezes_video(self) -> bool {
        matches!(self, Self::Eco)
    }

    /// Target video frame rate cap for this profile.
    pub const fn target_fps(self) -> u32 {
        match self {
            Self::Eco => 24,
            Self::Balanced => 30,
            Self::Smooth => 60,
        }
    }

    /// Optional edge-threshold override (`1.0` skips edge neighbor reads in Eco mode).
    pub const fn edge_threshold_override(self) -> Option<f32> {
        match self {
            Self::Eco => Some(1.0),
            Self::Balanced | Self::Smooth => None,
        }
    }
}

impl fmt::Display for PerformanceMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

impl FromStr for PerformanceMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "eco" => Ok(Self::Eco),
            "balanced" => Ok(Self::Balanced),
            "smooth" => Ok(Self::Smooth),
            other => Err(format!(
                "invalid performance mode '{other}', expected eco, balanced, or smooth"
            )),
        }
    }
}

impl FromStr for ColorMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "truecolor" => Ok(Self::Truecolor),
            "matrix" => Ok(Self::Matrix),
            "amber" => Ok(Self::Amber),
            other => Err(format!(
                "invalid color mode '{other}', expected truecolor, matrix, or amber"
            )),
        }
    }
}

/// Glyph family / rendering ramp style.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolStyle {
    #[default]
    #[serde(alias = "katakana", alias = "japanese", alias = "japanese_katakana")]
    ClassicAscii = 0,
    BrailleDots = 2,
    PixelBlocks = 3,
    Original = 4,
}

impl SymbolStyle {
    pub const ALL: [Self; 4] = [
        Self::ClassicAscii,
        Self::BrailleDots,
        Self::PixelBlocks,
        Self::Original,
    ];

    pub const fn as_u32(self) -> u32 {
        match self {
            Self::ClassicAscii => 0,
            Self::BrailleDots => 2,
            Self::PixelBlocks => 3,
            Self::Original => 4,
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::ClassicAscii => "classic",
            Self::BrailleDots => "braille",
            Self::PixelBlocks => "blocks",
            Self::Original => "original",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ClassicAscii => "Classic ASCII",
            Self::BrailleDots => "Braille Dots",
            Self::PixelBlocks => "Pixel Blocks",
            Self::Original => "Original",
        }
    }

    /// Maps a base Classic-scale `CellSize` (`Fine 4x8`, `Normal 5x10`, `Large 6x12`, `Bold 8x16`,
    /// or custom) to the legible on-screen cell dimensions used by each `SymbolStyle`.
    pub fn scale_cell_size(self, base: CellSize) -> CellSize {
        let w = base.width.max(4) as f32;
        let h = base.height.max(8) as f32;
        match self {
            Self::ClassicAscii | Self::Original => CellSize {
                width: w.round().max(4.0) as u32,
                height: h.round().max(8.0) as u32,
            },
            Self::BrailleDots => {
                // Fine 6x12, Normal 8x16, Large 10x20, Bold 12x24 (from base 4x8, 5x10, 6x12, 8x16).
                let sw = if w <= 4.0 {
                    6.0
                } else if w <= 6.0 {
                    6.0 + (w - 4.0) * 2.0
                } else if w <= 8.0 {
                    10.0 + (w - 6.0)
                } else {
                    w * 1.5
                };
                let sh = if h <= 8.0 {
                    12.0
                } else if h <= 12.0 {
                    12.0 + (h - 8.0) * 2.0
                } else if h <= 16.0 {
                    20.0 + (h - 12.0)
                } else {
                    h * 1.5
                };
                CellSize {
                    width: sw.round().max(6.0) as u32,
                    height: sh.round().max(12.0) as u32,
                }
            }
            Self::PixelBlocks => {
                // Fine 6x6, Normal 8x8, Large 10x10, Bold 14x14 (side = 2*w - 2).
                let b = w.max(h * 0.5);
                let s = (2.0 * b - 2.0).clamp(6.0, 64.0).round() as u32;
                CellSize {
                    width: s,
                    height: s,
                }
            }
        }
    }
}

impl fmt::Display for SymbolStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

impl FromStr for SymbolStyle {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "classic" | "ascii" | "classic_ascii" | "0" => Ok(Self::ClassicAscii),
            // Backward compatibility: map removed Katakana configs cleanly to ClassicAscii.
            "katakana" | "japanese" | "japanese_katakana" | "1" => Ok(Self::ClassicAscii),
            "braille" | "braille_dots" | "dots" | "2" => Ok(Self::BrailleDots),
            "blocks" | "pixel_blocks" | "pixel" | "3" => Ok(Self::PixelBlocks),
            "original" | "raw" | "passthrough" | "4" => Ok(Self::Original),
            other => Err(format!(
                "invalid symbol style '{other}', expected classic, braille, blocks, or original"
            )),
        }
    }
}

/// Configuration for the ASCII GPU renderer.
#[derive(Clone, Debug)]
pub struct RenderConfig {
    pub cell_size: CellSize,
    /// When true, bypass automatic per-style `scale_cell_size` mapping and use exact `cell_size`.
    pub custom_cell_size: bool,
    pub color_mode: ColorMode,
    pub symbol_style: SymbolStyle,
    pub contrast: f32,
    pub scanline_strength: f32,
    pub dark_floor: f32,
    pub edge_threshold: f32,
    pub bg_blend: Option<f32>,
    pub charset: String,
    pub tint_color: Option<[f32; 4]>,
    pub bg_color: Option<[f32; 4]>,
    pub shader_path: PathBuf,
    pub font_path: Option<PathBuf>,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            cell_size: CellSize::default(),
            custom_cell_size: false,
            color_mode: ColorMode::Truecolor,
            symbol_style: SymbolStyle::ClassicAscii,
            contrast: 1.2,
            scanline_strength: 0.1,
            dark_floor: 0.06,
            edge_threshold: 0.28,
            bg_blend: None,
            charset: " .:-=+*#%@".to_string(),
            tint_color: None,
            bg_color: None,
            shader_path: PathBuf::from("shaders/ascii.wgsl"),
            font_path: None,
        }
    }
}

impl RenderConfig {
    /// Returns the actual shader cell dimensions (exact `cell_size` when custom, else style-scaled).
    pub fn effective_cell_size(&self) -> CellSize {
        if self.custom_cell_size {
            self.cell_size.clamp_custom()
        } else {
            self.symbol_style.scale_cell_size(self.cell_size)
        }
    }
    /// Effective tint color in perceptual sRGB space (explicit override or mode default).
    pub fn effective_tint(&self) -> [f32; 4] {
        self.tint_color
            .unwrap_or_else(|| self.color_mode.default_tint())
    }

    /// Effective background color in perceptual sRGB space (explicit override or mode default).
    pub fn effective_bg(&self) -> [f32; 4] {
        self.bg_color
            .unwrap_or_else(|| self.color_mode.default_bg())
    }

    /// Effective background blend factor (explicit override or mode default).
    pub fn effective_bg_blend(&self) -> f32 {
        self.bg_blend
            .unwrap_or_else(|| self.color_mode.default_bg_blend())
            .clamp(0.0, 1.0)
    }
}

/// GPU uniform buffer layout matching `Uniforms` in `shaders/ascii.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct AsciiUniforms {
    pub resolution: [f32; 2],
    pub cell_size: [f32; 2],
    pub media_resolution: [f32; 2],
    pub glyph_count: f32,
    pub contrast: f32,
    pub color_mode: u32,
    pub scanline_strength: f32,
    pub dark_floor: f32,
    pub edge_threshold: f32,
    pub tint_color: [f32; 4],
    pub bg_color: [f32; 4],
    pub bg_blend: f32,
    pub target_is_srgb: u32,
    pub prev_media_resolution: [f32; 2],
    pub transition_type: u32,
    pub transition_progress: f32,
    pub prev_color_mode: u32,
    pub symbol_style: u32,
    pub use_custom_cell_size: u32,
    pub _pad: [u32; 3],
}

const _: () = assert!(std::mem::size_of::<AsciiUniforms>() == 128);

impl AsciiUniforms {
    /// Builds uniforms from surface dimensions, glyph count, target color encoding, and config.
    pub fn from_config(
        width: u32,
        height: u32,
        media_width: u32,
        media_height: u32,
        glyph_count: usize,
        target_is_srgb: bool,
        config: &RenderConfig,
    ) -> Self {
        let cell = if config.custom_cell_size {
            config.cell_size.clamp_custom()
        } else {
            CellSize {
                width: config.cell_size.width.max(2),
                height: config.cell_size.height.max(2),
            }
        };
        Self {
            resolution: [width.max(1) as f32, height.max(1) as f32],
            cell_size: [cell.width as f32, cell.height as f32],
            media_resolution: [media_width.max(1) as f32, media_height.max(1) as f32],
            glyph_count: glyph_count.max(1) as f32,
            contrast: config.contrast,
            color_mode: config.color_mode.as_u32(),
            scanline_strength: config.scanline_strength,
            dark_floor: config.dark_floor,
            edge_threshold: config.edge_threshold,
            tint_color: encode_color_for_target(config.effective_tint(), target_is_srgb),
            bg_color: encode_color_for_target(config.effective_bg(), target_is_srgb),
            bg_blend: config.effective_bg_blend(),
            target_is_srgb: u32::from(target_is_srgb),
            prev_media_resolution: [1.0, 1.0],
            transition_type: 0,
            transition_progress: 1.0,
            prev_color_mode: config.color_mode.as_u32(),
            symbol_style: config.symbol_style.as_u32(),
            use_custom_cell_size: u32::from(config.custom_cell_size),
            _pad: [0; 3],
        }
    }
}
