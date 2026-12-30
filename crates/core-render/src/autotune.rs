use serde::{Deserialize, Serialize};

use crate::types::{CellSize, ColorMode, RenderConfig, RgbaFrame};

/// High-contrast 19-character luminance ramp suitable for detailed ASCII wallpapers.
pub const DETAILED_CHARSET: &str = " .',:;clodxkO0KXN%@";
/// Classic 10-character luminance ramp for chunky retro ASCII cells.
pub const RETRO_CHARSET: &str = " .:-=+*#%@";

/// Automatic per-media rendering parameters derived from luminance and edge statistics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoTuneParams {
    pub contrast: f32,
    pub dark_floor: f32,
    pub edge_threshold: f32,
    pub bg_blend: f32,
    pub scanlines: f32,
    pub recommended_cell_size: CellSize,
    pub recommended_charset: String,
    /// Diagnostic percentiles `(p5, p50, p95)` and 90th-percentile Sobel magnitude.
    pub luma_p5: f32,
    pub luma_p50: f32,
    pub luma_p95: f32,
    pub sobel_p90: f32,
}

/// One-click visual style presets layered on top of [`AutoTuneParams`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum StylePreset {
    #[default]
    Truecolor,
    Matrix,
    Amber,
    Mono,
    RetroCrt,
}

impl StylePreset {
    /// All presets in UI display order.
    pub const ALL: [Self; 5] = [
        Self::Truecolor,
        Self::Matrix,
        Self::Amber,
        Self::Mono,
        Self::RetroCrt,
    ];

    /// Human-readable label for Studio UI and exports.
    pub fn label(self) -> &'static str {
        match self {
            Self::Truecolor => "Truecolor",
            Self::Matrix => "Matrix",
            Self::Amber => "Amber",
            Self::Mono => "Mono",
            Self::RetroCrt => "Retro CRT",
        }
    }

    /// Underlying shader color mode for this preset.
    pub fn color_mode(self) -> ColorMode {
        match self {
            Self::Truecolor => ColorMode::Truecolor,
            Self::Matrix | Self::Mono => ColorMode::Matrix,
            Self::Amber | Self::RetroCrt => ColorMode::Amber,
        }
    }

    /// Lowercase CLI slug (`--mode` / filenames).
    pub fn slug(self) -> &'static str {
        match self {
            Self::Truecolor => "truecolor",
            Self::Matrix => "matrix",
            Self::Amber => "amber",
            Self::Mono => "mono",
            Self::RetroCrt => "retrocrt",
        }
    }

    /// Layers this preset's defaults on top of auto-tuned parameters.
    pub fn to_render_config(self, auto: &AutoTuneParams) -> RenderConfig {
        let mut cfg = RenderConfig {
            cell_size: auto.recommended_cell_size,
            color_mode: ColorMode::Truecolor,
            contrast: auto.contrast,
            scanline_strength: 0.0,
            dark_floor: auto.dark_floor,
            edge_threshold: auto.edge_threshold,
            bg_blend: Some(auto.bg_blend),
            charset: auto.recommended_charset.clone(),
            tint_color: None,
            bg_color: None,
            ..RenderConfig::default()
        };

        match self {
            Self::Truecolor => {
                cfg.color_mode = ColorMode::Truecolor;
                cfg.scanline_strength = 0.0;
            }
            Self::Matrix => {
                cfg.color_mode = ColorMode::Matrix;
                cfg.bg_blend = Some(0.0);
                cfg.scanline_strength = 0.12;
                cfg.contrast = (auto.contrast * 1.08).clamp(1.05, 1.65);
                cfg.dark_floor = (auto.dark_floor + 0.015).clamp(0.03, 0.12);
            }
            Self::Amber => {
                cfg.color_mode = ColorMode::Amber;
                cfg.bg_blend = Some(0.0);
                cfg.scanline_strength = 0.12;
                cfg.contrast = (auto.contrast * 1.05).clamp(1.05, 1.60);
                cfg.dark_floor = (auto.dark_floor + 0.015).clamp(0.03, 0.12);
            }
            Self::Mono => {
                // Uses tinted shader branch (`color_mode != 0u`) with crisp silver-white ink.
                cfg.color_mode = ColorMode::Matrix;
                cfg.tint_color = Some([0.92, 0.94, 0.97, 1.0]);
                cfg.bg_color = Some(ColorMode::Truecolor.default_bg());
                cfg.bg_blend = Some(0.0);
                cfg.scanline_strength = 0.0;
            }
            Self::RetroCrt => {
                cfg.color_mode = ColorMode::Truecolor;
                cfg.cell_size = CellSize {
                    width: 10,
                    height: 20,
                };
                cfg.charset = RETRO_CHARSET.to_string();
                cfg.scanline_strength = 0.28;
                cfg.bg_blend = Some(0.04);
                cfg.contrast = (auto.contrast * 1.12).clamp(1.05, 1.70);
            }
        }

        cfg
    }
}

