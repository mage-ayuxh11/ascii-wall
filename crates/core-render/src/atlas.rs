use std::fs;
use std::path::Path;

use fontdue::{Font, FontSettings};

use crate::error::RenderError;
use crate::types::{CellSize, RenderConfig, SymbolStyle};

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

        let font = load_font(config.font_path.as_deref())?;

        match config.symbol_style {
            SymbolStyle::ClassicAscii => {
                let ramp_chars: Vec<char> = config.charset.chars().collect();
                if ramp_chars.is_empty() {
                    return Err(RenderError::InvalidAtlas(
                        "charset must contain at least one character".to_string(),
                    ));
                }
                let glyph_count = ramp_chars.len();
                let mut all_chars = ramp_chars;
                all_chars.extend_from_slice(&EDGE_GLYPHS);
                let (atlas_width, mut data) =
                    allocate_atlas_buffer(cell_width, cell_height, all_chars.len())?;
                rasterize_font_slots(&font, &all_chars, 0, cell_width, cell_height, atlas_width, &mut data);
                Ok(Self {
                    width: atlas_width,
                    height: cell_height,
                    cell_size: config.cell_size,
                    glyph_count,
                    data,
                })
            }
            SymbolStyle::BrailleDots => {
                let glyph_count = 9usize;
                let total_slots = glyph_count + EDGE_GLYPHS.len();
                let (atlas_width, mut data) =
                    allocate_atlas_buffer(cell_width, cell_height, total_slots)?;
                for level in 0..glyph_count {
                    rasterize_braille_level(
                        level,
                        cell_width,
                        cell_height,
                        level as u32 * cell_width,
                        atlas_width,
                        &mut data,
                    );
                }
                rasterize_font_slots(
                    &font,
                    &EDGE_GLYPHS,
                    glyph_count,
                    cell_width,
                    cell_height,
                    atlas_width,
                    &mut data,
                );
                Ok(Self {
                    width: atlas_width,
                    height: cell_height,
                    cell_size: config.cell_size,
                    glyph_count,
                    data,
                })
            }
            SymbolStyle::PixelBlocks => {
                let glyph_count = 5usize;
                let total_slots = glyph_count + EDGE_GLYPHS.len();
                let (atlas_width, mut data) =
                    allocate_atlas_buffer(cell_width, cell_height, total_slots)?;
                for level in 0..glyph_count {
                    rasterize_block_level(
                        level,
                        cell_width,
                        cell_height,
                        level as u32 * cell_width,
                        atlas_width,
                        &mut data,
                    );
                }
                rasterize_font_slots(
                    &font,
                    &EDGE_GLYPHS,
                    glyph_count,
                    cell_width,
                    cell_height,
                    atlas_width,
                    &mut data,
                );
                Ok(Self {
                    width: atlas_width,
                    height: cell_height,
                    cell_size: config.cell_size,
                    glyph_count,
                    data,
                })
            }
            SymbolStyle::Original => Ok(Self {
                width: 1,
                height: 1,
                cell_size: config.cell_size,
                glyph_count: 1,
                data: vec![255],
            }),
        }
    }
}

fn allocate_atlas_buffer(
    cell_width: u32,
    cell_height: u32,
    total_slots: usize,
) -> Result<(u32, Vec<u8>), RenderError> {
    let atlas_width = cell_width
        .checked_mul(total_slots as u32)
        .ok_or_else(|| RenderError::InvalidAtlas("atlas width overflow".to_string()))?;
    let atlas_len = (atlas_width as usize)
        .checked_mul(cell_height as usize)
        .ok_or_else(|| RenderError::InvalidAtlas("atlas byte size overflow".to_string()))?;
    Ok((atlas_width, vec![0u8; atlas_len]))
}

fn rasterize_font_slots(
    font: &Font,
    chars: &[char],
    start_slot: usize,
    cell_width: u32,
    cell_height: u32,
    atlas_width: u32,
    data: &mut [u8],
) {
    let px = choose_font_px(font, chars, cell_width, cell_height);
    let baseline_y = compute_baseline_y(font, px, cell_height);

    for (offset_idx, &ch) in chars.iter().enumerate() {
        let slot_idx = start_slot + offset_idx;
        let (mut metrics, mut bitmap) = font.rasterize(ch, px);
        if metrics.width == 0 || metrics.height == 0 {
            continue;
        }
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
        let raw_glyph_x =
            ((cell_width as f32 - metrics.advance_width) * 0.5 + metrics.xmin as f32).round()
                as i32;
        let max_local_x = (cell_width as i32 - metrics.width as i32).max(0);
        let glyph_x = raw_glyph_x.clamp(0, max_local_x);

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
}

fn rasterize_block_level(
    level: usize,
    cell_width: u32,
    cell_height: u32,
    slot_x: u32,
    atlas_width: u32,
    data: &mut [u8],
) {
    const BAYER4: [[u8; 4]; 4] = [
        [0, 8, 2, 10],
        [12, 4, 14, 6],
        [3, 11, 1, 9],
        [15, 7, 13, 5],
    ];
    let threshold = match level {
        0 => 0,
        1 => 4,
        2 => 8,
        3 => 12,
        _ => 16,
    };
    if threshold == 0 {
        return;
    }
    for y in 0..cell_height {
        let row_offset = (y as usize) * (atlas_width as usize);
        let by = (y as usize) & 3;
        for x in 0..cell_width {
            if BAYER4[by][(x as usize) & 3] < threshold {
                data[row_offset + (slot_x + x) as usize] = 255;
            }
        }
    }
}

fn rasterize_braille_level(
    level: usize,
    cell_width: u32,
    cell_height: u32,
    slot_x: u32,
    atlas_width: u32,
    data: &mut [u8],
) {
    // 2x4 dot fill order balanced visually across top/bottom/left/right.
    const ORDER: [(u32, u32); 8] = [
        (0, 1),
        (1, 2),
        (0, 3),
        (1, 0),
        (0, 0),
        (1, 3),
        (0, 2),
        (1, 1),
    ];
    let count = level.min(8);
    if count == 0 {
        return;
    }
    for y in 0..cell_height {
        let row_offset = (y as usize) * (atlas_width as usize);
        let cy = (y as f32 + 0.5) / cell_height as f32 * 4.0;
        for x in 0..cell_width {
            let cx = (x as f32 + 0.5) / cell_width as f32 * 2.0;
            let mut hit = false;
            for &(dc, dr) in &ORDER[..count] {
                let dx = cx - (dc as f32 + 0.5);
                let dy = cy - (dr as f32 + 0.5);
                if dx * dx + dy * dy <= 0.14 {
                    hit = true;
                    break;
                }
            }
            if hit {
                data[row_offset + (slot_x + x) as usize] = 255;
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_symbol_styles_produce_non_empty_slots() {
        for (style, expected_count) in [
            (SymbolStyle::BrailleDots, 9),
            (SymbolStyle::PixelBlocks, 5),
        ] {
            let cfg = RenderConfig {
                cell_size: CellSize {
                    width: 6,
                    height: 12,
                },
                symbol_style: style,
                ..RenderConfig::default()
            };
            let atlas = GlyphAtlas::from_config(&cfg).unwrap();
            assert_eq!(atlas.glyph_count, expected_count);
            assert_eq!(
                atlas.width,
                atlas.cell_size.width * (expected_count as u32 + 4)
            );
            assert!(atlas.data.iter().any(|&v| v > 0));
        }
    }
}
