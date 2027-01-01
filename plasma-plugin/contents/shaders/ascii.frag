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
    vec2 uPrevMediaResolution;
    float uTransitionType;
    float uTransitionProgress;
    float uPrevColorMode;
    float uSymbolStyle;
    float uUseCustomCellSize;
};

layout(binding = 1) uniform sampler2D uSourceTex;
layout(binding = 2) uniform sampler2D uGlyphAtlas;
layout(binding = 3) uniform sampler2D uPrevTex;

struct CellEval {
    float glyphSlot;
    vec3 fgRgb;
    vec3 cellBg;
    float rawLuma;
    float isBlank;
};

float srgb_luma(vec3 srgb) {
    return dot(srgb, vec3(0.2126, 0.7152, 0.0722));
}

float hash11(float p) {
    return fract(sin(p * 127.1 + 31.7) * 43758.5453123);
}

float hash21(vec2 p) {
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453123);
}

float bayer4(vec2 cell_idx) {
    float bx = mod(cell_idx.x, 4.0);
    float by = mod(cell_idx.y, 4.0);
    float x0 = mod(floor(bx), 2.0);
    float y0 = mod(floor(by), 2.0);
    float x1 = floor(floor(bx) * 0.5);
    float y1 = floor(floor(by) * 0.5);
    float b0 = 2.0 * mod(x0 + y0, 2.0) + y0;
    float b1 = 2.0 * mod(x1 + y1, 2.0) + y1;
    return (4.0 * b1 + b0 + 0.5) / 16.0;
}

vec2 effective_cell_size(vec2 cell) {
    if (uUseCustomCellSize > 0.5) {
        return vec2(clamp(cell.x, 2.0, 24.0), clamp(cell.y, 2.0, 32.0));
    }
    float w = clamp(cell.x, 4.0, 24.0);
    float h = clamp(cell.y, 8.0, 32.0);
    if (uSymbolStyle >= 1.5 && uSymbolStyle < 2.5) {
        // Braille Dots: Fine 6x12, Normal 8x16, Large 10x20, Bold 12x24.
        float sw = w * 1.5;
        if (w <= 4.0) sw = 6.0;
        else if (w <= 6.0) sw = 6.0 + (w - 4.0) * 2.0;
        else if (w <= 8.0) sw = 10.0 + (w - 6.0);
        float sh = h * 1.5;
        if (h <= 8.0) sh = 12.0;
        else if (h <= 12.0) sh = 12.0 + (h - 8.0) * 2.0;
        else if (h <= 16.0) sh = 20.0 + (h - 12.0);
        return vec2(floor(sw + 0.5), floor(sh + 0.5));
    }
    if (uSymbolStyle >= 2.5 && uSymbolStyle < 3.5) {
        // Pixel Blocks: Fine 6x6, Normal 8x8, Large 10x10, Bold 14x14.
        float b = max(w, h * 0.5);
        float s = clamp(floor(2.0 * b - 2.0 + 0.5), 6.0, 64.0);
        return vec2(s, s);
    }
    return vec2(w, h);
}

vec3 sample_original_cover(bool use_prev, vec2 res, vec2 media_res, vec2 frag_uv, vec2 uv_offset) {
    float screen_aspect = res.x / max(res.y, 1.0);
    float media_aspect = media_res.x / max(media_res.y, 1.0);
    vec2 uv_scale = (screen_aspect > media_aspect)
        ? vec2(1.0, media_aspect / screen_aspect)
        : vec2(screen_aspect / media_aspect, 1.0);
    vec2 uv = clamp((frag_uv - vec2(0.5)) * uv_scale + vec2(0.5) + uv_offset, vec2(0.0), vec2(1.0));
    return use_prev ? texture(uPrevTex, uv).rgb : texture(uSourceTex, uv).rgb;
}

