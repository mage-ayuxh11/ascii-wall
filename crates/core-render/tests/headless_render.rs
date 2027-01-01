use std::io::Cursor;
use std::path::Path;

use core_render::{render_headless_rgba, CellSize, ColorMode, GlyphAtlas, RenderConfig, RgbaFrame};
use image::{GrayImage, ImageFormat, RgbaImage};

fn generate_test_pattern_png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut img = RgbaImage::new(width, height);

    for y in 0..height {
        for x in 0..width {
            let fx = x as f32 / width as f32;
            let fy = y as f32 / height as f32;

            // Smooth brightness and hue gradient background
            let mut r = (fx * 255.0) as u8;
            let mut g = ((1.0 - fy) * 200.0 + fx * 55.0) as u8;
            let mut b = (fy * 255.0) as u8;

            // High-contrast checkerboard band in top-left quadrant
            if x < width / 2 && y < height / 2 {
                let checker = ((x / 32) + (y / 32)) % 2 == 0;
                if checker {
                    r = 250;
                    g = 240;
                    b = 120;
                } else {
                    r = 20;
                    g = 25;
                    b = 45;
                }
            }

            // Concentric bright geometric ring centered on screen
            let dx = x as f32 - width as f32 * 0.5;
            let dy = y as f32 - height as f32 * 0.5;
            let dist = (dx * dx + dy * dy).sqrt();
            if (dist - 120.0).abs() < 22.0 {
                r = 255;
                g = 255;
                b = 255;
            } else if dist < 55.0 {
                r = 40;
                g = 235;
                b = 210;
            }

            // Diagonal high-contrast stripe in bottom-right
            if x > width / 2 && y > height / 2 && ((x + y) / 24) % 2 == 0 {
                r = 255;
                g = 90;
                b = 50;
            }

            img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }

    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .expect("encode test pattern PNG");
    png_bytes
}

#[test]
fn headless_renders_ascii_output_check_png() {
    let width = 960;
    let height = 540;
    let png_bytes = generate_test_pattern_png_bytes(width, height);
    let decoded = image::load_from_memory_with_format(&png_bytes, ImageFormat::Png)
        .expect("decode test pattern PNG")
        .to_rgba8();

    let input_frame = RgbaFrame::new(decoded.width(), decoded.height(), decoded.into_raw())
        .expect("valid input RgbaFrame");

    let shader_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/ascii.wgsl");
    assert!(
        shader_path.exists(),
        "expected shader at '{}'",
        shader_path.display()
    );

    let config = RenderConfig {
        cell_size: CellSize {
            width: 8,
            height: 16,
        },
        color_mode: ColorMode::Truecolor,
        contrast: 1.2,
        scanline_strength: 0.1,
        shader_path,
        ..RenderConfig::default()
    };

    let output = render_headless_rgba(&input_frame, width, height, &config)
        .expect("headless ASCII render should succeed");

    assert_eq!(output.width, width);
    assert_eq!(output.height, height);
    assert_eq!(output.data.len(), (width * height * 4) as usize);

    // Ensure the rendered image is non-trivial (differs from solid black and background).
    let first_pixel = [output.data[0], output.data[1], output.data[2], output.data[3]];
    let mut non_black_pixels = 0usize;
    let mut differing_pixels = 0usize;
    for px in output.data.chunks_exact(4) {
        if px[0] > 10 || px[1] > 10 || px[2] > 10 {
            non_black_pixels += 1;
        }
        if px != first_pixel {
            differing_pixels += 1;
        }
    }
    assert!(
        non_black_pixels > 1_000,
        "expected visible ASCII output, found only {non_black_pixels} non-black pixels"
    );
    assert!(
        differing_pixels > 1_000,
        "expected varied ASCII output, found only {differing_pixels} differing pixels"
    );

    let output_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../output_check.png");
    let out_img = RgbaImage::from_raw(output.width, output.height, output.data)
        .expect("construct output RgbaImage");
    out_img
        .save(&output_path)
        .expect("save output_check.png at workspace root");
    assert!(output_path.exists());
}