/// Analyzes an RGBA frame (downsampled to `<= 256px` wide) in perceptual sRGB space and
/// returns auto-tuned ASCII rendering parameters.
pub fn analyze_frame(frame: &RgbaFrame) -> AutoTuneParams {
    let (dw, dh, luma_grid) = downsample_srgb_luma(frame, 256);
    let total_px = luma_grid.len().max(1);

    let mut luma_hist = [0u32; 256];
    for &y in &luma_grid {
        let bin = (y * 255.0).round().clamp(0.0, 255.0) as usize;
        luma_hist[bin] += 1;
    }

    let luma_p5 = histogram_percentile(&luma_hist, total_px, 0.05);
    let luma_p50 = histogram_percentile(&luma_hist, total_px, 0.50);
    let luma_p95 = histogram_percentile(&luma_hist, total_px, 0.95);

    let sobel_p90 = compute_sobel_p90(dw, dh, &luma_grid);

    // Contrast: boost flat/dark media softly, while preventing bright faces from clipping to `%@`.
    let spread = (luma_p95 - luma_p5).max(0.06);
    let mut contrast = (0.76 / spread).clamp(1.02, 1.50);
    if luma_p95 > 0.80 && luma_p50 > 0.40 {
        let highlight_cap = (1.18 - (luma_p50 - 0.40) * 0.30).clamp(1.02, 1.18);
        contrast = contrast.min(highlight_cap);
    }

    // Dark floor: keep low in dark scenes so doorways/shadows keep glyph texture; lift slightly in
    // bright scenes so black margins stay clean.
    let dark_floor = if luma_p50 < 0.25 {
        (luma_p5 * 0.25 + 0.012).clamp(0.012, 0.04)
    } else {
        (luma_p5 * 0.35 + 0.02).clamp(0.025, 0.085)
    };

    // Edge threshold: raise on busy/noisy scenes (high sobel_p90) so texture doesn't turn into noise.
    let edge_threshold = (0.18 + sobel_p90 * 1.15).clamp(0.22, 0.68);

    // Subtle cell background tint helps shaded regions retain depth in Truecolor mode.
    let bg_blend = if luma_p50 < 0.35 { 0.08 } else { 0.05 };

    // Use ultra-fine 4x8 cells for high-detail portraits/1080p+, 5x10 for balanced scenes.
    let recommended_cell_size = if frame.width >= 1080 || frame.height >= 1080 || sobel_p90 > 0.16 {
        CellSize {
            width: 4,
            height: 8,
        }
    } else {
        CellSize {
            width: 5,
            height: 10,
        }
    };

    AutoTuneParams {
        contrast: round2(contrast),
        dark_floor: round3(dark_floor),
        edge_threshold: round2(edge_threshold),
        bg_blend: round2(bg_blend),
        scanlines: 0.0,
        recommended_cell_size,
        recommended_charset: DETAILED_CHARSET.to_string(),
        luma_p5,
        luma_p50,
        luma_p95,
        sobel_p90,
    }
}

