struct Uniforms {
    resolution: vec2<f32>,
    cell_size: vec2<f32>,
    media_resolution: vec2<f32>,
    glyph_count: f32,
    contrast: f32,
    color_mode: u32,
    scanline_strength: f32,
    dark_floor: f32,
    edge_threshold: f32,
    tint_color: vec4<f32>,
    bg_color: vec4<f32>,
    bg_blend: f32,
    target_is_srgb: u32,
    prev_media_resolution: vec2<f32>,
    transition_type: u32,
    transition_progress: f32,
    prev_color_mode: u32,
    _pad: f32,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var media_tex: texture_2d<f32>;
@group(0) @binding(2) var glyph_atlas: texture_2d<f32>;
@group(0) @binding(3) var tex_sampler: sampler;
@group(0) @binding(4) var prev_tex: texture_2d<f32>;

struct CellEval {
    glyph_slot: f32,
    fg_rgb: vec3<f32>,
    cell_bg: vec3<f32>,
    raw_luma: f32,
    is_blank: f32,
};

fn linear_to_srgb(rgb: vec3<f32>) -> vec3<f32> {
    let c = max(rgb, vec3<f32>(0.0));
    let low = c * 12.92;
    let high = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(low, high, c > vec3<f32>(0.0031308));
}

fn srgb_to_linear_approx(rgb: vec3<f32>) -> vec3<f32> {
    return pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn srgb_luma(srgb: vec3<f32>) -> f32 {
    return dot(srgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn hash11(p: f32) -> f32 {
    return fract(sin(p * 127.1 + 31.7) * 43758.5453123);
}

fn hash21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453123);
}

fn bayer4(cell_idx: vec2<f32>) -> f32 {
    let bx = ((cell_idx.x % 4.0) + 4.0) % 4.0;
    let by = ((cell_idx.y % 4.0) + 4.0) % 4.0;
    let x0 = floor(bx) % 2.0;
    let y0 = floor(by) % 2.0;
    let x1 = floor(floor(bx) * 0.5);
    let y1 = floor(floor(by) * 0.5);
    let b0 = 2.0 * ((x0 + y0) % 2.0) + y0;
    let b1 = 2.0 * ((x1 + y1) % 2.0) + y1;
    return (4.0 * b1 + b0 + 0.5) / 16.0;
}

fn encode_target(srgb: vec3<f32>) -> vec3<f32> {
    return select(srgb, srgb_to_linear_approx(srgb), u.target_is_srgb == 1u);
}

fn compute_cover_uv(screen_uv: vec2<f32>, media_res: vec2<f32>) -> vec4<f32> {
    let screen_aspect = u.resolution.x / max(u.resolution.y, 1.0);
    let media_aspect = media_res.x / max(media_res.y, 1.0);
    let uv_scale = select(
        vec2<f32>(screen_aspect / media_aspect, 1.0),
        vec2<f32>(1.0, media_aspect / screen_aspect),
        screen_aspect > media_aspect,
    );
    let cell_uv = clamp((screen_uv - vec2<f32>(0.5)) * uv_scale + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let step_uv = (u.cell_size / u.resolution) * uv_scale;
    return vec4<f32>(cell_uv, step_uv);
}

fn sample_tex_luma(use_prev: bool, uv: vec2<f32>) -> f32 {
    let cuv = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let lin = select(
        textureSampleLevel(media_tex, tex_sampler, cuv, 0.0).rgb,
        textureSampleLevel(prev_tex, tex_sampler, cuv, 0.0).rgb,
        use_prev,
    );
    return srgb_luma(linear_to_srgb(lin));
}

fn sample_tex_avg_lin(use_prev: bool, center_uv: vec2<f32>, step_uv: vec2<f32>) -> vec3<f32> {
    let q = step_uv * 0.25;
    let uv0 = clamp(center_uv + vec2<f32>(-q.x, -q.y), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv1 = clamp(center_uv + vec2<f32>( q.x, -q.y), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv2 = clamp(center_uv + vec2<f32>(-q.x,  q.y), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv3 = clamp(center_uv + vec2<f32>( q.x,  q.y), vec2<f32>(0.0), vec2<f32>(1.0));
    if use_prev {
        let c0 = textureSampleLevel(prev_tex, tex_sampler, uv0, 0.0).rgb;
        let c1 = textureSampleLevel(prev_tex, tex_sampler, uv1, 0.0).rgb;
        let c2 = textureSampleLevel(prev_tex, tex_sampler, uv2, 0.0).rgb;
        let c3 = textureSampleLevel(prev_tex, tex_sampler, uv3, 0.0).rgb;
        return (c0 + c1 + c2 + c3) * 0.25;
    }
    let c0 = textureSampleLevel(media_tex, tex_sampler, uv0, 0.0).rgb;
    let c1 = textureSampleLevel(media_tex, tex_sampler, uv1, 0.0).rgb;
    let c2 = textureSampleLevel(media_tex, tex_sampler, uv2, 0.0).rgb;
    let c3 = textureSampleLevel(media_tex, tex_sampler, uv3, 0.0).rgb;
    return (c0 + c1 + c2 + c3) * 0.25;
}

fn eval_cell(
    use_prev: bool,
    media_res: vec2<f32>,
    screen_uv: vec2<f32>,
    uv_offset: vec2<f32>,
    mode: u32,
) -> CellEval {
    let mapped = compute_cover_uv(screen_uv, media_res);
    let cell_uv = clamp(mapped.xy + uv_offset, vec2<f32>(0.0), vec2<f32>(1.0));
    let step_uv = mapped.zw;

    let avg_lin = sample_tex_avg_lin(use_prev, cell_uv, step_uv);
    let avg_srgb = linear_to_srgb(avg_lin);
    let raw_luma = srgb_luma(avg_srgb);

    // 3x3 Sobel edge pass in perceptual sRGB space.
    let l00 = sample_tex_luma(use_prev, cell_uv + vec2<f32>(-step_uv.x, -step_uv.y));
    let l10 = sample_tex_luma(use_prev, cell_uv + vec2<f32>(0.0, -step_uv.y));
    let l20 = sample_tex_luma(use_prev, cell_uv + vec2<f32>(step_uv.x, -step_uv.y));
    let l01 = sample_tex_luma(use_prev, cell_uv + vec2<f32>(-step_uv.x, 0.0));
    let l21 = sample_tex_luma(use_prev, cell_uv + vec2<f32>(step_uv.x, 0.0));
    let l02 = sample_tex_luma(use_prev, cell_uv + vec2<f32>(-step_uv.x, step_uv.y));
    let l12 = sample_tex_luma(use_prev, cell_uv + vec2<f32>(0.0, step_uv.y));
    let l22 = sample_tex_luma(use_prev, cell_uv + vec2<f32>(step_uv.x, step_uv.y));

    let gx = (-l00 + l20) + 2.0 * (-l01 + l21) + (-l02 + l22);
    let gy = (-l00 - 2.0 * l10 - l20) + (l02 + 2.0 * l12 + l22);
    let edge_mag = sqrt(gx * gx + gy * gy) * 0.22222222;

    let min_n = min(min(min(l00, l10), min(l20, l01)), min(min(l21, l02), min(l12, l22)));
    let max_n = max(max(max(l00, l10), max(l20, l01)), max(max(l21, l02), max(l12, l22)));
    let local_span = max_n - min_n;
    let is_edge = edge_mag >= u.edge_threshold
        && local_span > (u.edge_threshold * 0.85)
        && (raw_luma < 0.80 || edge_mag > max(u.edge_threshold * 1.45, 0.52));

    if raw_luma < u.dark_floor && !is_edge {
        return CellEval(0.0, u.bg_color.rgb, u.bg_color.rgb, raw_luma, 1.0);
    }

    let lifted_luma = pow(clamp(raw_luma, 0.0, 1.0), 0.86);
    let luma = clamp((lifted_luma - 0.5) * u.contrast + 0.5, 0.0, 0.9999);
    let ramp_slot = floor(luma * u.glyph_count);

    let abs_angle = abs(atan2(gy, gx));
    let is_vertical = abs_angle < 0.3926991 || abs_angle > 2.7488936;
    let is_horizontal = abs_angle > 1.1780972 && abs_angle < 1.9634954;
    let diag_slot = select(3.0, 2.0, (gx * gy) > 0.0);
    let edge_offset = select(select(diag_slot, 1.0, is_horizontal), 0.0, is_vertical);
    let glyph_slot = select(ramp_slot, u.glyph_count + edge_offset, is_edge);

    let avg_col_for_target = select(avg_srgb, avg_lin, u.target_is_srgb == 1u);
    let tinted_gain = select(max(luma, 0.15), max(luma, edge_mag), is_edge);
    let tinted_fg = u.tint_color.rgb * select(tinted_gain, pow(tinted_gain, 2.2), u.target_is_srgb == 1u);
    let fg_rgb = select(tinted_fg, avg_col_for_target, mode == 0u);

    let tint_bg_gain = select(lifted_luma, pow(lifted_luma, 2.2), u.target_is_srgb == 1u);
    let bg_tint = select(u.tint_color.rgb * tint_bg_gain, avg_col_for_target, mode == 0u);
    let cell_bg = mix(u.bg_color.rgb, bg_tint, u.bg_blend);

    return CellEval(glyph_slot, fg_rgb, cell_bg, raw_luma, 0.0);
}

fn sample_glyph_mask(glyph_slot: f32, local_uv: vec2<f32>) -> f32 {
    let atlas_dims = vec2<f32>(textureDimensions(glyph_atlas, 0));
    let total_glyphs = u.glyph_count + 4.0;
    let slot_texel_w = max(atlas_dims.x / total_glyphs, 1.0);
    let half_texel = 0.5 / slot_texel_w;
    let clamped_u = clamp(local_uv.x, half_texel, 1.0 - half_texel);
    let clamped_v = clamp(local_uv.y, 0.0, 1.0);
    let atlas_u = (glyph_slot + clamped_u) / total_glyphs;
    let raw_mask = textureSampleLevel(glyph_atlas, tex_sampler, vec2<f32>(atlas_u, clamped_v), 0.0).r;
    let small_cell_mask = pow(clamp(raw_mask * 1.18, 0.0, 1.0), 0.72);
    return select(raw_mask, small_cell_mask, u.cell_size.x <= 6.5);
}

@fragment
fn fs_main(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    let cell_idx = floor(frag_coord.xy / u.cell_size);
    let grid_dims = max(floor(u.resolution / u.cell_size), vec2<f32>(1.0));
    let screen_uv = (cell_idx + vec2<f32>(0.5, 0.5)) * u.cell_size / u.resolution;
    let local_uv = fract(frag_coord.xy / u.cell_size);
    let scanline = 1.0 - u.scanline_strength * (0.5 + 0.5 * sin(frag_coord.y * 3.14159));

    // Fast path when idle or transition is None: sample only incoming media_tex.
    let p = clamp(u.transition_progress, 0.0, 1.0);
    if u.transition_type == 0u || p >= 0.9999 {
        let next_c = eval_cell(false, u.media_resolution, screen_uv, vec2<f32>(0.0), u.color_mode);
        if next_c.is_blank > 0.5 {
            return vec4<f32>(u.bg_color.rgb * scanline, 1.0);
        }
        let mask = sample_glyph_mask(next_c.glyph_slot, local_uv);
        return vec4<f32>(mix(next_c.cell_bg, next_c.fg_rgb, mask) * scanline, 1.0);
    }

    let col_x = cell_idx.x / grid_dims.x;
    let row_y = cell_idx.y / grid_dims.y;
    let cyan_accent = encode_target(vec3<f32>(0.220, 0.741, 0.973));
    let ice_white = encode_target(vec3<f32>(0.878, 0.969, 1.0));
    let emerald_accent = encode_target(vec3<f32>(0.18, 1.0, 0.45));
    let white_accent = encode_target(vec3<f32>(0.97, 0.98, 1.0));
    let split_tint_a = encode_target(vec3<f32>(1.0, 0.25, 0.45));

    var next_uv_off = vec2<f32>(0.0);
    var prev_uv_off = vec2<f32>(0.0);
    var glitch_split = 0.0;

    if u.transition_type == 4u {
        // Radial Shockwave: subtle ~1-cell radial ripple distortion on the ring.
        let aspect = u.resolution.x / max(u.resolution.y, 1.0);
        let max_r = 0.5 * sqrt(aspect * aspect + 1.0);
        let dist = length((screen_uv - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0)) / max_r;
        let ep = p * p * (3.0 - 2.0 * p);
        let ring = 0.14;
        let front = ep * (1.0 + ring);
        let ring_center = front - ring * 0.5;
        let rip = exp(-pow((dist - ring_center) / 0.045, 2.0)) * sin(p * 3.14159265);
        let radial_dir = normalize(screen_uv - vec2<f32>(0.5) + vec2<f32>(0.0001));
        let off = radial_dir * (u.cell_size.x / max(u.resolution.x, 1.0)) * 1.4 * rip;
        next_uv_off = off;
        prev_uv_off = -off * 0.6;
    } else if u.transition_type == 5u {
        // CRT Sweep: micro horizontal jitter along active phosphor row.
        let beam_y = p * 1.12 - 0.06;
        let dist = abs(screen_uv.y - beam_y);
        if dist < 0.045 {
            let jit = (hash11(cell_idx.y + floor(p * 44.0)) - 0.5) * 0.06 * (1.0 - dist / 0.045);
            next_uv_off.x = jit;
            prev_uv_off.x = -jit;
        }
    } else if u.transition_type == 11u {
        // Glitch Slice: stepped horizontal band offsets + subtle RGB split bursts before p=0.88.
        let slice_id = floor(screen_uv.y * 20.0);
        let tick = floor(p * 16.0);
        let rnd = hash11(slice_id * 7.3 + tick * 19.1);
        let active_env = select(0.0, sin((p / 0.88) * 3.14159265), p < 0.88);
        if rnd > 0.62 && active_env > 0.01 {
            let sgn = select(-1.0, 1.0, hash11(slice_id + tick) > 0.5);
            let tear = (rnd - 0.62) * 0.28 * active_env * sgn;
            next_uv_off.x = tear;
            prev_uv_off.x = -tear;
            glitch_split = active_env * clamp((rnd - 0.62) * 2.5, 0.0, 1.0);
        }
    }

    let next_c = eval_cell(false, u.media_resolution, screen_uv, next_uv_off, u.color_mode);
    let prev_c = eval_cell(true, u.prev_media_resolution, screen_uv, prev_uv_off, u.prev_color_mode);

    var use_next = 0.0;
    var frontier_glow = 0.0;
    var bg_glow = 0.0;
    var trough_dim = 1.0;
    var scramble_glyph = false;
    var force_solid_cursor = false;
    var glyph_uv = local_uv;
    var accent_col = cyan_accent;

    if u.transition_type == 1u {
        // 1: ASCII Cascade - organic staggered sine+hash columns, dark trough, 3-stage frontier.
        let wave_off = sin(col_x * 9.424778) * 0.065
            + sin(col_x * 21.9911 + 1.3) * 0.035
            + (hash11(cell_idx.x) - 0.5) * 0.14;
        let col_delay = clamp(0.12 + wave_off, 0.0, 0.24);
        let lp = clamp((p - col_delay) / 0.76, 0.0, 1.0);
        let wave = lp * lp * (3.0 - 2.0 * lp);

        let trail_cells = 9.5;
        let trough_cells = 3.0;
        let total_rows = grid_dims.y + trail_cells + trough_cells;
        let head_row = wave * total_rows - trough_cells;
        let dist_behind = head_row - cell_idx.y;

        if dist_behind < 0.0 {
            if dist_behind > -trough_cells && p > 0.004 {
                let tk = clamp(1.0 + dist_behind / trough_cells, 0.0, 1.0);
                trough_dim = 1.0 - 0.80 * tk * tk;
            }
        } else if dist_behind < 3.0 {
            // Stage 1 (bottom 3 cells): small glowing tip dots growing smoothly into full glyphs.
            let tip_t = clamp(dist_behind / 3.0, 0.0, 1.0);
            use_next = 1.0;
            scramble_glyph = true;
            let inv_scale = mix(2.55, 1.12, tip_t);
            glyph_uv = (local_uv - vec2<f32>(0.5)) * inv_scale + vec2<f32>(0.5);
            accent_col = mix(ice_white, cyan_accent, tip_t * 0.45);
            frontier_glow = mix(1.0, 0.92, tip_t);
            bg_glow = 0.22 * (1.0 - 0.25 * tip_t);
        } else if dist_behind < trail_cells {
            // Stage 2 (next ~6.5 cells): cycling scramble glyphs fading ice-cyan -> truecolor.
            let mid_t = clamp((dist_behind - 3.0) / (trail_cells - 3.0), 0.0, 1.0);
            use_next = 1.0;
            scramble_glyph = mid_t < 0.62;
            accent_col = mix(ice_white, cyan_accent, min(1.0, 0.45 + mid_t * 0.55));
            frontier_glow = pow(1.0 - mid_t, 1.25) * 0.92;
            bg_glow = 0.16 * (1.0 - mid_t);
        } else {
            // Stage 3: locked crisp incoming wallpaper ASCII.
            use_next = 1.0;
        }
    } else if u.transition_type == 2u {
        // 2: Matrix Rain - varied column speeds, bright white-cyan head, emerald/cyan decaying tail.
        let my_delay = hash11(cell_idx.x * 3.1 + 1.0) * 0.26;
        let my_dur = (1.0 - my_delay) * (0.62 + 0.38 * hash11(cell_idx.x + 17.0));
        let lp = clamp((p - my_delay) / max(my_dur, 0.2), 0.0, 1.0);
        let trail_cells = 14.0;
        let trough_cells = 2.0;
        let head_row = lp * (grid_dims.y + trail_cells + trough_cells) - trough_cells;
        let d = head_row - cell_idx.y;

        if d < 0.0 {
            if d > -trough_cells && p > 0.004 {
                let tk = clamp(1.0 + d / trough_cells, 0.0, 1.0);
                trough_dim = 1.0 - 0.65 * tk;
            }
        } else if d < 1.3 {
            use_next = 1.0;
            scramble_glyph = true;
            accent_col = white_accent;
            frontier_glow = 1.0;
            bg_glow = 0.26;
        } else if d < trail_cells {
            let t = clamp((d - 1.3) / (trail_cells - 1.3), 0.0, 1.0);
            use_next = 1.0;
            scramble_glyph = t < 0.78;
            accent_col = mix(mix(cyan_accent, emerald_accent, 0.5), emerald_accent, min(1.0, t * 1.4));
            frontier_glow = pow(1.0 - t, 1.35) * 0.95;
            bg_glow = 0.14 * (1.0 - t);
        } else {
            use_next = 1.0;
        }
    } else if u.transition_type == 3u {
        // 3: Glyph Decode - organic per-cell delay, symbol cycling, crisp lock flash.
        let wave_n = sin(col_x * 6.28318 + row_y * 3.14159) * 0.08;
        let cell_start = clamp(0.06 + col_x * 0.24 + wave_n + hash21(cell_idx) * 0.36, 0.0, 0.66);
        let lp = clamp((p - cell_start) / 0.28, 0.0, 1.0);
        if lp >= 1.0 {
            use_next = 1.0;
        } else if lp > 0.0 {
            if lp < 0.84 {
                use_next = select(0.0, 1.0, lp > 0.45);
                scramble_glyph = true;
                frontier_glow = sin((lp / 0.84) * 3.14159265) * 0.85;
                bg_glow = frontier_glow * 0.14;
            } else {
                // Lock-in highlight flash right as glyph settles.
                let ft = (lp - 0.84) / 0.16;
                use_next = 1.0;
                accent_col = mix(cyan_accent, ice_white, 0.75);
                frontier_glow = sin(ft * 3.14159265) * 0.95;
                bg_glow = frontier_glow * 0.20;
            }
        }
    } else if u.transition_type == 4u {
        // 4: Radial Shockwave - glowing cyan/truecolor crest & smooth inner settle.
        let aspect = u.resolution.x / max(u.resolution.y, 1.0);
        let max_r = 0.5 * sqrt(aspect * aspect + 1.0);
        let dist = length((screen_uv - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0)) / max_r;
        let ep = p * p * (3.0 - 2.0 * p);
        let ring = 0.14;
        let front = ep * (1.0 + ring);
        if dist <= front - ring {
            use_next = 1.0;
        } else if dist <= front {
            let t = clamp((front - dist) / ring, 0.0, 1.0);
            use_next = select(0.0, 1.0, t > 0.42);
            scramble_glyph = t > 0.25 && t < 0.82;
            accent_col = mix(cyan_accent, ice_white, 0.35);
            frontier_glow = pow(sin(t * 3.14159265), 0.85);
            bg_glow = frontier_glow * 0.18;
        }
    } else if u.transition_type == 5u {
        // 5: CRT Sweep - bright horizontal beam + soft vertical phosphor bloom.
        let beam_y = p * 1.12 - 0.06;
        let dy = abs(screen_uv.y - beam_y);
        if screen_uv.y <= beam_y {
            use_next = 1.0;
        }
        if dy < 0.075 {
            let bloom = exp(-pow(dy / 0.026, 2.0));
            accent_col = mix(cyan_accent, white_accent, bloom * 0.75);
            frontier_glow = clamp(bloom, 0.0, 1.0);
            bg_glow = bloom * 0.30;
        }
    } else if u.transition_type == 6u {
        // 6: Luminance Bloom - brightest highlights ignite first with contour halo.
        let thresh = 1.08 - p * 1.18;
        let key = next_c.raw_luma + hash21(cell_idx) * 0.07;
        let halo = exp(-abs(key - thresh) * 28.0) * (1.0 - p * 0.85);
        if p > 0.96 || key >= thresh {
            use_next = 1.0;
            accent_col = mix(cyan_accent, ice_white, 0.5);
            frontier_glow = clamp(halo * 0.95, 0.0, 1.0);
            bg_glow = frontier_glow * 0.22;
        } else if halo > 0.08 {
            trough_dim = 1.0 - 0.35 * halo;
            accent_col = cyan_accent;
            frontier_glow = halo * 0.45;
        }
    } else if u.transition_type == 7u {
        // 7: Ordered Dither - 4x4 Bayer dissolve with brightness pulse on emerging cells.
        let b = bayer4(cell_idx);
        let reveal = clamp((p * 1.12 - b * 0.94) / 0.12, 0.0, 1.0);
        if reveal > 0.0 {
            use_next = 1.0;
            if reveal < 1.0 {
                accent_col = mix(cyan_accent, ice_white, 0.45);
                frontier_glow = sin(reveal * 3.14159265) * 0.78;
                bg_glow = frontier_glow * 0.16;
            }
        }
    } else if u.transition_type == 8u {
        // 8: Diagonal Curtain - 4-cell scramble seam + dark contrast trough ahead.
        let ep = p * p * (3.0 - 2.0 * p);
        let diag = screen_uv.x * 0.65 + screen_uv.y * 0.35;
        let seam_w = max((u.cell_size.x / max(u.resolution.x, 1.0)) * 4.0, 0.045);
        let trough_w = seam_w * 0.7;
        let front = ep * (1.0 + seam_w + trough_w) - trough_w;
        if diag <= front - seam_w {
            use_next = 1.0;
        } else if diag <= front {
            let t = clamp((front - diag) / seam_w, 0.0, 1.0);
            use_next = 1.0;
            scramble_glyph = t < 0.72;
            accent_col = mix(ice_white, cyan_accent, t);
            frontier_glow = pow(1.0 - t, 0.9);
            bg_glow = 0.20 * (1.0 - t);
        } else if diag <= front + trough_w && p > 0.004 {
            let tk = clamp(1.0 - (diag - front) / trough_w, 0.0, 1.0);
            trough_dim = 1.0 - 0.72 * tk;
        }
    } else if u.transition_type == 9u {
        // 9: Typewriter - fast row-by-row sweep with glowing terminal block cursor & fade trail.
        let total = max(grid_dims.x * grid_dims.y, 1.0);
        let idx_norm = (cell_idx.y * grid_dims.x + cell_idx.x) / total;
        let head = p * 1.06;
        if idx_norm <= head - 0.06 {
            use_next = 1.0;
        } else if idx_norm <= head - 0.014 {
            let ft = clamp((idx_norm - (head - 0.06)) / 0.046, 0.0, 1.0);
            use_next = 1.0;
            frontier_glow = ft * 0.80;
            bg_glow = ft * 0.14;
        } else if idx_norm <= head {
            force_solid_cursor = true;
            accent_col = mix(cyan_accent, ice_white, 0.60);
        }
    } else if u.transition_type == 10u {
        // 10: ASCII Blinds - eased horizontal slats with glowing cyan leading edge.
        let ep = p * p * (3.0 - 2.0 * p);
        let band_y = fract(screen_uv.y * 10.0);
        if band_y <= ep {
            use_next = 1.0;
            let d = clamp(1.0 - (ep - band_y) / 0.15, 0.0, 1.0);
            accent_col = mix(cyan_accent, ice_white, d * 0.45);
            frontier_glow = d * (1.0 - ep * 0.85);
            bg_glow = frontier_glow * 0.18;
        }
    } else {
        // 11: Glitch Slice - stepped band reveal + RGB split bursts snapping clean by 0.88.
        let slice_id = floor(screen_uv.y * 20.0);
        let order = hash11(slice_id * 11.3 + 5.0) * 0.68 + screen_uv.y * 0.16;
        if p >= 0.88 || p > order {
            use_next = 1.0;
        }
        if glitch_split > 0.05 {
            scramble_glyph = hash11(slice_id + floor(p * 16.0)) > 0.55;
            accent_col = select(cyan_accent, split_tint_a, hash11(cell_idx.y + floor(p * 20.0)) > 0.5);
            frontier_glow = glitch_split * 0.82;
            bg_glow = glitch_split * 0.15;
        }
    }

    if force_solid_cursor {
        let blink = 0.78 + 0.22 * sin(p * 48.0);
        return vec4<f32>(accent_col * blink * scanline, 1.0);
    }

    var chosen = prev_c;
    if use_next > 0.5 {
        chosen = next_c;
    }

    var slot = chosen.glyph_slot;
    if scramble_glyph {
        let tick = floor(p * 36.0);
        let rand_idx = hash21(cell_idx + vec2<f32>(tick, tick * 1.37));
        slot = floor(rand_idx * max(u.glyph_count, 1.0));
        chosen.is_blank = 0.0;
    }

    let base_fg = chosen.fg_rgb * trough_dim;
    let base_bg = chosen.cell_bg * trough_dim;
    let fg = mix(base_fg, accent_col, frontier_glow);
    let bg = mix(base_bg, accent_col, clamp(bg_glow, 0.0, 0.5));

    if chosen.is_blank > 0.5 && frontier_glow < 0.01 && bg_glow < 0.01 {
        return vec4<f32>(u.bg_color.rgb * trough_dim * scanline, 1.0);
    }

    // Outside scaled glyph local UV (Stage 1 tip dot shrink) falls cleanly to cell bg.
    if glyph_uv.x < 0.0 || glyph_uv.x > 1.0 || glyph_uv.y < 0.0 || glyph_uv.y > 1.0 {
        return vec4<f32>(bg * scanline, 1.0);
    }

    let mask = sample_glyph_mask(slot, glyph_uv);
    let final_rgb = mix(bg, fg, mask) * scanline;
    return vec4<f32>(final_rgb, 1.0);
}