vec4 compute_cover_uv(vec2 res, vec2 cell, vec2 screen_uv, vec2 media_res) {
    float screen_aspect = res.x / max(res.y, 1.0);
    float media_aspect = media_res.x / max(media_res.y, 1.0);
    vec2 uv_scale = (screen_aspect > media_aspect)
        ? vec2(1.0, media_aspect / screen_aspect)
        : vec2(screen_aspect / media_aspect, 1.0);
    vec2 cell_uv = clamp((screen_uv - vec2(0.5)) * uv_scale + vec2(0.5), vec2(0.0), vec2(1.0));
    vec2 step_uv = (cell / res) * uv_scale;
    return vec4(cell_uv, step_uv);
}

vec3 sample_tex_srgb(bool use_prev, vec2 uv) {
    vec2 cuv = clamp(uv, vec2(0.0), vec2(1.0));
    return use_prev ? texture(uPrevTex, cuv).rgb : texture(uSourceTex, cuv).rgb;
}

float sample_tex_luma(bool use_prev, vec2 uv) {
    return srgb_luma(sample_tex_srgb(use_prev, uv));
}

CellEval eval_cell(
    bool use_prev,
    vec2 res,
    vec2 cell,
    vec2 media_res,
    vec2 screen_uv,
    vec2 uv_offset,
    float color_mode
) {
    vec4 mapped = compute_cover_uv(res, cell, screen_uv, media_res);
    vec2 cell_uv = clamp(mapped.xy + uv_offset, vec2(0.0), vec2(1.0));
    vec2 step_uv = mapped.zw;

    // Single center tap on the cell-grid-downsampled ShaderEffectSource FBO avoids
    // redundant sub-cell reads and cross-cell bleed.
    vec3 avg_srgb = sample_tex_srgb(use_prev, cell_uv);
    float raw_luma = srgb_luma(avg_srgb);

    // Fast 4-tap cross gradient (N/S/E/W); only apply ASCII edge glyphs in Classic ASCII mode.
    float gx = 0.0;
    float gy = 0.0;
    float edge_mag = 0.0;
    bool is_edge = false;

    if (uEdgeThreshold < 0.99 && uSymbolStyle < 0.5) {
        float l_n = sample_tex_luma(use_prev, cell_uv + vec2(0.0, -step_uv.y));
        float l_s = sample_tex_luma(use_prev, cell_uv + vec2(0.0,  step_uv.y));
        float l_w = sample_tex_luma(use_prev, cell_uv + vec2(-step_uv.x, 0.0));
        float l_e = sample_tex_luma(use_prev, cell_uv + vec2( step_uv.x, 0.0));

        gx = l_e - l_w;
        gy = l_s - l_n;
        edge_mag = min(sqrt(gx * gx + gy * gy) * 0.85, 1.0);

        float min_n = min(min(l_n, l_s), min(l_w, l_e));
        float max_n = max(max(l_n, l_s), max(l_w, l_e));
        float local_span = max_n - min_n;
        is_edge = (edge_mag >= max(uEdgeThreshold * 1.18, 0.34))
            && (local_span > max(uEdgeThreshold * 1.05, 0.28))
            && (raw_luma < 0.72 || edge_mag > 0.58);
    }

    if (raw_luma < uDarkFloor && !is_edge) {
        return CellEval(0.0, uBgColor.rgb, uBgColor.rgb, raw_luma, 1.0);
    }

    bool is_blocks = (uSymbolStyle >= 2.5 && uSymbolStyle < 3.5);
    float gamma_exp = is_blocks ? 0.84 : 0.90;
    float contrast_boost = is_blocks ? 1.10 : 1.0;
    float lifted_luma = pow(clamp(raw_luma, 0.0, 1.0), gamma_exp);
    float luma = clamp((lifted_luma - 0.5) * (uContrast * contrast_boost) + 0.5, 0.0, 0.9999);
    float ramp_slot = floor(luma * uGlyphCount);

    float abs_angle = abs(atan(gy, gx));
    bool is_vertical = (abs_angle < 0.3926991) || (abs_angle > 2.7488936);
    bool is_horizontal = (abs_angle > 1.1780972) && (abs_angle < 1.9634954);
    float diag_slot = ((gx * gy) > 0.0) ? 2.0 : 3.0;
    float edge_offset = is_vertical ? 0.0 : (is_horizontal ? 1.0 : diag_slot);
    float glyph_slot = is_edge ? (uGlyphCount + edge_offset) : ramp_slot;

    float tinted_gain = is_edge ? max(luma, edge_mag) : max(luma, 0.12);
    vec3 fg_rgb = (color_mode < 0.5) ? avg_srgb : (uTintColor.rgb * tinted_gain);

    vec3 bg_tint = (color_mode < 0.5) ? avg_srgb : (uTintColor.rgb * lifted_luma);
    vec3 cell_bg = mix(uBgColor.rgb, bg_tint, uBgBlend);

    return CellEval(glyph_slot, fg_rgb, cell_bg, raw_luma, 0.0);
}

