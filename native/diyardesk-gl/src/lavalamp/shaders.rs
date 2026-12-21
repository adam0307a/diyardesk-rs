//! OpenGL 3.3 Core shaders for the `lavalamp` (Interactive Neon Lava Lamps) theme.
//! Fully compatible with automatic GLSL 330 -> 300 ES translation on Android/GLES.

/// Main real-time metaball lava lamp shader:
/// - Smooth-union inverse-fourth anisotropic ellipsoid field (exact analytical gradient)
/// - Bottom-lit incandescent subsurface wax scattering with hot core & waxy rim depth
/// - Tapered glass cylinder Fresnel edges & vertical specular reflections
/// - Outer ambient neon wall bounce on pure obsidian black backdrop
/// - Click pressure ripple distortion, rising micro-bubbles & cursor heat halo
/// - Guaranteed opaque output (`alpha == 1.0`) with subtle anti-banding dithering
pub const LAVALAMP_FRAG: &str = r#"#version 330 core
in vec2 v_uv;
out vec4 fragColor;

uniform vec2 u_res;            // physical px (w, h)
uniform float u_time;
uniform int u_layout;          // 0 = quartet, 1 = trio, 2 = single wide, 3 = full-screen fluid
uniform int u_low_mode;

uniform int u_lamp_count;
uniform int u_blob_count;
uniform int u_drop_count;
uniform int u_bubble_count;
uniform int u_ripple_count;

uniform float u_heat;          // 0.3 .. 2.0
uniform float u_glow;          // 0.0 .. 2.0
uniform float u_glass;         // 0.0 .. 1.5
uniform float u_pointer_glow;  // 0.0 .. 1.5

uniform vec4 u_pointer;        // (world_x, world_y, active, down)
uniform vec4 u_lamps[4];       // (center_x, half_w, surge, phase)
uniform vec4 u_col_body[4];    // cool/mid saturated wax color (rgb)
uniform vec4 u_col_hot[4];     // heated underside / mid-hot glow color (rgb)
uniform vec4 u_col_core[4];    // incandescent near-white heater core color (rgb)

uniform vec4 u_blobs_a[40];    // (x, y, rx, ry)
uniform vec4 u_blobs_b[40];    // (cos_a, sin_a, lamp_idx, heat_flash)
uniform vec4 u_drops[24];      // (x, y, r, lamp_idx)
uniform vec4 u_bubbles[20];    // (x, y, r, lamp_idx)
uniform vec4 u_ripples[8];     // (x, y, radius, strength)

