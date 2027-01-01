use std::fs;
use std::path::Path;

use core_render::StylePreset;
use image::{ImageBuffer, Rgba};

use crate::error::LibraryError;
use crate::store::LibraryManager;
use crate::types::DetailPreset;

const STARTER_W: u32 = 1280;
const STARTER_H: u32 = 720;

struct StarterSpec {
    filename: &'static str,
    title: &'static str,
    style: StylePreset,
    generator: fn() -> ImageBuffer<Rgba<u8>, Vec<u8>>,
}

const STARTERS: &[StarterSpec] = &[
    StarterSpec {
        filename: "neon_horizon.png",
        title: "Neon Horizon",
        style: StylePreset::Truecolor,
        generator: generate_neon_horizon,
    },
    StarterSpec {
        filename: "matrix_cascade.png",
        title: "Matrix Cascade",
        style: StylePreset::Matrix,
        generator: generate_matrix_cascade,
    },
    StarterSpec {
        filename: "amber_observatory.png",
        title: "Amber Observatory",
        style: StylePreset::Amber,
        generator: generate_amber_observatory,
    },
];

/// Seeds 3 lightweight, license-free built-in starter wallpapers on first launch so
/// new users never open an empty library and can apply an ASCII wallpaper in one click.
pub fn ensure_starter_wallpapers(mgr: &mut LibraryManager) -> Result<usize, LibraryError> {
    if mgr.store.seeded_starters {
        return Ok(0);
    }
    if !mgr.store.items.is_empty() {
        mgr.store.seeded_starters = true;
        mgr.save()?;
        return Ok(0);
    }

    let starters_dir = mgr.data_dir().join("starters");
    fs::create_dir_all(&starters_dir)?;

    let mut imported_count = 0usize;
    for spec in STARTERS {
        let dest = starters_dir.join(spec.filename);
        if !dest.exists() {
            let img = (spec.generator)();
            img.save(&dest)?;
        }

        let item_id = mgr.import_path(&dest)?.id.clone();
        if let Some(item) = mgr.store.items.iter_mut().find(|i| i.id == item_id) {
            item.title = spec.title.to_string();
            item.style = spec.style;
            item.detail = DetailPreset::default();
        }
        mgr.refresh_ascii_thumbnail(&item_id)?;
        imported_count += 1;
    }

    mgr.store.seeded_starters = true;
    mgr.save()?;
    Ok(imported_count)
}

fn generate_neon_horizon() -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    let w = STARTER_W as f32;
    let h = STARTER_H as f32;
    let horizon_y = h * 0.56;
    let sun_cx = w * 0.5;
    let sun_cy = horizon_y - h * 0.06;
    let sun_r = h * 0.23;

    ImageBuffer::from_fn(STARTER_W, STARTER_H, |px, py| {
        let x = px as f32;
        let y = py as f32;
        let nx = (x - w * 0.5) / (h * 0.5);

        if y < horizon_y {
            // Sky gradient: deep obsidian-violet at zenith -> electric magenta/cyan near horizon.
            let sky_t = (y / horizon_y).clamp(0.0, 1.0);
            let mut r = lerp(10.0, 62.0, sky_t.powf(1.5));
            let mut g = lerp(12.0, 26.0, sky_t);
            let mut b = lerp(24.0, 96.0, sky_t);

            // Crisp stars in upper sky.
            let star_hash = hash2d(px / 3, py / 3);
            if sky_t < 0.72 && star_hash % 397 == 0 && (px % 3 == 1 && py % 3 == 1) {
                let twinkle = 155.0 + (star_hash % 95) as f32;
                r = r.max(twinkle * 0.85);
                g = g.max(twinkle * 0.92);
                b = b.max(twinkle);
            }

            // Sun disc with horizontal retro scan bands.
            let dx = x - sun_cx;
            let dy = y - sun_cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= sun_r {
                let sun_v = ((y - (sun_cy - sun_r)) / (2.0 * sun_r)).clamp(0.0, 1.0);
                let band = if sun_v > 0.45 {
                    let stripe = ((y * 0.19).sin() + 1.0) * 0.5;
                    if stripe < 0.22 + (sun_v - 0.45) * 0.65 {
                        0.0
                    } else {
                        1.0
                    }
                } else {
                    1.0
                };
                if band > 0.5 {
                    r = lerp(255.0, 255.0, sun_v);
                    g = lerp(225.0, 68.0, sun_v);
                    b = lerp(95.0, 152.0, sun_v);
                }
            } else {
                // Soft sun halo.
                let glow = ((sun_r * 1.45 - dist) / (sun_r * 0.45)).clamp(0.0, 1.0);
                if glow > 0.0 {
                    r += 110.0 * glow * glow;
                    g += 38.0 * glow * glow;
                    b += 95.0 * glow * glow;
                }
            }

            // Jagged twin-ridge mountain silhouette along the horizon.
            let ridge_back = horizon_y
                - h * (0.04
                    + 0.08 * ((nx * 2.4).sin().abs())
                    + 0.03 * ((nx * 7.1 + 1.2).cos().abs()));
            let ridge_front = horizon_y
                - h * (0.02
                    + 0.05 * ((nx * 3.8 + 0.7).cos().abs())
                    + 0.025 * ((nx * 11.0).sin().abs()));

            if y >= ridge_front {
                let edge = (y - ridge_front) < 2.2;
                if edge {
                    r = 56.0;
                    g = 189.0;
                    b = 248.0;
                } else {
                    r = 12.0;
                    g = 12.0;
                    b = 18.0;
                }
            } else if y >= ridge_back {
                r = 22.0;
                g = 16.0;
                b = 34.0;
            }

            Rgba([
                r.clamp(0.0, 255.0) as u8,
                g.clamp(0.0, 255.0) as u8,
                b.clamp(0.0, 255.0) as u8,
                255,
            ])
        } else {
            // Perspective neon grid below horizon.
            let depth = ((y - horizon_y) / (h - horizon_y)).max(0.008);
            let z = 1.0 / depth;
            let gx = nx * z * 0.9;
            let horiz_line = (z * 0.65).fract();
            let vert_line = gx.fract().abs();
            let is_h = horiz_line < 0.085 || horiz_line > 0.915;
            let is_v = vert_line < 0.045 || vert_line > 0.955;
            let horizon_flash = (1.0 - depth).powf(5.0);

            if is_h || is_v {
                let fade = (depth * 1.4).clamp(0.22, 1.0);
                Rgba([
                    (56.0 * fade + 160.0 * horizon_flash).clamp(0.0, 255.0) as u8,
                    (195.0 * fade + 70.0 * horizon_flash).clamp(0.0, 255.0) as u8,
                    (250.0 * fade + 120.0 * horizon_flash).clamp(0.0, 255.0) as u8,
                    255,
                ])
            } else {
                Rgba([
                    (10.0 + 36.0 * horizon_flash) as u8,
                    (11.0 + 18.0 * horizon_flash) as u8,
                    (16.0 + 48.0 * horizon_flash) as u8,
                    255,
                ])
            }
        }
    })
}