float sample_glyph_mask(float glyph_slot, vec2 local_uv, vec2 cell) {
    float total_glyphs = max(uGlyphCount, 1.0) + 4.0;
    float half_texel = 0.5 / max(uAtlasSlotWidth, 1.0);
    float clamped_u = clamp(local_uv.x, half_texel, 1.0 - half_texel);
    float clamped_v = clamp(local_uv.y, 0.0, 1.0);
    float atlas_u = (glyph_slot + clamped_u) / total_glyphs;
    float raw_mask = texture(uGlyphAtlas, vec2(atlas_u, clamped_v)).r;
    float small_cell_mask = pow(clamp(raw_mask * 1.22, 0.0, 1.0), 0.76);
    return (cell.x <= 6.5) ? small_cell_mask : raw_mask;
}

float sample_pixel_block_mask(float glyph_slot, vec2 local_uv) {
    int level = int(clamp(floor(glyph_slot + 0.5), 0.0, 4.0));
    if (level <= 0) return 0.08;
    if (level >= 4) return 1.0;
    int bx = int(floor(clamp(local_uv.x, 0.0, 0.9999) * 2.0));
    int by = int(floor(clamp(local_uv.y, 0.0, 0.9999) * 2.0));
    if (level == 1) return (bx == 0 && by == 0) ? 1.0 : 0.15;
    if (level == 2) return (((bx + by) & 1) == 0) ? 1.0 : 0.32;
    return !(bx == 1 && by == 1) ? 1.0 : 0.45;
}

float braille_2x4_threshold(float col, float row) {
    int idx = int(row) * 2 + int(col);
    if (idx == 0) return 0.12;
    if (idx == 1) return 0.52;
    if (idx == 2) return 0.72;
    if (idx == 3) return 0.32;
    if (idx == 4) return 0.22;
    if (idx == 5) return 0.62;
    if (idx == 6) return 0.82;
    return 0.42;
}

float sample_braille_mask(
    bool use_prev,
    vec2 res,
    vec2 cell,
    vec2 media_res,
    vec2 screen_uv,
    vec2 uv_offset,
    vec2 local_uv,
    bool scramble,
    vec2 cell_idx,
    float p
) {
    float col = floor(clamp(local_uv.x, 0.0, 0.9999) * 2.0);
    float row = floor(clamp(local_uv.y, 0.0, 0.9999) * 4.0);
    bool dot_on = false;
    if (scramble) {
        float tick = floor(p * 36.0);
        dot_on = hash21(cell_idx * 3.1 + vec2(col + tick, row + tick * 1.37)) > 0.45;
    } else {
        vec4 mapped = compute_cover_uv(res, cell, screen_uv, media_res);
        vec2 cell_uv = clamp(mapped.xy + uv_offset, vec2(0.0), vec2(1.0));
        vec2 sub_off = (vec2(col + 0.5, row + 0.5) / vec2(2.0, 4.0) - vec2(0.5)) * mapped.zw;
        float sub_luma = sample_tex_luma(use_prev, cell_uv + sub_off);
        float lifted = pow(clamp(sub_luma, 0.0, 1.0), 0.88);
        float adj = clamp((lifted - 0.5) * uContrast + 0.5, 0.0, 1.0);
        float dither = (bayer4(cell_idx) - 0.5) * 0.08;
        dot_on = (sub_luma >= uDarkFloor) && (adj > clamp(braille_2x4_threshold(col, row) + dither, 0.05, 0.92));
    }
    vec2 sub_local = fract(clamp(local_uv, vec2(0.0), vec2(0.9999)) * vec2(2.0, 4.0)) - vec2(0.5);
    float dist = length(sub_local);
    float dot_shape = 1.0 - smoothstep(0.22, 0.33, dist);
    return dot_on ? dot_shape : 0.0;
}