#[test]
fn headless_dark_floor_suppresses_near_black_matrix_dots() {
    let width = 128;
    let height = 128;
    // Near-black input (luma ~ 0.025) below default dark_floor = 0.06.
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for i in 0..(width * height) {
        let v = if i % 7 == 0 { 8 } else { 4 };
        data.extend_from_slice(&[v, v, v, 255]);
    }
    let frame = RgbaFrame::new(width, height, data).expect("valid dark frame");
    let shader_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/ascii.wgsl");

    let config = RenderConfig {
        color_mode: ColorMode::Matrix,
        scanline_strength: 0.0,
        dark_floor: 0.06,
        shader_path,
        ..RenderConfig::default()
    };

    let output = render_headless_rgba(&frame, width, height, &config)
        .expect("headless render should succeed");
    // Matrix green channel should stay at pure bg_color (no noisy green dots).
    let max_green = output.data.chunks_exact(4).map(|px| px[1]).max().unwrap_or(0);
    assert!(
        max_green < 50,
        "expected near-black pixels to drop to bg_color, got max green {max_green}"
    );
}

#[test]
fn atlas_at_glyph_unclipped_in_all_quadrants() {
    for cell_size in [
        CellSize { width: 3, height: 6 },
        CellSize { width: 4, height: 8 },
        CellSize { width: 5, height: 10 },
        CellSize { width: 6, height: 12 },
        CellSize { width: 8, height: 16 },
    ] {
        let config = RenderConfig {
            cell_size,
            ..RenderConfig::default()
        };
        let atlas = GlyphAtlas::from_config(&config).expect("bake glyph atlas");
        let at_slot = config
            .charset
            .chars()
            .position(|c| c == '@')
            .expect("default charset contains '@'");

        let slot_x = at_slot * cell_size.width as usize;
        let half_w = cell_size.width as usize / 2;
        let half_h = cell_size.height as usize / 2;

        let mut q_max = [0u8; 4]; // TL, TR, BL, BR
        for y in 0..cell_size.height as usize {
            for x in 0..cell_size.width as usize {
                let v = atlas.data[y * atlas.width as usize + slot_x + x];
                let qi = usize::from(y >= half_h) * 2 + usize::from(x >= half_w);
                q_max[qi] = q_max[qi].max(v);
            }
        }
        assert!(
            q_max.iter().all(|&m| m > 32),
            "expected '@' ink in all 4 quadrants for {cell_size}, got quadrant maxes {q_max:?}"
        );

        if cell_size.width == 6 {
            let atlas_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../atlas_check.png");
            let gray = GrayImage::from_raw(atlas.width, atlas.height, atlas.data)
                .expect("construct gray atlas image");
            gray.save(&atlas_path).expect("save atlas_check.png");
            assert!(atlas_path.exists());
        }
    }
}

#[test]
fn headless_srgb_shadows_survive_and_bg_stays_deep_obsidian() {
    let width = 128;
    let height = 128;
    let shader_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/ascii.wgsl");

    // 1. Mid-dark sRGB shadow (70/255 ~= 0.275 sRGB) must NOT be crushed by dark_floor = 0.06.
    let shadow_frame = RgbaFrame::new(width, height, [70, 70, 70, 255].repeat((width * height) as usize))
        .expect("valid shadow frame");
    let config = RenderConfig {
        cell_size: CellSize { width: 6, height: 12 },
        color_mode: ColorMode::Truecolor,
        scanline_strength: 0.0,
        shader_path: shader_path.clone(),
        ..RenderConfig::default()
    };
    let shadow_out =
        render_headless_rgba(&shadow_frame, width, height, &config).expect("render shadow frame");
    let max_shadow_luma = shadow_out
        .data
        .chunks_exact(4)
        .map(|px| px[0].max(px[1]).max(px[2]))
        .max()
        .unwrap_or(0);
    assert!(
        max_shadow_luma >= 40,
        "expected 70/255 sRGB shadow to render visible glyphs, got max channel {max_shadow_luma}"
    );

    // 2. Pure black input must render true deep #0A0A0C background (not ~#1F1F26 lifted gray).
    let black_frame = RgbaFrame::new(width, height, [0, 0, 0, 255].repeat((width * height) as usize))
        .expect("valid black frame");
    let black_out =
        render_headless_rgba(&black_frame, width, height, &config).expect("render black frame");
    let max_bg_channel = black_out
        .data
        .chunks_exact(4)
        .map(|px| px[0].max(px[1]).max(px[2]))
        .max()
        .unwrap_or(255);
    assert!(
        max_bg_channel <= 16,
        "expected deep #0A0A0C background (<= 16), got lifted channel {max_bg_channel}"
    );
}

