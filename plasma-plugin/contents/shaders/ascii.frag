#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 uResolution;
    vec2 uCellSize;
    vec2 uMediaResolution;
    float uGlyphCount;
    float uAtlasSlotWidth;
    float uContrast;
    float uColorMode;
    float uScanlines;
    float uDarkFloor;
    float uEdgeThreshold;
    float uBgBlend;
    vec4 uTintColor;
    vec4 uBgColor;
};

layout(binding = 1) uniform sampler2D uSourceTex;
layout(binding = 2) uniform sampler2D uGlyphAtlas;

vec3 srgb_to_linear(vec3 srgb) {
    vec3 c = clamp(srgb, vec3(0.0), vec3(1.0));
    vec3 low = c / 12.92;
    vec3 high = pow((c + 0.055) / 1.055, vec3(2.4));
    return mix(low, high, greaterThan(c, vec3(0.04045)));
}

vec3 linear_to_srgb(vec3 rgb) {
    vec3 c = max(rgb, vec3(0.0));
    vec3 low = c * 12.92;
    vec3 high = 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055;
    return mix(low, high, greaterThan(c, vec3(0.0031308)));
}

float srgb_luma(vec3 srgb) {
    return dot(srgb, vec3(0.2126, 0.7152, 0.0722));
}

float sample_srgb_luma(vec2 uv) {
    vec3 srgb = texture(uSourceTex, clamp(uv, vec2(0.0), vec2(1.0))).rgb;
    return srgb_luma(srgb);
}

vec3 sample_cell_avg_srgb(vec2 center_uv, vec2 step_uv) {
    vec2 q = step_uv * 0.25;
    vec3 c0 = srgb_to_linear(texture(uSourceTex, clamp(center_uv + vec2(-q.x, -q.y), vec2(0.0), vec2(1.0))).rgb);
    vec3 c1 = srgb_to_linear(texture(uSourceTex, clamp(center_uv + vec2( q.x, -q.y), vec2(0.0), vec2(1.0))).rgb);
    vec3 c2 = srgb_to_linear(texture(uSourceTex, clamp(center_uv + vec2(-q.x,  q.y), vec2(0.0), vec2(1.0))).rgb);
    vec3 c3 = srgb_to_linear(texture(uSourceTex, clamp(center_uv + vec2( q.x,  q.y), vec2(0.0), vec2(1.0))).rgb);
    return linear_to_srgb((c0 + c1 + c2 + c3) * 0.25);
}