float eval_style_mask(
    bool use_prev,
    vec2 res,
    vec2 cell,
    vec2 media_res,
    vec2 screen_uv,
    vec2 uv_offset,
    float glyph_slot,
    vec2 local_uv,
    bool scramble,
    vec2 cell_idx,
    float p
) {
    if (uSymbolStyle > 1.5 && uSymbolStyle < 2.5) {
        return sample_braille_mask(use_prev, res, cell, media_res, screen_uv, uv_offset, local_uv, scramble, cell_idx, p);
    }
    if (uSymbolStyle >= 2.5 && uSymbolStyle < 3.5) {
        return sample_pixel_block_mask(glyph_slot, local_uv);
    }
    return sample_glyph_mask(glyph_slot, local_uv, cell);
}

void main() {
    vec2 res = max(uResolution, vec2(1.0));
    vec2 cell = effective_cell_size(uCellSize);
    vec2 frag_px = qt_TexCoord0 * res;

    vec2 cell_idx = floor(frag_px / cell);
    vec2 grid_dims = max(floor(res / cell), vec2(1.0));
    vec2 screen_uv = (cell_idx + vec2(0.5)) * cell / res;
    vec2 local_uv = fract(frag_px / cell);
    float scanline = 1.0 - uScanlines * (0.5 + 0.5 * sin(frag_px.y * 3.14159));

    bool is_braille = (uSymbolStyle > 1.5) && (uSymbolStyle < 2.5);
    bool is_original = (uSymbolStyle >= 3.5);
    float p = clamp(uTransitionProgress, 0.0, 1.0);
    if (uTransitionType < 0.5 || p >= 0.999) {
        if (is_original) {
            vec3 orig_rgb = sample_original_cover(false, res, uMediaResolution, qt_TexCoord0, vec2(0.0));
            fragColor = vec4(orig_rgb * qt_Opacity, qt_Opacity);
            return;
        }
        CellEval next_c = eval_cell(false, res, cell, uMediaResolution, screen_uv, vec2(0.0), uColorMode);
        if (next_c.isBlank > 0.5 && !is_braille) {
            fragColor = vec4(uBgColor.rgb * scanline * qt_Opacity, qt_Opacity);
            return;
        }
        float mask = eval_style_mask(
            false,
            res,
            cell,
            uMediaResolution,
            screen_uv,
            vec2(0.0),
            next_c.glyphSlot,
            local_uv,
            false,
            cell_idx,
            p
        );
        vec3 out_rgb = mix(next_c.cellBg, next_c.fgRgb, mask) * scanline;
        fragColor = vec4(out_rgb * qt_Opacity, qt_Opacity);
        return;
    }

    float col_x = cell_idx.x / grid_dims.x;
    float row_y = cell_idx.y / grid_dims.y;
    vec3 cyan_accent = vec3(0.220, 0.741, 0.973);
    vec3 ice_white = vec3(0.878, 0.969, 1.0);
    vec3 emerald_accent = vec3(0.18, 1.0, 0.45);
    vec3 white_accent = vec3(0.97, 0.98, 1.0);
    vec3 split_tint_a = vec3(1.0, 0.25, 0.45);

    vec2 next_uv_off = vec2(0.0);
    vec2 prev_uv_off = vec2(0.0);
    float glitch_split = 0.0;
    float ttype = floor(uTransitionType + 0.5);

    if (abs(ttype - 4.0) < 0.1) {
        float aspect = res.x / res.y;
        float max_r = 0.5 * sqrt(aspect * aspect + 1.0);
        float dist = length((screen_uv - vec2(0.5)) * vec2(aspect, 1.0)) / max_r;
        float ep = p * p * (3.0 - 2.0 * p);
        float ring = 0.14;
        float front = ep * (1.0 + ring);
        float ring_center = front - ring * 0.5;
        float rip = exp(-pow((dist - ring_center) / 0.045, 2.0)) * sin(p * 3.14159265);
        vec2 radial_dir = normalize(screen_uv - vec2(0.5) + vec2(0.0001));
        vec2 off = radial_dir * (cell.x / res.x) * 1.4 * rip;
        next_uv_off = off;
        prev_uv_off = -off * 0.6;
    } else if (abs(ttype - 5.0) < 0.1) {
        float beam_y = p * 1.12 - 0.06;
        float dist = abs(screen_uv.y - beam_y);
        if (dist < 0.045) {
            float jit = (hash11(cell_idx.y + floor(p * 44.0)) - 0.5) * 0.06 * (1.0 - dist / 0.045);
            next_uv_off.x = jit;
            prev_uv_off.x = -jit;
        }
    } else if (abs(ttype - 11.0) < 0.1) {
        float slice_id = floor(screen_uv.y * 20.0);
        float tick = floor(p * 16.0);
        float rnd = hash11(slice_id * 7.3 + tick * 19.1);
        float active_env = (p < 0.88) ? sin((p / 0.88) * 3.14159265) : 0.0;
        if (rnd > 0.62 && active_env > 0.01) {
            float sgn = (hash11(slice_id + tick) > 0.5) ? 1.0 : -1.0;
            float tear = (rnd - 0.62) * 0.28 * active_env * sgn;
            next_uv_off.x = tear;
            prev_uv_off.x = -tear;
            glitch_split = active_env * clamp((rnd - 0.62) * 2.5, 0.0, 1.0);
        }
    }

    CellEval next_c = eval_cell(false, res, cell, uMediaResolution, screen_uv, next_uv_off, uColorMode);
    CellEval prev_c = eval_cell(true, res, cell, uPrevMediaResolution, screen_uv, prev_uv_off, uPrevColorMode);

    bool use_next = false;
    float frontier_glow = 0.0;
    float bg_glow = 0.0;
    float trough_dim = 1.0;
    bool scramble_glyph = false;
    bool force_solid_cursor = false;
    vec2 glyph_uv = local_uv;
    vec3 accent_col = cyan_accent;

    if (ttype < 1.5) {
        // 1: ASCII Cascade
        float wave_off = sin(col_x * 9.424778) * 0.065
            + sin(col_x * 21.9911 + 1.3) * 0.035
            + (hash11(cell_idx.x) - 0.5) * 0.14;
        float col_delay = clamp(0.12 + wave_off, 0.0, 0.24);
        float lp = clamp((p - col_delay) / 0.76, 0.0, 1.0);
        float wave = lp * lp * (3.0 - 2.0 * lp);

        float trail_cells = 9.5;
        float trough_cells = 3.0;
        float total_rows = grid_dims.y + trail_cells + trough_cells;
        float head_row = wave * total_rows - trough_cells;
        float dist_behind = head_row - cell_idx.y;

        if (dist_behind < 0.0) {
            if (dist_behind > -trough_cells && p > 0.004) {
                float tk = clamp(1.0 + dist_behind / trough_cells, 0.0, 1.0);
                trough_dim = 1.0 - 0.80 * tk * tk;
            }
        } else if (dist_behind < 3.0) {
            float tip_t = clamp(dist_behind / 3.0, 0.0, 1.0);
            use_next = true;
            scramble_glyph = true;
            float inv_scale = mix(2.55, 1.12, tip_t);
            glyph_uv = (local_uv - vec2(0.5)) * inv_scale + vec2(0.5);
            accent_col = mix(ice_white, cyan_accent, tip_t * 0.45);
            frontier_glow = mix(1.0, 0.92, tip_t);
            bg_glow = 0.22 * (1.0 - 0.25 * tip_t);
        } else if (dist_behind < trail_cells) {
            float mid_t = clamp((dist_behind - 3.0) / (trail_cells - 3.0), 0.0, 1.0);
            use_next = true;
            scramble_glyph = (mid_t < 0.62);
            accent_col = mix(ice_white, cyan_accent, min(1.0, 0.45 + mid_t * 0.55));
            frontier_glow = pow(1.0 - mid_t, 1.25) * 0.92;
            bg_glow = 0.16 * (1.0 - mid_t);
        } else {
            use_next = true;
        }
    } else if (ttype < 2.5) {
        // 2: Matrix Rain
        float my_delay = hash11(cell_idx.x * 3.1 + 1.0) * 0.26;
        float my_dur = (1.0 - my_delay) * (0.62 + 0.38 * hash11(cell_idx.x + 17.0));
        float lp = clamp((p - my_delay) / max(my_dur, 0.2), 0.0, 1.0);
        float trail_cells = 14.0;
        float trough_cells = 2.0;
        float head_row = lp * (grid_dims.y + trail_cells + trough_cells) - trough_cells;
        float d = head_row - cell_idx.y;

        if (d < 0.0) {
            if (d > -trough_cells && p > 0.004) {
                float tk = clamp(1.0 + d / trough_cells, 0.0, 1.0);
                trough_dim = 1.0 - 0.65 * tk;
            }
        } else if (d < 1.3) {
            use_next = true;
            scramble_glyph = true;
            accent_col = white_accent;
            frontier_glow = 1.0;
            bg_glow = 0.26;
        } else if (d < trail_cells) {
            float t = clamp((d - 1.3) / (trail_cells - 1.3), 0.0, 1.0);
            use_next = true;
            scramble_glyph = (t < 0.78);
            accent_col = mix(mix(cyan_accent, emerald_accent, 0.5), emerald_accent, min(1.0, t * 1.4));
            frontier_glow = pow(1.0 - t, 1.35) * 0.95;
            bg_glow = 0.14 * (1.0 - t);
        } else {
            use_next = true;
        }
    } else if (ttype < 3.5) {
        // 3: Glyph Decode
        float wave_n = sin(col_x * 6.28318 + row_y * 3.14159) * 0.08;
        float cell_start = clamp(0.06 + col_x * 0.24 + wave_n + hash21(cell_idx) * 0.36, 0.0, 0.66);
        float lp = clamp((p - cell_start) / 0.28, 0.0, 1.0);
        if (lp >= 1.0) {
            use_next = true;
        } else if (lp > 0.0) {
            if (lp < 0.84) {
                use_next = (lp > 0.45);
                scramble_glyph = true;
                frontier_glow = sin((lp / 0.84) * 3.14159265) * 0.85;
                bg_glow = frontier_glow * 0.14;
            } else {
                float ft = (lp - 0.84) / 0.16;
                use_next = true;
                accent_col = mix(cyan_accent, ice_white, 0.75);
                frontier_glow = sin(ft * 3.14159265) * 0.95;
                bg_glow = frontier_glow * 0.20;
            }
        }
    } else if (ttype < 4.5) {
        // 4: Radial Shockwave
        float aspect = res.x / res.y;
        float max_r = 0.5 * sqrt(aspect * aspect + 1.0);
        float dist = length((screen_uv - vec2(0.5)) * vec2(aspect, 1.0)) / max_r;
        float ep = p * p * (3.0 - 2.0 * p);
        float ring = 0.14;
        float front = ep * (1.0 + ring);
        if (dist <= front - ring) {
            use_next = true;
        } else if (dist <= front) {
            float t = clamp((front - dist) / ring, 0.0, 1.0);
            use_next = (t > 0.42);
            scramble_glyph = (t > 0.25 && t < 0.82);
            accent_col = mix(cyan_accent, ice_white, 0.35);
            frontier_glow = pow(sin(t * 3.14159265), 0.85);
            bg_glow = frontier_glow * 0.18;
        }
    } else if (ttype < 5.5) {
        // 5: CRT Sweep
        float beam_y = p * 1.12 - 0.06;
        float dy = abs(screen_uv.y - beam_y);
        if (screen_uv.y <= beam_y) {
            use_next = true;
        }
        if (dy < 0.075) {
            float bloom = exp(-pow(dy / 0.026, 2.0));
            accent_col = mix(cyan_accent, white_accent, bloom * 0.75);
            frontier_glow = clamp(bloom, 0.0, 1.0);
            bg_glow = bloom * 0.30;
        }
    } else if (ttype < 6.5) {
        // 6: Luminance Bloom
        float thresh = 1.08 - p * 1.18;
        float key = next_c.rawLuma + hash21(cell_idx) * 0.07;
        float halo = exp(-abs(key - thresh) * 28.0) * (1.0 - p * 0.85);
        if (p > 0.96 || key >= thresh) {
            use_next = true;
            accent_col = mix(cyan_accent, ice_white, 0.5);
            frontier_glow = clamp(halo * 0.95, 0.0, 1.0);
            bg_glow = frontier_glow * 0.22;
        } else if (halo > 0.08) {
            trough_dim = 1.0 - 0.35 * halo;
            accent_col = cyan_accent;
            frontier_glow = halo * 0.45;
        }
    } else if (ttype < 7.5) {
        // 7: Ordered Dither
        float b = bayer4(cell_idx);
        float reveal = clamp((p * 1.12 - b * 0.94) / 0.12, 0.0, 1.0);
        if (reveal > 0.0) {
            use_next = true;
            if (reveal < 1.0) {
                accent_col = mix(cyan_accent, ice_white, 0.45);
                frontier_glow = sin(reveal * 3.14159265) * 0.78;
                bg_glow = frontier_glow * 0.16;
            }
        }
    } else if (ttype < 8.5) {
        // 8: Diagonal Curtain
        float ep = p * p * (3.0 - 2.0 * p);
        float diag = screen_uv.x * 0.65 + screen_uv.y * 0.35;
        float seam_w = max((cell.x / res.x) * 4.0, 0.045);
        float trough_w = seam_w * 0.7;
        float front = ep * (1.0 + seam_w + trough_w) - trough_w;
        if (diag <= front - seam_w) {
            use_next = true;
        } else if (diag <= front) {
            float t = clamp((front - diag) / seam_w, 0.0, 1.0);
            use_next = true;
            scramble_glyph = (t < 0.72);
            accent_col = mix(ice_white, cyan_accent, t);
            frontier_glow = pow(1.0 - t, 0.9);
            bg_glow = 0.20 * (1.0 - t);
        } else if (diag <= front + trough_w && p > 0.004) {
            float tk = clamp(1.0 - (diag - front) / trough_w, 0.0, 1.0);
            trough_dim = 1.0 - 0.72 * tk;
        }
    } else if (ttype < 9.5) {
        // 9: Typewriter
        float total = max(grid_dims.x * grid_dims.y, 1.0);
        float idx_norm = (cell_idx.y * grid_dims.x + cell_idx.x) / total;
        float head = p * 1.06;
        if (idx_norm <= head - 0.06) {
            use_next = true;
        } else if (idx_norm <= head - 0.014) {
            float ft = clamp((idx_norm - (head - 0.06)) / 0.046, 0.0, 1.0);
            use_next = true;
            frontier_glow = ft * 0.80;
            bg_glow = ft * 0.14;
        } else if (idx_norm <= head) {
            force_solid_cursor = true;
            accent_col = mix(cyan_accent, ice_white, 0.60);
        }
    } else if (ttype < 10.5) {
        // 10: ASCII Blinds
        float ep = p * p * (3.0 - 2.0 * p);
        float band_y = fract(screen_uv.y * 10.0);
        if (band_y <= ep) {
            use_next = true;
            float d = clamp(1.0 - (ep - band_y) / 0.15, 0.0, 1.0);
            accent_col = mix(cyan_accent, ice_white, d * 0.45);
            frontier_glow = d * (1.0 - ep * 0.85);
            bg_glow = frontier_glow * 0.18;
        }
    } else {
        // 11: Glitch Slice
        float slice_id = floor(screen_uv.y * 20.0);
        float order = hash11(slice_id * 11.3 + 5.0) * 0.68 + screen_uv.y * 0.16;
        if (p >= 0.88 || p > order) {
            use_next = true;
        }
        if (glitch_split > 0.05) {
            scramble_glyph = (hash11(slice_id + floor(p * 16.0)) > 0.55);
            accent_col = (hash11(cell_idx.y + floor(p * 20.0)) > 0.5) ? split_tint_a : cyan_accent;
            frontier_glow = glitch_split * 0.82;
            bg_glow = glitch_split * 0.15;
        }
    }

    if (force_solid_cursor) {
        float blink = 0.78 + 0.22 * sin(p * 48.0);
        fragColor = vec4(accent_col * blink * scanline * qt_Opacity, qt_Opacity);
        return;
    }

    if (use_next && is_original) {
        vec3 next_orig = sample_original_cover(false, res, uMediaResolution, qt_TexCoord0, next_uv_off);
        float frontier_tint = scramble_glyph ? clamp(frontier_glow + 0.35, 0.0, 1.0) : (frontier_glow * 0.85);
        vec3 final_orig = mix(next_orig * trough_dim, accent_col, frontier_tint);
        fragColor = vec4(final_orig * qt_Opacity, qt_Opacity);
        return;
    }

    CellEval chosen = use_next ? next_c : prev_c;
    float slot = chosen.glyphSlot;
    if (scramble_glyph) {
        float tick = floor(p * 36.0);
        float rand_idx = hash21(cell_idx + vec2(tick, tick * 1.37));
        slot = floor(rand_idx * max(uGlyphCount, 1.0));
        chosen.isBlank = 0.0;
    }

    vec3 base_fg = chosen.fgRgb * trough_dim;
    vec3 base_bg = chosen.cellBg * trough_dim;
    vec3 fg = mix(base_fg, accent_col, frontier_glow);
    vec3 bg = mix(base_bg, accent_col, clamp(bg_glow, 0.0, 0.5));

    if (chosen.isBlank > 0.5 && frontier_glow < 0.01 && bg_glow < 0.01) {
        fragColor = vec4(uBgColor.rgb * trough_dim * scanline * qt_Opacity, qt_Opacity);
        return;
    }

    if (glyph_uv.x < 0.0 || glyph_uv.x > 1.0 || glyph_uv.y < 0.0 || glyph_uv.y > 1.0) {
        fragColor = vec4(bg * scanline * qt_Opacity, qt_Opacity);
        return;
    }

    float mask = eval_style_mask(
        use_next,
        res,
        cell,
        use_next ? uMediaResolution : uPrevMediaResolution,
        screen_uv,
        use_next ? next_uv_off : prev_uv_off,
        slot,
        glyph_uv,
        scramble_glyph,
        cell_idx,
        p
    );
    vec3 final_rgb = mix(bg, fg, mask) * scanline;
    fragColor = vec4(final_rgb * qt_Opacity, qt_Opacity);
}