#[test]
fn transition_preview_renderer_renders_all_modes_cleanly() {
    use core_render::{TransitionPreviewRenderer, TransitionType};

    let shader_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/ascii.wgsl");
    let config = RenderConfig {
        cell_size: CellSize { width: 4, height: 8 },
        color_mode: ColorMode::Truecolor,
        scanline_strength: 0.0,
        shader_path,
        ..RenderConfig::default()
    };

    let prev = RgbaFrame::new(64, 64, [30, 80, 180, 255].repeat(64 * 64)).expect("prev frame");
    let next = RgbaFrame::new(64, 64, [230, 180, 60, 255].repeat(64 * 64)).expect("next frame");

    let mut preview =
        TransitionPreviewRenderer::new(160, 90, config.clone()).expect("init preview renderer");

    for &t in TransitionType::ALL {
        let resolved = t.resolve_random(42);
        preview
            .prepare(
                Some(&prev),
                Some(ColorMode::Matrix),
                &next,
                config.clone(),
                resolved,
                0.5,
            )
            .expect("prepare transition");
        let mid = preview
            .render_frame(resolved, 0.5)
            .expect("render transition midpoint");
        assert_eq!((mid.width, mid.height), (160, 90));
        let end = preview
            .render_frame(resolved, 1.0)
            .expect("render transition end");
        assert_eq!((end.width, end.height), (160, 90));
    }
    preview.finish_transition();
}