fn generate_matrix_cascade() -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    let w = STARTER_W as f32;
    let h = STARTER_H as f32;

    ImageBuffer::from_fn(STARTER_W, STARTER_H, |px, py| {
        let col_idx = px / 16;
        let in_col = px % 16;
        let seed = hash2d(col_idx, 17);
        let streak_len = 90 + (seed % 260);
        let head_y = (seed.wrapping_mul(37) % STARTER_H) as i32;
        let dist_behind = ((head_y - py as i32).rem_euclid(STARTER_H as i32)) as u32;

        let mut g = 11.0_f32;
        let mut r = 4.0_f32;
        let mut b = 6.0_f32;

        // Vertical segmented rain columns with bright heads.
        if (4..=11).contains(&in_col) && dist_behind < streak_len {
            let cell_y = py / 16;
            let in_cell_y = py % 16;
            if (3..=12).contains(&in_cell_y) {
                let cell_bit = hash2d(col_idx, cell_y) % 5 != 0;
                if cell_bit || dist_behind < 16 {
                    let tail = 1.0 - (dist_behind as f32 / streak_len as f32);
                    if dist_behind < 14 {
                        r = 190.0;
                        g = 255.0;
                        b = 205.0;
                    } else {
                        r = 22.0 * tail;
                        g = 45.0 + 210.0 * tail.powf(1.25);
                        b = 35.0 * tail;
                    }
                }
            }
        }

        // Crisp geometric tower silhouettes rising from bottom third.
        let x_norm = px as f32 / w;
        let block = px / 48;
        let b_hash = hash2d(block, 91);
        let tower_h = h * (0.14 + ((b_hash % 100) as f32 / 100.0) * 0.28);
        let center_boost = (1.0 - ((x_norm - 0.5).abs() * 2.0)).max(0.0) * (h * 0.14);
        let roof_y = h - (tower_h + center_boost);
        if py as f32 >= roof_y {
            let edge_x = px % 48 < 2 || px % 48 >= 46;
            let edge_y = (py as f32 - roof_y) < 2.0;
            let win_on = (px % 12 >= 4 && px % 12 <= 8)
                && (py % 16 >= 5 && py % 16 <= 10)
                && hash2d(px / 12, py / 16) % 4 == 0;
            if edge_x || edge_y {
                r = 28.0;
                g = 225.0;
                b = 88.0;
            } else if win_on {
                r = 45.0;
                g = 240.0;
                b = 105.0;
            } else {
                r = 5.0;
                g = 12.0;
                b = 7.0;
            }
        }

        Rgba([
            r.clamp(0.0, 255.0) as u8,
            g.clamp(0.0, 255.0) as u8,
            b.clamp(0.0, 255.0) as u8,
            255,
        ])
    })
}

