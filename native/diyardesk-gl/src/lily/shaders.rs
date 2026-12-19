//! OpenGL 3.3 Core shaders for the `lily` (Lily Point-Lines) theme.
//! Fully compatible with automatic GLSL 330 -> 300 ES translation on Android/GLES.

/// Background shader supporting pure obsidian black (1:1 original) and subtle
/// palette-aware botanical studio vignettes while guaranteeing alpha == 1.0.
pub const LILY_BG_FRAG: &str = r#"#version 330 core
in vec2 v_uv;
out vec4 fragColor;

uniform int u_bg_style;   // 0 = obsidian (#000), 1 = velvet, 2 = midnight
uniform vec3 u_tint;      // subtle vignette accent tint matching active palette
uniform float u_aspect;

void main() {
    if (u_bg_style == 0) {
        fragColor = vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }
    vec2 p = v_uv - vec2(0.5, 0.48);
    p.x *= max(u_aspect, 0.5) * 0.65;
    float r = length(p);
    float glow = exp(-r * r * 3.1);

    vec3 base;
    vec3 center;
    if (u_bg_style == 1) {
        base = vec3(0.012, 0.004, 0.009);
        center = base + u_tint * 0.095;
    } else {
        base = vec3(0.006, 0.010, 0.022);
        center = mix(vec3(0.028, 0.044, 0.082), u_tint * 0.14, 0.25);
    }
    vec3 col = mix(base, center, glow);
    fragColor = vec4(col, 1.0);
}
"#;

/// Adaptive soft dark rounded-rect scrim rendered behind desktop icons so labels
/// stay crisp when bright petals or hairs pass underneath.
pub const LILY_SCRIM_FRAG: &str = r#"#version 330 core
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
    // Convert gl_FragCoord (bottom-left) to top-left pixel coordinates
    vec2 px = vec2(gl_FragCoord.x, u_res.y - gl_FragCoord.y);
    float alpha = 0.0;
    for (int i = 0; i < 24; i++) {
        if (i >= u_icon_count) break;
        vec4 r = u_icons[i];
        vec2 c = r.xy + r.zw * 0.5;
        vec2 halfSize = r.zw * 0.5 + vec2(10.0, 8.0);
        float d = sdRoundBox(px - c, halfSize, 14.0);
        float a = 1.0 - smoothstep(-4.0, 18.0, d);
        alpha = max(alpha, a);
    }
    fragColor = vec4(0.0, 0.0, 0.0, alpha * 0.24);
}
"#;

/// Vertex shader matching Kenzamn/lily's breathing flow, fine surface ripple,
/// grain shimmer, edge hair flutter, and gentle adaptive desktop-icon shift.
pub const LILY_VERT: &str = r#"#version 330 core
layout(location = 0) in vec3 aPos;
layout(location = 1) in vec3 aCol;
layout(location = 2) in vec3 aVec;
layout(location = 3) in vec2 aSF;

uniform mat3 uR;
uniform mat3 uLocalRot;
uniform vec3 uPivot;
uniform vec3 uDropOff;
uniform float uScale;
uniform int uDetached;
uniform float uT;
uniform float uF;
uniform float uAsp;
uniform float uPs;
uniform float uAlpha;
uniform float uBias;
uniform float uHair;
uniform float uAmp;
uniform float uShiftX;

out vec4 vC;

vec3 flow(vec3 p, float t) {
    return vec3(
        sin(p.y * 1.9 + t * 0.55) + 0.6 * sin(p.z * 3.1 + p.x * 1.3 + t * 0.37),
        sin(p.x * 2.2 + t * 0.47 + 1.7) + 0.6 * sin(p.z * 2.7 - t * 0.41 + p.y * 0.9),
        sin(p.x * 2.9 + p.y * 1.1 + t * 0.43) + 0.6 * sin(p.y * 2.5 - t * 0.52)
    );
}

void main() {
    float s = aSF.x;
    float tip = aSF.y;
    vec3 p = aPos;
    p += 0.045 * uAmp * flow(p, uT);
    p += 0.012 * uAmp * flow(p * 3.7 + 4.0, uT * 1.9);
    p += 0.0035 * uAmp * vec3(
        sin(uT * 2.3 + s * 90.0),
        cos(uT * 2.9 + s * 70.0),
        sin(uT * 1.7 + s * 50.0)
    );

    vec3 hv = aVec * uHair * (0.7 + 0.5 * sin(uT * 1.4 + s * 40.0));
    hv += length(aVec) * 0.4 * vec3(
        sin(uT * 2.1 + s * 61.0),
        cos(uT * 1.7 + s * 47.0),
        sin(uT * 1.3 + s * 29.0)
    );
    p += tip * hv;

    vec3 q;
    if (uDetached == 0) {
        vec3 local = uPivot + uDropOff + (uLocalRot * (p - uPivot)) * uScale;
        q = uR * local;
    } else {
        vec3 rel = uLocalRot * (p - uPivot);
        q = uDropOff + rel * uScale;
    }

    float w = max(1.0, 6.0 - q.z);
    gl_Position = vec4(
        (q.x * uF / uAsp) + uShiftX * w,
        (q.y + 0.22) * uF,
        (-q.z * 0.15 - uBias) * w,
        w
    );
    gl_PointSize = max(1.0, uPs * 6.0 / w);
    vC = vec4(aCol, uAlpha * (1.0 - 0.45 * tip));
}
"#;

pub const LILY_FRAG: &str = r#"#version 330 core
in vec4 vC;
out vec4 fragColor;

void main() {
    fragColor = vC;
}
"#;