#[test]
fn headless_renders_all_symbol_styles() {
    use core_render::{SymbolStyle, TransitionPreviewRenderer, TransitionType};

    let shader_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/ascii.wgsl");
    let src = RgbaFrame::new(
        160,
        96,
        (0..(160 * 96))
            .flat_map(|i| {
                let x = (i % 160) as u8;
                let y = (i / 160) as u8;
                let wave = (((x / 8) + (y / 8)) % 2) * 35;
                [
                    x.saturating_mul(2).saturating_add(wave),
                    y.saturating_mul(2).saturating_add(wave),
                    170,
                    255,
                ]
            })
            .collect(),
    )
    .expect("valid gradient frame");

    fn diff_fraction(a: &RgbaFrame, b: &RgbaFrame) -> f32 {
        assert_eq!((a.width, a.height), (b.width, b.height));
        let total_px = (a.width * a.height) as f32;
        let diff_px = a
            .data
            .chunks_exact(4)
            .zip(b.data.chunks_exact(4))
            .filter(|(pa, pb)| {
                pa[0].abs_diff(pb[0]) > 8 || pa[1].abs_diff(pb[1]) > 8 || pa[2].abs_diff(pb[2]) > 8
            })
            .count();
        diff_px as f32 / total_px
    }

    let mut headless_outputs = Vec::new();
    for style in SymbolStyle::ALL {
        let cfg = RenderConfig {
            cell_size: CellSize {
                width: 8,
                height: 16,
            },
            symbol_style: style,
            shader_path: shader_path.clone(),
            ..RenderConfig::default()
        };
        let out = render_headless_rgba(&src, 320, 192, &cfg).expect("render symbol style");
        assert_eq!((out.width, out.height), (320, 192));
        assert!(
            out.data
                .chunks_exact(4)
                .any(|px| px[0] > 30 || px[1] > 30 || px[2] > 30),
            "{style:?} output was unexpectedly dark"
        );
        headless_outputs.push((style, out));
    }

    // Also verify a single reused TransitionPreviewRenderer updates atlas + uniforms across style switches.
    let initial_cfg = RenderConfig {
        cell_size: CellSize {
            width: 8,
            height: 16,
        },
        symbol_style: SymbolStyle::ClassicAscii,
        shader_path: shader_path.clone(),
        ..RenderConfig::default()
    };
    let mut reused = TransitionPreviewRenderer::new(320, 192, initial_cfg)
        .expect("create reused preview renderer");
    let mut reused_outputs = Vec::new();
    for style in SymbolStyle::ALL {
        let cfg = RenderConfig {
            cell_size: CellSize {
                width: 8,
                height: 16,
            },
            symbol_style: style,
            shader_path: shader_path.clone(),
            ..RenderConfig::default()
        };
        reused
            .prepare(None, None, &src, cfg, TransitionType::None, 1.0)
            .expect("prepare reused style");
        let out = reused
            .render_frame(TransitionType::None, 1.0)
            .expect("render reused style");
        reused_outputs.push((style, out));
    }

    let mut micro_outputs = Vec::new();
    for style in SymbolStyle::ALL {
        let cfg = RenderConfig {
            cell_size: CellSize {
                width: 4,
                height: 8,
            },
            symbol_style: style,
            shader_path: shader_path.clone(),
            ..RenderConfig::default()
        };
        let out = render_headless_rgba(&src, 320, 192, &cfg).expect("render 4x8 symbol style");
        micro_outputs.push((style, out));
    }

    for outputs in [&headless_outputs, &reused_outputs, &micro_outputs] {
        for i in 0..outputs.len() {
            for j in (i + 1)..outputs.len() {
                let frac = diff_fraction(&outputs[i].1, &outputs[j].1);
                assert!(
                    frac > 0.05,
                    "styles {:?} and {:?} differed by only {:.2}% of pixels",
                    outputs[i].0,
                    outputs[j].0,
                    frac * 100.0
                );
            }
        }
    }

    // Verify every tight Detail tier (Fine 4x8, Normal 5x10, Large 6x12, Bold 8x16) scales visibly
    // for all 3 ASCII/glyph SymbolStyles.
    let detail_tiers = [
        CellSize { width: 4, height: 8 },
        CellSize { width: 5, height: 10 },
        CellSize { width: 6, height: 12 },
        CellSize { width: 8, height: 16 },
    ];
    for style in [
        SymbolStyle::ClassicAscii,
        SymbolStyle::BrailleDots,
        SymbolStyle::PixelBlocks,
    ] {
        let mut tier_outputs = Vec::new();
        for &cs in &detail_tiers {
            let cfg = RenderConfig {
                cell_size: cs,
                symbol_style: style,
                shader_path: shader_path.clone(),
                ..RenderConfig::default()
            };
            let out = render_headless_rgba(&src, 320, 192, &cfg).expect("render detail tier");
            tier_outputs.push((cs, out));
        }
        for i in 0..tier_outputs.len() {
            for j in (i + 1)..tier_outputs.len() {
                let frac = diff_fraction(&tier_outputs[i].1, &tier_outputs[j].1);
                assert!(
                    frac > 0.03,
                    "style {:?} detail tiers {} and {} differed by only {:.2}% of pixels",
                    style,
                    tier_outputs[i].0,
                    tier_outputs[j].0,
                    frac * 100.0
                );
            }
        }
    }

    // Verify custom_cell_size bypasses automatic style scaling (e.g., PixelBlocks at exact 9x14 vs 14x14).
    let custom_cfg = RenderConfig {
        cell_size: CellSize {
            width: 9,
            height: 14,
        },
        custom_cell_size: true,
        symbol_style: SymbolStyle::PixelBlocks,
        shader_path: shader_path.clone(),
        ..RenderConfig::default()
    };
    let scaled_bold_cfg = RenderConfig {
        cell_size: CellSize {
            width: 8,
            height: 16,
        },
        custom_cell_size: false,
        symbol_style: SymbolStyle::PixelBlocks,
        shader_path,
        ..RenderConfig::default()
    };
    assert_eq!(
        custom_cfg.effective_cell_size(),
        CellSize {
            width: 9,
            height: 14
        }
    );
    assert_eq!(
        scaled_bold_cfg.effective_cell_size(),
        CellSize {
            width: 14,
            height: 14
        }
    );
    let custom_out = render_headless_rgba(&src, 320, 192, &custom_cfg).expect("render custom blocks");
    let bold_out =
        render_headless_rgba(&src, 320, 192, &scaled_bold_cfg).expect("render scaled blocks");
    assert!(
        diff_fraction(&custom_out, &bold_out) > 0.05,
        "custom exact cell size did not bypass style scaling"
    );
}