fn generate_amber_observatory() -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    let w = STARTER_W as f32;
    let h = STARTER_H as f32;
    let planet_cx = w * 0.54;
    let planet_cy = h * 0.41;
    let planet_r = h * 0.24;

    ImageBuffer::from_fn(STARTER_W, STARTER_H, |px, py| {
        let x = px as f32;
        let y = py as f32;

        // Warm deep-space backdrop with subtle horizon glow.
        let v_t = (y / h).clamp(0.0, 1.0);
        let mut lum = 0.03 + 0.14 * v_t.powf(2.6);

        // Starfield.
        let star_h = hash2d(px / 4, py / 4);
        if star_h % 271 == 0 && (px % 4 == 2 && py % 4 == 2) {
            lum = lum.max(0.55 + (star_h % 45) as f32 / 100.0);
        }

        // Tilted orbital ring behind/across the planet.
        let dx = x - planet_cx;
        let dy = y - planet_cy;
        let cos_a = 0.92_f32;
        let sin_a = -0.39_f32;
        let rx = dx * cos_a - dy * sin_a;
        let ry = dx * sin_a + dy * cos_a;
        let ring_dist = ((rx / (planet_r * 1.95)).powi(2) + (ry / (planet_r * 0.42)).powi(2)).sqrt();
        let in_ring = (ring_dist - 1.0).abs() < 0.075 || (ring_dist - 0.86).abs() < 0.035;

        let p_dist = (dx * dx + dy * dy).sqrt();
        if p_dist <= planet_r {
            // Crescent lighting from upper-left.
            let nx = dx / planet_r;
            let ny = dy / planet_r;
            let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
            let light = (-0.65 * nx - 0.45 * ny + 0.61 * nz).max(0.0);
            let band = 0.88 + 0.12 * ((ny * 14.0 + nx * 2.0).sin());
            lum = (0.04 + 0.92 * light.powf(0.85) * band).clamp(0.04, 1.0);
            if in_ring && ry > 0.0 {
                lum = lum.max(0.82);
            }
        } else {
            let corona = ((planet_r * 1.38 - p_dist) / (planet_r * 0.38)).clamp(0.0, 1.0);
            lum += 0.25 * corona * corona;
            if in_ring {
                lum = lum.max(0.76);
            }
        }

        // Foreground hillside + observatory dome silhouette.
        let hill_y = h * 0.80 - h * 0.05 * ((x / w - 0.32) * 4.5).cos();
        let dome_cx = w * 0.28;
        let dome_cy = h * 0.78;
        let dome_r = h * 0.11;
        let in_dome = ((x - dome_cx).powi(2) + (y - dome_cy).powi(2)).sqrt() <= dome_r
            && y <= dome_cy + dome_r * 0.35;
        let in_base = (x - dome_cx).abs() <= dome_r * 1.05 && y >= dome_cy && y <= h * 0.88;

        if in_dome || in_base || y >= hill_y {
            let rim = ((y - hill_y).abs() < 2.2) && !in_dome && !in_base;
            let dome_rim = ((((x - dome_cx).powi(2) + (y - dome_cy).powi(2)).sqrt() - dome_r)
                .abs()
                < 2.2)
                && y <= dome_cy;
            lum = if rim || dome_rim { 0.85 } else { 0.03 };
        }

        let r = (lum * 255.0).clamp(0.0, 255.0) as u8;
        let g = (lum * 178.0).clamp(0.0, 255.0) as u8;
        let b = (lum * 36.0).clamp(0.0, 255.0) as u8;
        Rgba([r, g, b, 255])
    })
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn hash2d(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

pub fn starters_dir(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("starters")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn seeds_three_starters_once_and_respects_deletion() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ascii_wall_starters_test_{}_{}",
            std::process::id(),
            nanos
        ));
        let shader_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders/ascii.wgsl");

        let mut mgr =
            LibraryManager::open_at(root.join("data"), root.join("state"), shader_path.clone())
                .unwrap();
        let seeded = ensure_starter_wallpapers(&mut mgr).unwrap();
        assert_eq!(seeded, 3);
        assert_eq!(mgr.store.items.len(), 3);
        assert!(mgr.store.seeded_starters);
        for item in &mgr.store.items {
            assert!(item.source_path.exists());
            assert!(item.thumb_ascii_path.exists());
        }

        // Delete all starters and reopen: must NOT re-seed.
        let ids: Vec<String> = mgr.store.items.iter().map(|i| i.id.clone()).collect();
        for id in ids {
            mgr.remove_item(&id).unwrap();
        }
        assert!(mgr.store.items.is_empty());

        let mut mgr2 =
            LibraryManager::open_at(root.join("data"), root.join("state"), shader_path).unwrap();
        let seeded_again = ensure_starter_wallpapers(&mut mgr2).unwrap();
        assert_eq!(seeded_again, 0);
        assert!(mgr2.store.items.is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }
}