/// Combines multiple sampled frames (e.g. 10%/50%/90% video samples) by averaging metrics and
/// re-tuning cleanly.
pub fn analyze_frames(frames: &[RgbaFrame]) -> Option<AutoTuneParams> {
    if frames.is_empty() {
        return None;
    }
    if frames.len() == 1 {
        return Some(analyze_frame(&frames[0]));
    }

    let results: Vec<AutoTuneParams> = frames.iter().map(analyze_frame).collect();
    let n = results.len() as f32;

    let contrast = round2(results.iter().map(|r| r.contrast).sum::<f32>() / n);
    let dark_floor = round3(results.iter().map(|r| r.dark_floor).sum::<f32>() / n);
    let edge_threshold = round2(results.iter().map(|r| r.edge_threshold).sum::<f32>() / n);
    let bg_blend = round2(results.iter().map(|r| r.bg_blend).sum::<f32>() / n);
    let luma_p5 = results.iter().map(|r| r.luma_p5).sum::<f32>() / n;
    let luma_p50 = results.iter().map(|r| r.luma_p50).sum::<f32>() / n;
    let luma_p95 = results.iter().map(|r| r.luma_p95).sum::<f32>() / n;
    let sobel_p90 = results.iter().map(|r| r.sobel_p90).sum::<f32>() / n;
    let mid = &results[results.len() / 2];

    Some(AutoTuneParams {
        contrast,
        dark_floor,
        edge_threshold,
        bg_blend,
        scanlines: 0.0,
        recommended_cell_size: mid.recommended_cell_size,
        recommended_charset: mid.recommended_charset.clone(),
        luma_p5,
        luma_p50,
        luma_p95,
        sobel_p90,
    })
}

fn downsample_srgb_luma(frame: &RgbaFrame, max_width: u32) -> (usize, usize, Vec<f32>) {
    let src_w = frame.width.max(1) as usize;
    let src_h = frame.height.max(1) as usize;
    let dst_w = src_w.min(max_width.max(1) as usize);
    let dst_h = ((src_h * dst_w) / src_w).max(1);

    let mut luma = Vec::with_capacity(dst_w * dst_h);
    for dy in 0..dst_h {
        let sy0 = (dy * src_h) / dst_h;
        let sy1 = (((dy + 1) * src_h) / dst_h).max(sy0 + 1).min(src_h);
        for dx in 0..dst_w {
            let sx0 = (dx * src_w) / dst_w;
            let sx1 = (((dx + 1) * src_w) / dst_w).max(sx0 + 1).min(src_w);

            let mut acc = 0.0_f32;
            let mut count = 0u32;
            for sy in sy0..sy1 {
                let row = sy * src_w;
                for sx in sx0..sx1 {
                    let idx = (row + sx) * 4;
                    let r = frame.data[idx] as f32 / 255.0;
                    let g = frame.data[idx + 1] as f32 / 255.0;
                    let b = frame.data[idx + 2] as f32 / 255.0;
                    acc += 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    count += 1;
                }
            }
            luma.push(acc / count.max(1) as f32);
        }
    }

    (dst_w, dst_h, luma)
}

fn histogram_percentile(hist: &[u32; 256], total: usize, q: f32) -> f32 {
    let target = ((total as f32) * q.clamp(0.0, 1.0)).ceil() as u32;
    let mut cumulative = 0u32;
    for (bin, &count) in hist.iter().enumerate() {
        cumulative += count;
        if cumulative >= target.max(1) {
            return bin as f32 / 255.0;
        }
    }
    1.0
}

