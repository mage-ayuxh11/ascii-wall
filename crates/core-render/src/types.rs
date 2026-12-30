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

/// ASCII character cell dimensions in pixels.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellSize {
    pub width: u32,
    pub height: u32,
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

/// Configuration for the ASCII GPU renderer.
#[derive(Clone, Debug)]
pub struct RenderConfig {
    pub cell_size: CellSize,
    pub color_mode: ColorMode,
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
            color_mode: ColorMode::Truecolor,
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
    pub _pad: [f32; 2],
}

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
        Self {
            resolution: [width.max(1) as f32, height.max(1) as f32],
            cell_size: [
                config.cell_size.width.max(1) as f32,
                config.cell_size.height.max(1) as f32,
            ],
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
            _pad: [0.0; 2],
        }
    }
}