float hash21(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float waist_factor(float y) {
    float yc = clamp(y, 0.0, 1.0);
    return 1.0 + 0.065 * sin(yc * 3.14159265) - 0.055 * smoothstep(0.45, 1.0, yc);
}

void main() {
    float aspect = u_res.x / max(u_res.y, 1.0);
    float px_world = 1.0 / max(u_res.y, 1.0);
    vec2 p0 = vec2(v_uv.x * aspect, v_uv.y);

    // Subtle expanding pressure-wave refraction from clicks
    vec2 disp = vec2(0.0);
    float ripple_ring_glow = 0.0;
    vec3 ripple_tint = vec3(0.0);
    for (int i = 0; i < 8; i++) {
        if (i >= u_ripple_count) break;
        vec4 rp = u_ripples[i];
        vec2 dv = p0 - rp.xy;
        float dist = length(dv);
        float diff = dist - rp.z;
        float env = exp(-(diff * diff) / 0.0028) * rp.w;
        if (dist > 0.0005 && env > 0.001) {
            vec2 dir = dv / dist;
            float wave = sin(diff * 62.0);
            disp += dir * wave * env * 0.015;
            float crest = exp(-(diff * diff) / 0.00038) * rp.w;
            ripple_ring_glow += crest;
        }
    }
    vec2 p = p0 + disp;

    // Pure obsidian base matching the video void
    vec3 col = vec3(0.002, 0.002, 0.005);

    // Subtle ambient wall bounce on far outer left/right (echoes the video studio glow)
    if (u_layout != 3 && u_glow > 0.01) {
        int lc = max(u_lamp_count, 1);
        float left_edge = u_lamps[0].x - u_lamps[0].y;
        float right_edge = u_lamps[lc - 1].x + u_lamps[lc - 1].y;
        float dl = max(0.0, left_edge - p0.x);
        float dr = max(0.0, p0.x - right_edge);
        float vfade = exp(-pow((p0.y - 0.16) / 0.54, 2.0));
        float vfade_top = 0.22 * exp(-pow((p0.y - 0.96) / 0.20, 2.0));
        float ambient_l = exp(-dl * dl * 24.0) * (vfade + vfade_top);
        float ambient_r = exp(-dr * dr * 24.0) * (vfade + vfade_top);
        float gap_glow = 0.0;
        vec3 gap_col = vec3(0.0);
        for (int l = 0; l < 4; l++) {
            if (l >= lc) break;
            float ed = max(0.0, abs(p0.x - u_lamps[l].x) - u_lamps[l].y * waist_factor(p0.y));
            float sg = exp(-ed * ed * 72.0) * (0.28 + 0.72 * exp(-p0.y * 2.2));
            float sg_surge = sg * (1.0 + u_lamps[l].z * 0.5);
            gap_glow += sg_surge;
            gap_col += u_col_body[l].rgb * sg_surge;
        }
        if (left_edge > 0.02) {
            col += u_col_body[0].rgb * ambient_l * 0.13 * u_glow;
            col += u_col_hot[0].rgb * ambient_l * (0.035 + 0.045 * u_lamps[0].z) * u_glow;
        }
        if (right_edge < aspect - 0.02) {
            col += u_col_body[lc - 1].rgb * ambient_r * 0.13 * u_glow;
            col += u_col_hot[lc - 1].rgb * ambient_r * (0.035 + 0.045 * u_lamps[lc - 1].z) * u_glow;
        }
        col += gap_col * 0.048 * u_glow;
        ripple_tint = (gap_glow > 0.001) ? (gap_col / gap_glow) : u_col_hot[0].rgb;
    } else if (u_layout == 3) {
        // Deep OLED obsidian-indigo backdrop for Full-Screen Fluid mode
        col = vec3(0.004, 0.003, 0.009) + vec3(0.012, 0.005, 0.018) * (1.0 - p0.y);
        ripple_tint = u_col_hot[0].rgb;
    }

    const float THRESH = 0.82;
    const float EPS = 0.085;

    if (u_layout != 3) {
        // Select nearest lamp column so each pixel evaluates at most one tube's metaball field
        int sel = 0;
        float best_dist = 999.0;
        int lc = max(u_lamp_count, 1);
        for (int l = 0; l < 4; l++) {
            if (l >= lc) break;
            float dcol = abs(p0.x - u_lamps[l].x) / max(u_lamps[l].y * waist_factor(p0.y), 0.001);
            if (dcol < best_dist) {
                best_dist = dcol;
                sel = l;
            }
        }

        vec4 lp = u_lamps[sel];
        float cx = lp.x;
        float hw = lp.y * waist_factor(p.y);
        float surge = lp.z;
        float phase = lp.w;
        float nx = (p.x - cx) / max(hw, 0.001);
        float an_x = abs(nx);

        float hw0 = lp.y * waist_factor(p0.y);
        float nx0 = (p0.x - cx) / max(hw0, 0.001);
        float an_x0 = abs(nx0);

        float aa_edge = max(px_world * 1.6 / max(hw0, 0.001), 0.006);
        float glass_mask = 1.0 - smoothstep(1.0 - aa_edge, 1.0 + aa_edge, an_x0);

        vec3 c_body = u_col_body[sel].rgb;
        vec3 c_hot = u_col_hot[sel].rgb;
        vec3 c_core = u_col_core[sel].rgb;

        if (an_x0 < 1.24) {
            float field = 0.0;
            vec2 grad = vec2(0.0);
            float flash_acc = 0.0;
            float flash_w = 0.0;

            // Bottom heated wax dome pool (softly arched meniscus fading toward glass walls)
            float dome_b = max(0.0, 1.0 - nx * nx * 0.58);
            float pool_b = ((0.068 + 0.032 * surge)
                + 0.015 * sin(nx * 2.1 + phase + u_time * 0.42)
                + 0.008 * cos(nx * 4.2 - u_time * 0.31 + phase)) * (0.45 + 0.55 * dome_b);
            float db_norm = max(0.0, p.y) / max(pool_b * 1.55, 0.02);
            if (db_norm < 1.0) {
                float u = 1.0 - db_norm;
                float f_b = u * u * 1.75;
                field += f_b;
                float df_dy = -2.0 * u * 1.75 / max(pool_b * 1.55, 0.02);
                grad.y += df_dy;
                grad.x += -0.22 * nx * u * 1.75 / max(hw, 0.01);
                flash_acc += surge * 0.62 * f_b;
                flash_w += f_b;
            }

            // Top cool wax cap dome (gracefully rounded rather than flat shelf)
            float dome_t = max(0.0, 1.0 - nx * nx * 0.68);
            float pool_t = (0.048
                + 0.013 * sin(nx * 1.9 - phase + u_time * 0.33)
                + 0.007 * cos(nx * 3.7 + u_time * 0.24)) * (0.35 + 0.65 * dome_t);
            float dt_norm = max(0.0, 1.0 - p.y) / max(pool_t * 1.55, 0.02);
            if (dt_norm < 1.0) {
                float u = 1.0 - dt_norm;
                float f_t = u * u * 1.48;
                field += f_t;
                grad.y += 2.0 * u * 1.48 / max(pool_t * 1.55, 0.02);
                grad.x += -0.18 * nx * u * 1.48 / max(hw, 0.01);
                flash_w += f_t;
            }

            // Primary anisotropic wax blobs in this lamp column
            for (int i = 0; i < 40; i++) {
                if (i >= u_blob_count) break;
                vec4 bb = u_blobs_b[i];
                if (int(bb.z + 0.5) != sel) continue;
                vec4 ba = u_blobs_a[i];
                vec2 d = p - ba.xy;
                vec2 q = vec2(d.x * bb.x + d.y * bb.y, -d.x * bb.y + d.y * bb.x);
                vec2 rad = max(ba.zw, vec2(0.004));
                vec2 u = q / rad;
                float q2 = dot(u, u) + EPS;
                float inv = 1.0 / q2;
                float k = inv * inv;
                field += k;
                vec2 dq = (-4.0 * k * inv) * (u / rad);
                grad += vec2(dq.x * bb.x - dq.y * bb.y, dq.x * bb.y + dq.y * bb.x);
                flash_acc += bb.w * k;
                flash_w += k;
            }

            // Tiny pinched-off / click-spawned satellite pearls
            for (int i = 0; i < 24; i++) {
                if (i >= u_drop_count) break;
                vec4 dr = u_drops[i];
                if (int(dr.w + 0.5) != sel) continue;
                vec2 d = p - dr.xy;
                float r2 = max(dr.z * dr.z, 0.00001);
                float q2 = dot(d, d) / r2 + EPS;
                float inv = 1.0 / q2;
                float k = inv * inv;
                field += k;
                grad += (-4.0 * k * inv / r2) * d;
                flash_acc += 0.25 * k;
                flash_w += k;
            }

            float avg_flash = (flash_w > 0.001) ? clamp(flash_acc / flash_w, 0.0, 1.4) : 0.0;

            // Inside deep OLED dark oil + subtle internal ambient scatter
            vec3 oil = vec3(0.002, 0.002, 0.004) + c_body * 0.008;
            float heater_cone = exp(-max(0.0, p0.y) * 4.5) * (1.0 - min(an_x0 * an_x0 * 0.72, 0.96));
            float top_cone = exp(-max(0.0, 1.0 - p0.y) * 7.6) * (1.0 - min(an_x0 * an_x0 * 0.80, 0.96));
            oil += c_hot * heater_cone * (0.12 + 0.14 * u_heat + 0.28 * surge) * max(u_glow, 0.25);
            oil += c_hot * top_cone * 0.09 * max(u_glow, 0.2);

            // Soft wax bloom halo radiating into surrounding oil
            float halo = pow(clamp(field / THRESH, 0.0, 1.0), 2.35);
            oil += mix(c_body, c_hot, exp(-p0.y * 2.1) * 0.65) * halo * (0.22 + 0.15 * avg_flash) * u_glow;

            // Delicate rising translucent micro-bubbles inside the oil
            if (u_low_mode == 0) {
                for (int i = 0; i < 20; i++) {
                    if (i >= u_bubble_count) break;
                    vec4 bu = u_bubbles[i];
                    if (int(bu.w + 0.5) != sel) continue;
                    float bd = length(p - bu.xy);
                    float ring = 1.0 - smoothstep(bu.z * 0.55, bu.z * 1.15, abs(bd - bu.z * 0.78));
                    float fill = (1.0 - smoothstep(0.0, bu.z, bd)) * 0.22;
                    oil += (c_hot * 0.45 + c_core * 0.25) * (ring * 0.55 + fill);
                }
            }

            // Crisp AA wax surface with real bottom-lit incandescent subsurface scattering
            float aa_f = max(fwidth(field) * 1.05, 0.032);
            float wax_mask = smoothstep(THRESH - aa_f, THRESH + aa_f, field);
            if (wax_mask > 0.001) {
                float depth = clamp((field - THRESH) / (field + 1.55), 0.0, 1.0);
                // Smoothly damped normal kills saddle-point crease lines between kissing blobs!
                float gmag = sqrt(dot(grad, grad) + 1.25);
                vec2 gdir = -grad / gmag;
                float slope = (1.0 - smoothstep(0.0, 0.72, depth)) * smoothstep(0.0, 0.08, depth);
                vec3 N = normalize(vec3(gdir * slope * 1.05, sqrt(max(0.18, 1.0 - slope * slope * 0.70))));

                // Bottom incandescent bulb illumination + gentle top glow (matches video!)
                float y_heat = exp(-max(0.0, p0.y) * 2.55) * (0.76 + 0.36 * u_heat + 0.52 * surge);
                float y_top = exp(-max(0.0, 1.0 - p0.y) * 6.8) * 0.52;
                float underside = clamp(-N.y * 0.62 + 0.44, 0.0, 1.0);
                float thickness = clamp(0.32 + 0.68 * pow(depth, 0.55), 0.0, 1.0);

                // Subtle slow molten convection mottling inside wax
                float mottle = 0.038 * sin(p.x * 16.0 + u_time * 0.55 + phase)
                             * cos(p.y * 12.0 - u_time * 0.48);

                float hot_mix = clamp(
                    y_heat * (0.50 + 0.56 * underside)
                    + y_top * 0.78
                    + avg_flash * 0.54
                    + mottle,
                    0.0, 1.0
                );
                vec3 wax_col = mix(c_body, c_hot, hot_mix);

                // Translucent core glows white-hot near the bottom bulb & during click flash
                float core_amt = clamp(
                    exp(-max(0.0, p0.y) * 6.8) * (0.54 + 0.55 * surge) * thickness * (0.65 + 0.5 * u_heat) * (1.0 - an_x0 * an_x0 * 0.55)
                    + exp(-max(0.0, 1.0 - p0.y) * 16.5) * 0.42 * thickness * (1.0 - an_x0 * an_x0 * 0.65)
                    + max(0.0, avg_flash - 0.16) * 0.60 * thickness,
                    0.0, 1.0
                );
                wax_col = mix(wax_col, c_core, core_amt);

                // Authentic gelatinous wax inner rim meniscus shading
                float inner_rim = mix(0.74, 1.04, smoothstep(0.0, 0.25, depth));
                wax_col *= inner_rim;

                // Subtle glossy curved surface specular (softened so bridges stay silky smooth)
                float spec = pow(max(dot(N, normalize(vec3(-0.42, 0.58, 0.70))), 0.0), 20.0);
                wax_col += c_core * spec * 0.13 * (0.4 + 0.6 * u_glass);

                wax_col *= (0.94 + 0.14 * depth + 0.16 * avg_flash);
                oil = mix(oil, wax_col, wax_mask);
            }

            // Glass cylinder Fresnel edge sheen & soft museum-glass vertical specular streaks
            if (u_glass > 0.01) {
                float fres = pow(clamp(an_x0, 0.0, 1.0), 5.5);
                vec3 glass_tint = mix(vec3(0.45, 0.52, 0.62), c_hot, 0.35);
                oil += glass_tint * fres * 0.10 * u_glass;

                float s_left = exp(-pow((nx0 + 0.72) / 0.09, 2.0));
                float s_left_thin = exp(-pow((nx0 + 0.75) / 0.032, 2.0));
                float s_right = exp(-pow((nx0 - 0.80) / 0.12, 2.0));
                float s_vert = 0.55 + 0.45 * sin(p0.y * 3.14159265);
                oil += (vec3(0.92) * s_left_thin * 0.07 + glass_tint * s_left * 0.045) * s_vert * u_glass;
                oil += glass_tint * s_right * 0.032 * s_vert * u_glass;

                float wall_edge = smoothstep(0.93, 1.0, an_x0);
                oil = mix(oil, oil * 0.72 + c_body * 0.045 * u_glow, wall_edge * 0.62 * u_glass);
            }

            // Combine glass tube cleanly with smooth zero-seam outer glow falloff
            float spill_fade = 1.0 - smoothstep(1.0, 1.24, an_x0);
            vec3 spill = (mix(c_body, c_hot, exp(-p0.y * 2.3) * 0.5) * halo * 0.14
                + c_hot * heater_cone * 0.035) * u_glow * spill_fade * spill_fade;
            col = mix(col + spill, oil, glass_mask);
        }
    } else {
        // =========================================================================
        // Full-Screen Fluid Mode (layout == 3): all 4 neon colors swirl & blend!
        // =========================================================================
        float field = 0.0;
        vec2 grad = vec2(0.0);
        vec3 acc_body = vec3(0.0);
        vec3 acc_hot = vec3(0.0);
        vec3 acc_core = vec3(0.0);
        float w_col = 0.0;
        float flash_acc = 0.0;

        for (int i = 0; i < 40; i++) {
            if (i >= u_blob_count) break;
            vec4 ba = u_blobs_a[i];
            vec4 bb = u_blobs_b[i];
            int ci = int(bb.z + 0.5);
            vec2 d = p - ba.xy;
            vec2 q = vec2(d.x * bb.x + d.y * bb.y, -d.x * bb.y + d.y * bb.x);
            vec2 rad = max(ba.zw, vec2(0.004));
            vec2 u = q / rad;
            float q2 = dot(u, u) + EPS;
            float inv = 1.0 / q2;
            float k = inv * inv;
            field += k;
            vec2 dq = (-4.0 * k * inv) * (u / rad);
            grad += vec2(dq.x * bb.x - dq.y * bb.y, dq.x * bb.y + dq.y * bb.x);
            vec3 cb = u_col_body[ci].rgb;
            vec3 ch = u_col_hot[ci].rgb;
            vec3 cc = u_col_core[ci].rgb;
            acc_body += cb * k;
            acc_hot += ch * k;
            acc_core += cc * k;
            flash_acc += bb.w * k;
            w_col += k;
        }
        for (int i = 0; i < 24; i++) {
            if (i >= u_drop_count) break;
            vec4 dr = u_drops[i];
            int ci = int(dr.w + 0.5);
            vec2 d = p - dr.xy;
            float r2 = max(dr.z * dr.z, 0.00001);
            float q2 = dot(d, d) / r2 + EPS;
            float inv = 1.0 / q2;
            float k = inv * inv;
            field += k;
            grad += (-4.0 * k * inv / r2) * d;
            acc_body += u_col_body[ci].rgb * k;
            acc_hot += u_col_hot[ci].rgb * k;
            acc_core += u_col_core[ci].rgb * k;
            flash_acc += 0.25 * k;
            w_col += k;
        }

        vec3 c_body = (w_col > 0.0001) ? (acc_body / w_col) : u_col_body[0].rgb;
        vec3 c_hot = (w_col > 0.0001) ? (acc_hot / w_col) : u_col_hot[0].rgb;
        vec3 c_core = (w_col > 0.0001) ? (acc_core / w_col) : u_col_core[0].rgb;
        float avg_flash = (w_col > 0.0001) ? clamp(flash_acc / w_col, 0.0, 1.4) : 0.0;
        ripple_tint = c_hot;

        // Luminous ambient bloom across dark canvas
        float halo = pow(clamp(field / THRESH, 0.0, 1.0), 2.0);
        col += mix(c_body, c_hot, exp(-p0.y * 1.9) * 0.6) * halo * (0.34 + 0.16 * avg_flash) * u_glow;

        // Rising bubbles
        if (u_low_mode == 0) {
            for (int i = 0; i < 20; i++) {
                if (i >= u_bubble_count) break;
                vec4 bu = u_bubbles[i];
                int ci = int(bu.w + 0.5);
                float bd = length(p - bu.xy);
                float ring = 1.0 - smoothstep(bu.z * 0.55, bu.z * 1.15, abs(bd - bu.z * 0.78));
                col += u_col_hot[ci].rgb * ring * 0.36;
            }
        }

        float aa_f = max(fwidth(field) * 1.05, 0.032);
        float wax_mask = smoothstep(THRESH - aa_f, THRESH + aa_f, field);
        if (wax_mask > 0.001) {
            float depth = clamp((field - THRESH) / (field + 1.55), 0.0, 1.0);
            float gmag = sqrt(dot(grad, grad) + 1.45);
            vec2 gdir = -grad / gmag;
            float slope = (1.0 - smoothstep(0.0, 0.72, depth)) * smoothstep(0.0, 0.08, depth);
            vec3 N = normalize(vec3(gdir * slope * 1.05, sqrt(max(0.20, 1.0 - slope * slope * 0.68))));
            float y_heat = exp(-max(0.0, p0.y) * 2.2) * (0.68 + 0.35 * u_heat);
            float underside = clamp(-N.y * 0.62 + 0.48, 0.0, 1.0);
            float hot_mix = clamp(y_heat * underside + avg_flash * 0.5 + 0.22 * depth, 0.0, 1.0);
            vec3 wax_col = mix(c_body, c_hot, hot_mix);
            float core_amt = clamp(max(0.0, avg_flash - 0.12) * 0.55 * depth + exp(-p0.y * 5.0) * 0.32 * depth, 0.0, 1.0);
            wax_col = mix(wax_col, c_core, core_amt);
            wax_col *= mix(0.75, 1.05, smoothstep(0.0, 0.26, depth));
            float spec = pow(max(dot(N, normalize(vec3(-0.4, 0.55, 0.72))), 0.0), 20.0);
            wax_col += c_core * spec * 0.14;
            col = mix(col, wax_col, wax_mask);
        }
    }

    // Subtle click shockwave crest glow
    if (ripple_ring_glow > 0.002) {
        col += mix(ripple_tint, vec3(1.0), 0.42) * ripple_ring_glow * 0.24 * max(u_glow, 0.35);
    }

    // Subtle glass condensation heat halo under active cursor
    if (u_pointer.z > 0.5 && u_pointer_glow > 0.01) {
        float pd = length(p0 - u_pointer.xy);
        float p_rad = (u_pointer.w > 0.5) ? 0.105 : 0.075;
        float pglow = exp(-(pd * pd) / (p_rad * p_rad));
        float pring = exp(-pow((pd - p_rad * 0.68) / 0.012, 2.0));
        float strength = (u_pointer.w > 0.5) ? 0.22 : 0.10;
        col += mix(ripple_tint, vec3(1.0), 0.35) * (pglow * strength + pring * strength * 0.45) * u_pointer_glow;
    }

    // Anti-banding dither on deep obsidian gradients + strictly opaque alpha
    col += (hash21(gl_FragCoord.xy + fract(u_time) * 17.3) - 0.5) / 255.0;
    fragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}
"#;

/// Adaptive soft dark rounded-rect scrim behind desktop icons so labels remain crisp
/// even when vivid neon wax passes right underneath.
pub const LAVALAMP_SCRIM_FRAG: &str = r#"#version 330 core
in vec2 v_uv;
out vec4 fragColor;

uniform vec2 u_res;        // physical pixels
uniform int u_icon_count;
uniform vec4 u_icons[24];  // physical px rects (x, y, w, h) top-left origin

float sdRoundBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    if (u_icon_count <= 0) {
        fragColor = vec4(0.0);
        return;
    }
    vec2 px = vec2(gl_FragCoord.x, u_res.y - gl_FragCoord.y);
    float alpha = 0.0;
    for (int i = 0; i < 24; i++) {
        if (i >= u_icon_count) break;
        vec4 r = u_icons[i];
        vec2 half_sz = r.zw * 0.5 + vec2(12.0, 10.0);
        vec2 center = r.xy + r.zw * 0.5;
        float d = sdRoundBox(px - center, half_sz, 14.0);
        float a = (1.0 - smoothstep(-2.0, 18.0, d)) * 0.42;
        alpha = max(alpha, a);
    }
    fragColor = vec4(0.01, 0.01, 0.02, alpha);
}
"#;
