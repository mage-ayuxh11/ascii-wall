use std::fs;
use std::path::Path;

use fontdue::{Font, FontSettings};

use crate::error::RenderError;
use crate::types::{CellSize, RenderConfig};

const DEFAULT_FONT_BYTES: &[u8] = include_bytes!("../assets/DejaVuSansMono.ttf");
/// Directional glyphs appended after the brightness ramp for Sobel edge rendering.
pub const EDGE_GLYPHS: [char; 4] = ['|', '-', '/', '\\'];

/// 1D horizontal monospace glyph atlas (`R8Unorm`) baked once at startup.
#[derive(Clone, Debug)]
pub struct GlyphAtlas {
    pub width: u32,
    pub height: u32,
    pub cell_size: CellSize,
    /// Number of brightness-ramp glyphs (excluding the 4 trailing [`EDGE_GLYPHS`]).
    pub glyph_count: usize,
    pub data: Vec<u8>,
}

impl GlyphAtlas {
    /// Builds a 1D horizontal `R8Unorm` glyph atlas from `config`.
    ///
    /// Every character in `config.charset` is rasterized into an exact
    /// `(cell_width, cell_height)` slot aligned on a shared baseline.
    pub fn from_config(config: &RenderConfig) -> Result<Self, RenderError> {
        let cell_width = config.cell_size.width;
        let cell_height = config.cell_size.height;
        if cell_width == 0 || cell_height == 0 {
            return Err(RenderError::InvalidAtlas(
                "cell width and height must be greater than zero".to_string(),
            ));
        }

        let ramp_chars: Vec<char> = config.charset.chars().collect();
        if ramp_chars.is_empty() {
            return Err(RenderError::InvalidAtlas(
                "charset must contain at least one character".to_string(),
            ));
        }

        let mut all_chars = ramp_chars.clone();
        all_chars.extend_from_slice(&EDGE_GLYPHS);

        let font = load_font(config.font_path.as_deref())?;
        let glyph_count = ramp_chars.len();
        let total_slots = all_chars.len();
        let atlas_width = cell_width
            .checked_mul(total_slots as u32)
            .ok_or_else(|| RenderError::InvalidAtlas("atlas width overflow".to_string()))?;
        let atlas_len = (atlas_width as usize)
            .checked_mul(cell_height as usize)
            .ok_or_else(|| RenderError::InvalidAtlas("atlas byte size overflow".to_string()))?;

        let px = choose_font_px(&font, &all_chars, cell_width, cell_height);
        let baseline_y = compute_baseline_y(&font, px, cell_height);

        let mut data = vec![0u8; atlas_len];

        for (slot_idx, &ch) in all_chars.iter().enumerate() {
            let (mut metrics, mut bitmap) = font.rasterize(ch, px);
            if metrics.width == 0 || metrics.height == 0 {
                continue;
            }
            // If an individual wide glyph (like '@') still exceeds cell bounds after scaling,
            // re-rasterize that glyph at a tighter px so it fits cleanly inside the slot.
            if metrics.width as u32 > cell_width || metrics.height as u32 > cell_height {
                let scale_x = if metrics.width as u32 > cell_width {
                    cell_width as f32 / metrics.width as f32
                } else {
                    1.0
                };
                let scale_y = if metrics.height as u32 > cell_height {
                    cell_height as f32 / metrics.height as f32
                } else {
                    1.0
                };
                let fitted_px = (px * scale_x.min(scale_y)).max(1.0);
                (metrics, bitmap) = font.rasterize(ch, fitted_px);
            }

            let slot_x = (slot_idx as u32 * cell_width) as i32;
            // Center horizontally using advance_width + bearing, then clamp within the slot so
            // wide glyphs like '@' are never clipped on either edge.
            let raw_glyph_x =
                ((cell_width as f32 - metrics.advance_width) * 0.5 + metrics.xmin as f32).round()
                    as i32;
            let max_local_x = (cell_width as i32 - metrics.width as i32).max(0);
            let glyph_x = raw_glyph_x.clamp(0, max_local_x);

            // fontdue bitmaps are top-down while `ymin` is Y-up relative to baseline; clamp so
            // tall glyphs never overflow vertically.
            let raw_glyph_y = baseline_y - metrics.ymin - metrics.height as i32;
            let max_local_y = (cell_height as i32 - metrics.height as i32).max(0);
            let glyph_y = raw_glyph_y.clamp(0, max_local_y);

            for gy in 0..metrics.height {
                let dst_y = glyph_y + gy as i32;
                if dst_y < 0 || dst_y >= cell_height as i32 {
                    continue;
                }
                let src_row = gy * metrics.width;
                let dst_row = (dst_y as usize) * (atlas_width as usize);

                for gx in 0..metrics.width {
                    let local_x = glyph_x + gx as i32;
                    if local_x < 0 || local_x >= cell_width as i32 {
                        continue;
                    }
                    let dst_x = (slot_x + local_x) as usize;
                    let coverage = bitmap[src_row + gx];
                    let dst = &mut data[dst_row + dst_x];
                    if coverage > *dst {
                        *dst = coverage;
                    }
                }
            }
        }

        Ok(Self {
            width: atlas_width,
            height: cell_height,
            cell_size: config.cell_size,
            glyph_count,
            data,
        })
    }
}

fn load_font(font_path: Option<&Path>) -> Result<Font, RenderError> {
    match font_path {
        Some(path) => {
            let bytes = fs::read(path).map_err(|source| RenderError::FontIo {
                path: path.to_path_buf(),
                source,
            })?;
            Font::from_bytes(bytes, FontSettings::default()).map_err(|message| {
                RenderError::FontParse {
                    source_name: path.display().to_string(),
                    message: message.to_string(),
                }
            })
        }
        None => Font::from_bytes(DEFAULT_FONT_BYTES, FontSettings::default()).map_err(|message| {
            RenderError::FontParse {
                source_name: "embedded DejaVuSansMono.ttf".to_string(),
                message: message.to_string(),
            }
        }),
    }
}

fn choose_font_px(font: &Font, chars: &[char], cell_width: u32, cell_height: u32) -> f32 {
    let ref_px = 64.0_f32;

    let line_span = font
        .horizontal_line_metrics(ref_px)
        .map(|lm| (lm.ascent - lm.descent).max(1.0))
        .unwrap_or(ref_px);
    let px_vertical = (cell_height as f32) * (ref_px / line_span);

    let max_glyph_width = chars
        .iter()
        .map(|&ch| {
            let m = font.metrics(ch, ref_px);
            m.advance_width.max(m.width as f32)
        })
        .fold(0.0_f32, f32::max);
    let px_horizontal = if max_glyph_width > 0.0 {
        (cell_width as f32) * (ref_px / max_glyph_width)
    } else {
        cell_width as f32 / 0.6
    };

    px_vertical.min(px_horizontal).max(1.0)
}

fn compute_baseline_y(font: &Font, px: f32, cell_height: u32) -> i32 {
    if let Some(lm) = font.horizontal_line_metrics(px) {
        let content_height = (lm.ascent - lm.descent).max(1.0);
        let top_pad = ((cell_height as f32 - content_height) * 0.5).max(0.0);
        (top_pad + lm.ascent).round() as i32
    } else {
        ((cell_height as f32) * 0.8).round() as i32
    }
}