void main() {
    vec2 res = max(uResolution, vec2(1.0));
    vec2 cell = max(uCellSize, vec2(1.0));
    vec2 frag_px = qt_TexCoord0 * res;

    vec2 cell_idx = floor(frag_px / cell);
    vec2 screen_uv = (cell_idx + vec2(0.5)) * cell / res;
    vec2 local_uv = fract(frag_px / cell);

    // Aspect-ratio-preserving cover/crop UV mapping so portrait and non-16:9 media never stretch.
    float screen_aspect = res.x / res.y;
    float media_aspect = uMediaResolution.x / max(uMediaResolution.y, 1.0);
    vec2 uv_scale = (screen_aspect > media_aspect)
        ? vec2(1.0, media_aspect / screen_aspect)
        : vec2(screen_aspect / media_aspect, 1.0);
    vec2 cell_uv = clamp((screen_uv - vec2(0.5)) * uv_scale + vec2(0.5), vec2(0.0), vec2(1.0));
    vec2 step_uv = (cell / res) * uv_scale;

    // 2x2 sub-cell average in linear light converted back to perceptual sRGB.
    vec3 avg_srgb = sample_cell_avg_srgb(cell_uv, step_uv);
    float raw_luma = srgb_luma(avg_srgb);

    // 3x3 Sobel edge pass in perceptual sRGB space.
    float l00 = sample_srgb_luma(cell_uv + vec2(-step_uv.x, -step_uv.y));
    float l10 = sample_srgb_luma(cell_uv + vec2(0.0,        -step_uv.y));
    float l20 = sample_srgb_luma(cell_uv + vec2( step_uv.x, -step_uv.y));
    float l01 = sample_srgb_luma(cell_uv + vec2(-step_uv.x,  0.0));
    float l21 = sample_srgb_luma(cell_uv + vec2( step_uv.x,  0.0));
    float l02 = sample_srgb_luma(cell_uv + vec2(-step_uv.x,  step_uv.y));
    float l12 = sample_srgb_luma(cell_uv + vec2(0.0,         step_uv.y));
    float l22 = sample_srgb_luma(cell_uv + vec2( step_uv.x,  step_uv.y));

    float gx = (-l00 + l20) + 2.0 * (-l01 + l21) + (-l02 + l22);
    float gy = (-l00 - 2.0 * l10 - l20) + (l02 + 2.0 * l12 + l22);
    float edge_mag = sqrt(gx * gx + gy * gy) * 0.22222222;

    float min_n = min(min(min(l00, l10), min(l20, l01)), min(min(l21, l02), min(l12, l22)));
    float max_n = max(max(max(l00, l10), max(l20, l01)), max(max(l21, l02), max(l12, l22)));
    float local_span = max_n - min_n;
    bool is_edge = (edge_mag >= uEdgeThreshold)
        && (local_span > uEdgeThreshold * 0.85)
        && (raw_luma < 0.80 || edge_mag > max(uEdgeThreshold * 1.45, 0.52));

    float scanline = 1.0 - uScanlines * (0.5 + 0.5 * sin(frag_px.y * 3.14159));

    if (raw_luma < uDarkFloor && !is_edge) {
        fragColor = vec4(uBgColor.rgb * scanline * qt_Opacity, qt_Opacity);
        return;
    }

    float lifted_luma = pow(clamp(raw_luma, 0.0, 1.0), 0.86);
    float luma = clamp((lifted_luma - 0.5) * uContrast + 0.5, 0.0, 0.9999);
    float ramp_slot = floor(luma * uGlyphCount);

    // Map Sobel gradient orientation to trailing edge glyph slots: | (0), - (1), / (2), \ (3).
    float abs_angle = abs(atan(gy, gx));
    bool is_vertical = (abs_angle < 0.3926991) || (abs_angle > 2.7488936);
    bool is_horizontal = (abs_angle > 1.1780972) && (abs_angle < 1.9634954);
    float diag_slot = ((gx * gy) > 0.0) ? 2.0 : 3.0;
    float edge_offset = is_vertical ? 0.0 : (is_horizontal ? 1.0 : diag_slot);
    float glyph_slot = is_edge ? (uGlyphCount + edge_offset) : ramp_slot;

    // Clamp local_uv.x inside texel centers of the actual atlas slot width (uAtlasSlotWidth = 16.0)
    // so small cells (4x8, 3x6) keep full glyph width without clipping while preventing bleed.
    float total_glyphs = max(uGlyphCount, 1.0) + 4.0;
    float half_texel = 0.5 / max(uAtlasSlotWidth, 1.0);
    float clamped_u = clamp(local_uv.x, half_texel, 1.0 - half_texel);
    float atlas_u = (glyph_slot + clamped_u) / total_glyphs;
    float raw_mask = texture(uGlyphAtlas, vec2(atlas_u, local_uv.y)).r;
    float small_cell_mask = pow(clamp(raw_mask * 1.18, 0.0, 1.0), 0.72);
    float glyph_mask = (cell.x <= 6.5) ? small_cell_mask : raw_mask;

    float tinted_gain = is_edge ? max(luma, edge_mag) : max(luma, 0.15);
    vec3 fg_rgb = (uColorMode < 0.5) ? avg_srgb : (uTintColor.rgb * tinted_gain);

    vec3 bg_tint = (uColorMode < 0.5) ? avg_srgb : (uTintColor.rgb * lifted_luma);
    vec3 cell_bg = mix(uBgColor.rgb, bg_tint, uBgBlend);

    vec3 out_rgb = mix(cell_bg, fg_rgb, glyph_mask) * scanline;
    fragColor = vec4(out_rgb * qt_Opacity, qt_Opacity);
}