fn compute_sobel_p90(w: usize, h: usize, luma: &[f32]) -> f32 {
    if w < 3 || h < 3 {
        return 0.0;
    }

    let mut hist = [0u32; 256];
    let mut samples = 0usize;

    for y in 1..(h - 1) {
        let r0 = (y - 1) * w;
        let r1 = y * w;
        let r2 = (y + 1) * w;
        for x in 1..(w - 1) {
            let l00 = luma[r0 + x - 1];
            let l10 = luma[r0 + x];
            let l20 = luma[r0 + x + 1];
            let l01 = luma[r1 + x - 1];
            let l21 = luma[r1 + x + 1];
            let l02 = luma[r2 + x - 1];
            let l12 = luma[r2 + x];
            let l22 = luma[r2 + x + 1];

            let gx = (-l00 + l20) + 2.0 * (-l01 + l21) + (-l02 + l22);
            let gy = (-l00 - 2.0 * l10 - l20) + (l02 + 2.0 * l12 + l22);
            let mag = ((gx * gx + gy * gy).sqrt() * 0.22222222).clamp(0.0, 1.0);
            let bin = (mag * 255.0).round() as usize;
            hist[bin] += 1;
            samples += 1;
        }
    }

    if samples == 0 {
        0.0
    } else {
        histogram_percentile(&hist, samples, 0.90)
    }
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_flat_scene_preserves_shadows_and_low_edge_threshold() {
        let w = 200;
        let h = 150;
        let mut data = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let v = 18 + (((x + y) % 12) as u8);
                data.extend_from_slice(&[v, v + 2, v + 4, 255]);
            }
        }
        let frame = RgbaFrame::new(w as u32, h as u32, data).unwrap();
        let params = analyze_frame(&frame);

        assert!(params.luma_p50 < 0.20);
        assert!(params.dark_floor <= 0.04, "dark scene should keep low dark_floor: {:?}", params);
        assert!(params.contrast >= 1.25, "dark flat scene should boost contrast: {:?}", params);
        assert_eq!(params.scanlines, 0.0);
        assert!(params.edge_threshold < 0.40);
    }

    #[test]
    fn noisy_busy_scene_raises_edge_threshold() {
        let w = 256;
        let h = 256;
        let mut data = Vec::with_capacity(w * h * 4);
        let mut seed = 0x1234_5678u32;
        for _ in 0..(w * h) {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let r = ((seed >> 24) & 0xff) as u8;
            let g = ((seed >> 16) & 0xff) as u8;
            let b = ((seed >> 8) & 0xff) as u8;
            data.extend_from_slice(&[r, g, b, 255]);
        }
        let frame = RgbaFrame::new(w as u32, h as u32, data).unwrap();
        let params = analyze_frame(&frame);

        assert!(params.sobel_p90 > 0.25, "noisy frame should have high sobel_p90: {:?}", params);
        assert!(
            params.edge_threshold >= 0.45,
            "noisy frame should raise edge_threshold: {:?}",
            params
        );
    }

    #[test]
    fn high_contrast_portrait_produces_balanced_params_and_preset_overrides() {
        // Synthesize a 720x1280 high-contrast portrait with dark doorway/wall shadows,
        // midtone textured bricks, bright highlights, and a crisp foreground silhouette.
        let w = 720usize;
        let h = 1280usize;
        let mut data = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let in_subject = (200..520).contains(&x) && (600..1040).contains(&y);
                let in_doorway = (210..510).contains(&x) && (220..600).contains(&y);
                let in_dark_margin = x < 90 || x > 630;
                let in_sky = y < 180;
                let brick_wave = (((x / 18) + (y / 10)) % 2) as u8 * 24;
                let (r, g, b) = if in_subject {
                    if (x + y) % 19 < 3 {
                        (40, 220, 225)
                    } else {
                        (230, 215, 205)
                    }
                } else if in_doorway || in_dark_margin {
                    (20 + (y % 12) as u8, 26 + (x % 10) as u8, 30)
                } else if in_sky {
                    (238, 240, 230)
                } else {
                    (115 + brick_wave, 92 + brick_wave / 2, 80)
                };
                data.extend_from_slice(&[r, g, b, 255]);
            }
        }
        let frame = RgbaFrame::new(w as u32, h as u32, data).unwrap();

        let auto = analyze_frame(&frame);
        assert!(auto.contrast >= 1.02 && auto.contrast <= 1.35, "auto: {auto:?}");
        assert!(auto.dark_floor <= 0.06, "auto: {auto:?}");
        assert_eq!(auto.recommended_cell_size, CellSize { width: 4, height: 8 });
        assert_eq!(auto.recommended_charset, DETAILED_CHARSET);

        let truecolor = StylePreset::Truecolor.to_render_config(&auto);
        let matrix = StylePreset::Matrix.to_render_config(&auto);
        let retro = StylePreset::RetroCrt.to_render_config(&auto);
        let mono = StylePreset::Mono.to_render_config(&auto);

        assert_eq!(truecolor.scanline_strength, 0.0);
        assert!(matrix.scanline_strength > 0.0);
        assert_eq!(matrix.bg_blend, Some(0.0));
        assert_eq!(retro.cell_size, CellSize { width: 10, height: 20 });
        assert!(retro.scanline_strength > matrix.scanline_strength);
        assert!(mono.tint_color.is_some());
    }
}
