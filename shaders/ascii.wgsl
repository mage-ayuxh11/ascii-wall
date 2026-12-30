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
    _pad0: f32,
    _pad1: f32,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var media_tex: texture_2d<f32>;
@group(0) @binding(2) var glyph_atlas: texture_2d<f32>;
@group(0) @binding(3) var tex_sampler: sampler;

fn linear_to_srgb(rgb: vec3<f32>) -> vec3<f32> {
    let c = max(rgb, vec3<f32>(0.0));
    let low = c * 12.92;
    let high = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(low, high, c > vec3<f32>(0.0031308));
}

fn srgb_luma(srgb: vec3<f32>) -> f32 {
    return dot(srgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn sample_srgb_luma(uv: vec2<f32>) -> f32 {
    let lin = textureSample(media_tex, tex_sampler, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    return srgb_luma(linear_to_srgb(lin));
}

fn sample_cell_avg_lin(center_uv: vec2<f32>, step_uv: vec2<f32>) -> vec3<f32> {
    let q = step_uv * 0.25;
    let c0 = textureSample(media_tex, tex_sampler, clamp(center_uv + vec2<f32>(-q.x, -q.y), vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    let c1 = textureSample(media_tex, tex_sampler, clamp(center_uv + vec2<f32>( q.x, -q.y), vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    let c2 = textureSample(media_tex, tex_sampler, clamp(center_uv + vec2<f32>(-q.x,  q.y), vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    let c3 = textureSample(media_tex, tex_sampler, clamp(center_uv + vec2<f32>( q.x,  q.y), vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    return (c0 + c1 + c2 + c3) * 0.25;
}

@fragment
fn fs_main(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    let cell_idx = floor(frag_coord.xy / u.cell_size);
    let screen_uv = (cell_idx + vec2<f32>(0.5, 0.5)) * u.cell_size / u.resolution;
    let local_uv = fract(frag_coord.xy / u.cell_size);

    // Aspect-ratio-preserving cover/crop UV mapping so portrait and non-16:9 media never stretch.
    let screen_aspect = u.resolution.x / max(u.resolution.y, 1.0);
    let media_aspect = u.media_resolution.x / max(u.media_resolution.y, 1.0);
    let uv_scale = select(
        vec2<f32>(screen_aspect / media_aspect, 1.0),
        vec2<f32>(1.0, media_aspect / screen_aspect),
        screen_aspect > media_aspect,
    );
    let cell_uv = clamp((screen_uv - vec2<f32>(0.5)) * uv_scale + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let step_uv = (u.cell_size / u.resolution) * uv_scale;

    // 2x2 linear RGB cell averaging avoids single-texel aliasing dots.
    let avg_lin = sample_cell_avg_lin(cell_uv, step_uv);
    let avg_srgb = linear_to_srgb(avg_lin);
    let raw_luma = srgb_luma(avg_srgb);

    // 3x3 Sobel edge pass in perceptual sRGB space (max magnitude sqrt(20) ~= 4.472 -> / 4.5 < 1.0).
    let l00 = sample_srgb_luma(cell_uv + vec2<f32>(-step_uv.x, -step_uv.y));
    let l10 = sample_srgb_luma(cell_uv + vec2<f32>(0.0, -step_uv.y));
    let l20 = sample_srgb_luma(cell_uv + vec2<f32>(step_uv.x, -step_uv.y));
    let l01 = sample_srgb_luma(cell_uv + vec2<f32>(-step_uv.x, 0.0));
    let l21 = sample_srgb_luma(cell_uv + vec2<f32>(step_uv.x, 0.0));
    let l02 = sample_srgb_luma(cell_uv + vec2<f32>(-step_uv.x, step_uv.y));
    let l12 = sample_srgb_luma(cell_uv + vec2<f32>(0.0, step_uv.y));
    let l22 = sample_srgb_luma(cell_uv + vec2<f32>(step_uv.x, step_uv.y));

    let gx = (-l00 + l20) + 2.0 * (-l01 + l21) + (-l02 + l22);
    let gy = (-l00 - 2.0 * l10 - l20) + (l02 + 2.0 * l12 + l22);
    let edge_mag = sqrt(gx * gx + gy * gy) * 0.22222222;

    let min_n = min(min(min(l00, l10), min(l20, l01)), min(min(l21, l02), min(l12, l22)));
    let max_n = max(max(max(l00, l10), max(l20, l01)), max(max(l21, l02), max(l12, l22)));
    let local_span = max_n - min_n;
    // Restrict edge glyphs (| - / \) to strong silhouettes so bright highlight bars stay solid.
    let is_edge = edge_mag >= u.edge_threshold
        && local_span > (u.edge_threshold * 0.85)
        && (raw_luma < 0.80 || edge_mag > max(u.edge_threshold * 1.45, 0.52));

    let scanline = 1.0 - u.scanline_strength * (0.5 + 0.5 * sin(frag_coord.y * 3.14159));

    // Dark-floor threshold in perceptual sRGB space drops near-black areas cleanly to bg_color.
    if raw_luma < u.dark_floor && !is_edge {
        return vec4<f32>(u.bg_color.rgb * scanline, 1.0);
    }

    // Gentle perceptual lift so dark doorways and midtones retain readable glyph texture.
    let lifted_luma = pow(clamp(raw_luma, 0.0, 1.0), 0.86);
    let luma = clamp((lifted_luma - 0.5) * u.contrast + 0.5, 0.0, 0.9999);
    let ramp_slot = floor(luma * u.glyph_count);

    // Map Sobel gradient orientation to trailing edge glyph slots: | (0), - (1), / (2), \ (3).
    let abs_angle = abs(atan2(gy, gx));
    let is_vertical = abs_angle < 0.3926991 || abs_angle > 2.7488936;
    let is_horizontal = abs_angle > 1.1780972 && abs_angle < 1.9634954;
    let diag_slot = select(3.0, 2.0, (gx * gy) > 0.0);
    let edge_offset = select(select(diag_slot, 1.0, is_horizontal), 0.0, is_vertical);
    let glyph_slot = select(ramp_slot, u.glyph_count + edge_offset, is_edge);

    // Clamp local_uv.x inside texel centers of the actual atlas slot width so small cells
    // (e.g. 4x8 or 3x6) do not lose 25-33% of their glyph width while still preventing bleed.
    let atlas_dims = vec2<f32>(textureDimensions(glyph_atlas, 0));
    let total_glyphs = u.glyph_count + 4.0;
    let slot_texel_w = max(atlas_dims.x / total_glyphs, 1.0);
    let half_texel = 0.5 / slot_texel_w;
    let clamped_u = clamp(local_uv.x, half_texel, 1.0 - half_texel);
    let atlas_u = (glyph_slot + clamped_u) / total_glyphs;
    let raw_mask = textureSample(glyph_atlas, tex_sampler, vec2<f32>(atlas_u, local_uv.y)).r;
    // Mild mask contrast/gamma lift for ultra-fine cells so thin strokes (., ', :) stay readable.
    let small_cell_mask = pow(clamp(raw_mask * 1.18, 0.0, 1.0), 0.72);
    let glyph_mask = select(raw_mask, small_cell_mask, u.cell_size.x <= 6.5);

    let avg_col_for_target = select(avg_srgb, avg_lin, u.target_is_srgb == 1u);
    let tinted_gain = select(max(luma, 0.15), max(luma, edge_mag), is_edge);
    let tinted_fg = u.tint_color.rgb * select(tinted_gain, pow(tinted_gain, 2.2), u.target_is_srgb == 1u);
    let fg_rgb = select(tinted_fg, avg_col_for_target, u.color_mode == 0u);

    let tint_bg_gain = select(lifted_luma, pow(lifted_luma, 2.2), u.target_is_srgb == 1u);
    let bg_tint = select(u.tint_color.rgb * tint_bg_gain, avg_col_for_target, u.color_mode == 0u);
    let cell_bg = mix(u.bg_color.rgb, bg_tint, u.bg_blend);

    let out_rgb = mix(cell_bg, fg_rgb, glyph_mask) * scanline;
    return vec4<f32>(out_rgb, 1.0);
}
