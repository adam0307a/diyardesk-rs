//! LILY & JASMINE POINT-LINES — Native Rust + OpenGL 3.3 Core wallpaper theme.
//!
//! Two selectable botanical point-cloud scenes sharing the same GPU shader:
//!   0. Lily (`Kenzamn/lily`): 3 blooming lilies, 1 wilted lily, 1 ribbed bud, 5 leaves, stems
//!   1. Jasmine (`Kenzamn/jasmine`): 5 starry white jasmine flowers, 3 pink ribbed buds, compound vine
//!
//! Interactive features:
//!   - Click any flower (or bud) to pluck it: it detaches cleanly, tumbles downward
//!     under gentle gravity & breeze drift, and a new blossom unfurls back on the stem tip
//!   - Smooth cursor-driven 3D rotation + hover perk + click-background breeze ripple
//!   - Adaptive bouquet shift away from desktop icon clusters + soft icon scrims
//!   - 5 botanical color palettes, 3 backdrop styles, and live shader uniforms
//!
//! Note: Upstream repositories (`Kenzamn/lily`, `Kenzamn/jasmine`) have no LICENSE
//! file; please keep attribution clear when distributing binaries or source.

pub mod geometry;
pub mod jasmine;
pub mod shaders;

use crate::gl::*;
use crate::state::{AppState, Rect};
use geometry::{build_scene, palette_colors, FlowerHead, LilyVertex};
use jasmine::{build_jasmine, jasmine_accent};
use serde_json::Value;
use shaders::{LILY_BG_FRAG, LILY_FRAG, LILY_SCRIM_FRAG, LILY_VERT};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;

pub const REGROW_DELAY: f64 = 0.55;
pub const REGROW_DUR: f64 = 1.85;
const MAX_FALLING: usize = 16;

// ============================================================================
// 1. THEME PARAMETERS
// ============================================================================

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LilyParams {
    /// 0 = lily (Kenzamn/lily), 1 = jasmine (Kenzamn/jasmine)
    pub flower: usize,
    /// 0 = original (crimson lily / white-blush jasmine), 1 = sakura, 2 = violet, 3 = amber, 4 = ivory
    pub palette: usize,
    /// 0 = obsidian (#000000 exact original), 1 = velvet vignette, 2 = midnight vignette
    pub bg_style: usize,
    /// Camera framing multiplier (0.65 .. 1.45)
    pub zoom: f32,
    /// Stipple point size multiplier (0.5 .. 2.0)
    pub point_size: f32,
    /// Edge hair fuzz length multiplier (0.0 .. 2.0)
    pub hair_length: f32,
    /// Horizontal connecting lines opacity multiplier (0.0 .. 2.5)
    pub conn_opacity: f32,
    /// Breathing/shimmer animation speed multiplier (0.0 .. 2.5)
    pub speed: f32,
    /// Cursor-driven gentle 3D tilt rotation
    pub mouse_rotate: bool,
    /// Clicking a flower plucks it so it tumbles downward and blooms back
    pub pluckable: bool,
    /// Shift bouquet smoothly away from icon clusters & add subtle dark icon scrim
    pub adaptive: bool,
}

impl Default for LilyParams {
    fn default() -> Self {
        Self {
            flower: 0,
            palette: 0,
            bg_style: 0,
            zoom: 1.0,
            point_size: 1.0,
            hair_length: 1.0,
            conn_opacity: 1.0,
            speed: 1.0,
            mouse_rotate: true,
            pluckable: true,
            adaptive: true,
        }
    }
}

fn parse_enum(raw: &HashMap<String, Value>, key: &str, names: &[&str], def: usize) -> usize {
    let Some(v) = raw.get(key) else {
        return def;
    };
    match v {
        Value::String(s) => {
            let l = s.trim().to_ascii_lowercase();
            for (i, n) in names.iter().enumerate() {
                if n.eq_ignore_ascii_case(&l) {
                    return i;
                }
            }
            if let Ok(idx) = l.parse::<usize>() {
                return idx.min(names.len() - 1);
            }
            def
        }
        Value::Number(n) => (n.as_i64().unwrap_or(def as i64).max(0) as usize).min(names.len() - 1),
        _ => def,
    }
}

fn parse_f32(raw: &HashMap<String, Value>, key: &str, def: f32, lo: f32, hi: f32) -> f32 {
    let Some(v) = raw.get(key) else {
        return def;
    };
    let n = match v {
        Value::Number(x) => x.as_f64().map(|f| f as f32),
        Value::String(s) => s.trim().parse::<f32>().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    };
    match n {
        Some(x) if x.is_finite() => x.clamp(lo, hi),
        _ => def,
    }
}

fn parse_bool(raw: &HashMap<String, Value>, key: &str, def: bool) -> bool {
    let Some(v) = raw.get(key) else {
        return def;
    };
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => {
            let l = s.trim().to_ascii_lowercase();
            l == "true" || l == "1"
        }
        _ => def,
    }
}

impl LilyParams {
    pub fn from_raw_params(raw: &HashMap<String, Value>) -> Self {
        Self {
            flower: parse_enum(raw, "flower", &["lily", "jasmine"], 0),
            palette: parse_enum(
                raw,
                "palette",
                &["crimson", "sakura", "violet", "amber", "ivory"],
                0,
            ),
            bg_style: parse_enum(raw, "bgStyle", &["obsidian", "velvet", "midnight"], 0),
            zoom: parse_f32(raw, "zoom", 1.0, 0.65, 1.45),
            point_size: parse_f32(raw, "pointSize", 1.0, 0.5, 2.0),
            hair_length: parse_f32(raw, "hairLength", 1.0, 0.0, 2.0),
            conn_opacity: parse_f32(raw, "connOpacity", 1.0, 0.0, 2.5),
            speed: parse_f32(raw, "speed", 1.0, 0.0, 2.5),
            mouse_rotate: parse_bool(raw, "mouseRotate", true),
            pluckable: parse_bool(raw, "pluckable", true),
            adaptive: parse_bool(raw, "adaptive", true),
        }
    }
}

// ============================================================================
// 2. MATH & PLUCK / FALL / REGROW HELPERS
// ============================================================================

const IDENTITY_MAT3: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

#[inline]
fn mul_mat3_vec3(m: &[f32; 9], v: [f32; 3]) -> [f32; 3] {
    [
        m[0] * v[0] + m[3] * v[1] + m[6] * v[2],
        m[1] * v[0] + m[4] * v[1] + m[7] * v[2],
        m[2] * v[0] + m[5] * v[1] + m[8] * v[2],
    ]
}

#[inline]
fn mul_mat3(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
    // Column-major 3x3 matrix multiplication: A * B
    [
        a[0] * b[0] + a[3] * b[1] + a[6] * b[2],
        a[1] * b[0] + a[4] * b[1] + a[7] * b[2],
        a[2] * b[0] + a[5] * b[1] + a[8] * b[2],
        a[0] * b[3] + a[3] * b[4] + a[6] * b[5],
        a[1] * b[3] + a[4] * b[4] + a[7] * b[5],
        a[2] * b[3] + a[5] * b[4] + a[8] * b[5],
        a[0] * b[6] + a[3] * b[7] + a[6] * b[8],
        a[1] * b[6] + a[4] * b[7] + a[7] * b[8],
        a[2] * b[6] + a[5] * b[7] + a[8] * b[8],
    ]
}

/// Column-major Rodrigues rotation matrix around unit axis `u` by `angle` radians.
fn axis_angle_mat3(axis: [f32; 3], angle: f32) -> [f32; 9] {
    if angle.abs() < 1e-5 {
        return IDENTITY_MAT3;
    }
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let d = if len < 1e-5 { 1.0 } else { len };
    let (x, y, z) = (axis[0] / d, axis[1] / d, axis[2] / d);
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    [
        t * x * x + c,
        t * x * y + s * z,
        t * x * z - s * y,
        t * x * y - s * z,
        t * y * y + c,
        t * y * z + s * x,
        t * x * z + s * y,
        t * y * z - s * x,
        t * z * z + c,
    ]
}

fn euler_mat3(rx: f64, ry: f64, rz: f64) -> [f32; 9] {
    let (sx, cx) = (rx as f32).sin_cos();
    let (sy, cy) = (ry as f32).sin_cos();
    let (sz, cz) = (rz as f32).sin_cos();
    let mx = [1.0, 0.0, 0.0, 0.0, cx, sx, 0.0, -sx, cx];
    let my = [cy, 0.0, -sy, 0.0, 1.0, 0.0, sy, 0.0, cy];
    let mz = [cz, sz, 0.0, -sz, cz, 0.0, 0.0, 0.0, 1.0];
    mul_mat3(&mz, &mul_mat3(&my, &mx))
}

/// Springy botanical ease-out-back curve: `0 -> ~1.09 -> 1.0`.
#[inline]
fn ease_out_back(u: f64) -> f64 {
    let t = u.clamp(0.0, 1.0);
    let c1 = 1.70158;
    let c3 = c1 + 1.0;
    let m = t - 1.0;
    1.0 + c3 * m * m * m + c1 * m * m
}

#[derive(Clone, Copy, Debug)]
pub struct HeadPose {
    pub pivot: [f32; 3],
    pub hit_center: [f32; 3],
    #[allow(dead_code)]
    pub axis: [f32; 3],
    pub radius: f32,
}

fn norm3_f32(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1e-5 {
        [0.0, 0.0, 1.0]
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

fn make_pose(c: [f32; 3], a: [f32; 3], hit_dist: f32, radius: f32) -> HeadPose {
    let ax = norm3_f32(a);
    HeadPose {
        pivot: c,
        hit_center: [
            c[0] + ax[0] * hit_dist,
            c[1] + ax[1] * hit_dist,
            c[2] + ax[2] * hit_dist,
        ],
        axis: ax,
        radius,
    }
}

/// Exact matching head poses for hit-testing & physics (must match `geometry.rs` / `jasmine.rs` order).
pub fn head_poses_for_flower(flower: usize) -> Vec<HeadPose> {
    if flower == 1 {
        // Jasmine: 3 buds, then 5 blossoms
        vec![
            make_pose([-0.44, 0.78, 0.1], [-0.3, 1.0, 0.3], 0.55 * 0.5, 0.55 * 0.36),
            make_pose([1.0, 1.45, 0.1], [0.2, 1.0, 0.3], 0.6 * 0.5, 0.6 * 0.36),
            make_pose([-1.4, -0.4, 0.2], [-0.5, 0.8, 0.4], 0.6 * 0.5, 0.6 * 0.36),
            make_pose([-0.7, 0.4, 0.1], [-0.4, 0.3, 1.0], 1.1 * 0.78, 1.1 * 0.58),
            make_pose([0.9, 0.0, 0.25], [0.35, 0.05, 1.0], 1.15 * 0.78, 1.15 * 0.58),
            make_pose([0.3, 1.3, 0.1], [0.15, 0.4, 1.0], 0.95 * 0.78, 0.95 * 0.58),
            make_pose([-0.55, -1.25, 0.1], [-0.3, -0.1, 1.0], 1.0 * 0.78, 1.0 * 0.58),
            make_pose([0.68, -1.3, 0.0], [0.4, -0.2, 1.0], 0.9 * 0.78, 0.9 * 0.58),
        ]
    } else {
        // Lily: bud, wilted lily, then 3 blooming lilies
        vec![
            make_pose([0.34, 1.20, -0.30], [0.25, 0.95, 0.15], 0.72 * 0.5, 0.72 * 0.42),
            make_pose([0.78, -0.80, -0.10], [0.22, -0.95, 0.20], 0.95 * 0.48, 0.95 * 0.48),
            make_pose([-0.52, 0.80, 0.00], [-0.72, 0.28, 0.63], 1.15 * 0.24, 1.15 * 0.56),
            make_pose([0.52, 0.18, 0.28], [0.30, 0.02, 0.95], 1.20 * 0.24, 1.20 * 0.56),
            make_pose([-0.60, -0.85, 0.12], [-0.42, -0.50, 0.75], 1.18 * 0.24, 1.18 * 0.56),
        ]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct HeadGrowth {
    /// `< 0.0` = fully grown idle; `0.0..REGROW_DELAY` = bare stem; `REGROW_DELAY..REGROW_DELAY+REGROW_DUR` = regrowing.
    pub regrow_timer: f64,
    pub hover_scale: f64,
    /// Local elastic pull/snap-back displacement while still attached to its stem.
    pub pull_off: [f64; 3],
    pub pull_vel: [f64; 3],
}

impl Default for HeadGrowth {
    fn default() -> Self {
        Self {
            regrow_timer: -1.0,
            hover_scale: 1.0,
            pull_off: [0.0; 3],
            pull_vel: [0.0; 3],
        }
    }
}

impl HeadGrowth {
    /// Normalized growth progress in `[0.0, 1.0]`.
    pub fn progress(&self) -> f64 {
        if self.regrow_timer < 0.0 {
            1.0
        } else if self.regrow_timer < REGROW_DELAY {
            0.0
        } else {
            ((self.regrow_timer - REGROW_DELAY) / REGROW_DUR).clamp(0.0, 1.0)
        }
    }

    /// Rendered scale (springy overshoot during bloom regrowth * gentle hover lift).
    pub fn scale(&self) -> f32 {
        let g = if self.regrow_timer < 0.0 {
            1.0
        } else if self.regrow_timer < REGROW_DELAY {
            0.0
        } else {
            ease_out_back(self.progress()).max(0.0)
        };
        (g * self.hover_scale) as f32
    }

    /// Unfurl twist angle (radians) around stem axis while regrowing.
    pub fn unfurl_angle(&self) -> f32 {
        if self.regrow_timer < REGROW_DELAY {
            return 0.0;
        }
        let u = self.progress();
        let inv = 1.0 - u;
        (-(inv * inv) * 0.95) as f32
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FlowerGrab {
    pub flower_idx: usize,
    pub start_x: f32,
    pub start_y: f32,
    pub tension: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct FallingFlower {
    pub flower_idx: usize,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub tumble: [f64; 3],
    pub tumble_vel: [f64; 3],
    pub base_rot: [f32; 9],
    pub sway_phase: f64,
    pub age: f64,
    pub alpha: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct HeldFlower {
    pub flower_idx: usize,
    /// Depth `q.z` at detachment so the held flower tracks the cursor accurately in 3D.
    pub depth_z: f64,
    /// Local world offset between grab point and flower pivot so it never jumps on snap.
    pub grab_offset: [f64; 3],
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub tilt: [f64; 3],
    pub base_rot: [f32; 9],
    pub age: f64,
}

// ============================================================================
// 3. STATE
// ============================================================================

pub struct LilyState {
    pub params: LilyParams,
    pub w_css: f32,
    pub h_css: f32,
    pub dpr: f32,
    pub low_mode: bool,
    /// Monotonic revision bumped whenever geometry parameters (flower / palette) change.
    pub geom_rev: u64,
    /// Monotonic revision bumped on resize (>0.5px), icons, or params changes.
    pub rev: u64,

    pub anim_time: f64,
    pub mouse_x: f64,
    pub mouse_y: f64,
    pub mouse_tx: f64,
    pub mouse_ty: f64,
    pub pointer_x: f32,
    pub pointer_y: f32,
    pub pointer_active: bool,
    pub breeze_pulse: f64,

    pub shift_x: f64,
    pub target_shift_x: f64,

    pub head_poses: Vec<HeadPose>,
    pub head_growth: Vec<HeadGrowth>,
    pub grab: Option<FlowerGrab>,
    pub held: Option<HeldFlower>,
    pub falling: Vec<FallingFlower>,
    pub hovered_head: Option<usize>,
    pluck_seq: u32,

    pub icons: Vec<Rect>,
    pub icons_visible: bool,
}

impl Default for LilyState {
    fn default() -> Self {
        Self::new(1920.0, 1080.0, 1.0)
    }
}

impl LilyState {
    pub fn new(css_w: f32, css_h: f32, dpi: f32) -> Self {
        let head_poses = head_poses_for_flower(0);
        let head_growth = vec![HeadGrowth::default(); head_poses.len()];
        Self {
            params: LilyParams::default(),
            w_css: css_w.max(64.0),
            h_css: css_h.max(64.0),
            dpr: dpi.max(0.5),
            low_mode: false,
            geom_rev: 1,
            rev: 1,
            anim_time: 0.0,
            mouse_x: 0.0,
            mouse_y: 0.0,
            mouse_tx: 0.0,
            mouse_ty: 0.0,
            pointer_x: css_w * 0.5,
            pointer_y: css_h * 0.5,
            pointer_active: false,
            breeze_pulse: 0.0,
            shift_x: 0.0,
            target_shift_x: 0.0,
            head_poses,
            head_growth,
            grab: None,
            held: None,
            falling: Vec::new(),
            hovered_head: None,
            pluck_seq: 0,
            icons: Vec::new(),
            icons_visible: false,
        }
    }

    pub fn resize(&mut self, w: f32, h: f32, dpi: f32) {
        let nw = w.max(64.0);
        let nh = h.max(64.0);
        let ndpi = dpi.max(0.5);
        if (nw - self.w_css).abs() > 0.5
            || (nh - self.h_css).abs() > 0.5
            || (ndpi - self.dpr).abs() > 0.01
        {
            self.w_css = nw;
            self.h_css = nh;
            self.dpr = ndpi;
            self.rev = self.rev.wrapping_add(1);
            self.recompute_icon_shift();
        }
    }

    pub fn set_low_mode(&mut self, low: bool) {
        if self.low_mode != low {
            self.low_mode = low;
            self.rev = self.rev.wrapping_add(1);
        }
    }

    pub fn sync_params(&mut self, p: LilyParams) {
        if self.params != p {
            let flower_changed = self.params.flower != p.flower;
            let geom_changed = flower_changed || self.params.palette != p.palette;
            self.params = p;
            if flower_changed {
                self.head_poses = head_poses_for_flower(p.flower);
                self.head_growth = vec![HeadGrowth::default(); self.head_poses.len()];
                self.grab = None;
                self.held = None;
                self.falling.clear();
                self.hovered_head = None;
            }
            if geom_changed {
                self.geom_rev = self.geom_rev.wrapping_add(1);
            }
            if !p.mouse_rotate {
                self.mouse_tx = 0.0;
                self.mouse_ty = 0.0;
            }
            if !p.pluckable {
                self.grab = None;
                self.release_held();
                self.hovered_head = None;
            }
            self.rev = self.rev.wrapping_add(1);
            self.recompute_icon_shift();
        }
    }

    pub fn set_icons(&mut self, icons: &[Rect], visible: bool) {
        let same = self.icons_visible == visible
            && self.icons.len() == icons.len()
            && self.icons.iter().zip(icons.iter()).all(|(a, b)| {
                (a.x - b.x).abs() < 0.5
                    && (a.y - b.y).abs() < 0.5
                    && (a.w - b.w).abs() < 0.5
                    && (a.h - b.h).abs() < 0.5
            });
        if same {
            return;
        }
        self.icons_visible = visible;
        self.icons.clear();
        if visible {
            self.icons.extend_from_slice(&icons[..icons.len().min(24)]);
        }
        self.rev = self.rev.wrapping_add(1);
        self.recompute_icon_shift();
    }

    fn recompute_icon_shift(&mut self) {
        if !self.params.adaptive || !self.icons_visible || self.icons.is_empty() {
            self.target_shift_x = 0.0;
            return;
        }
        let w = self.w_css.max(1.0) as f64;
        let mut left_weight = 0.0f64;
        let mut right_weight = 0.0f64;
        for ic in &self.icons {
            let cx = (ic.x + ic.w * 0.5) as f64 / w;
            let area = ((ic.w * ic.h) as f64).max(1.0);
            if cx < 0.42 {
                left_weight += area * (1.0 - cx / 0.42).clamp(0.2, 1.0);
            } else if cx > 0.58 {
                right_weight += area * ((cx - 0.58) / 0.42).clamp(0.2, 1.0);
            }
        }
        let total = left_weight + right_weight;
        if total < 1.0 {
            self.target_shift_x = 0.0;
            return;
        }
        let bias = (left_weight - right_weight) / total;
        let shift = (bias * 0.22).clamp(-0.22, 0.22);
        self.target_shift_x = if shift.abs() < 0.025 { 0.0 } else { shift };
    }

    /// Projects a local plant point into CSS screen `(x, y, radius_px, depth_z)`.
    pub fn project_head(&self, pose: &HeadPose, scale: f32) -> (f32, f32, f32, f32) {
        let rot = self.rotation_matrix();
        let asp = self.w_css.max(1.0) / self.h_css.max(1.0);
        let u_f = (6.0f32 / 2.0).min(6.0 * asp / 1.8) * self.params.zoom;
        let q = mul_mat3_vec3(&rot, pose.hit_center);
        let w = (6.0 - q[2]).max(1.0);
        let ndc_x = (q[0] * u_f / asp) / w + self.shift_x as f32;
        let ndc_y = (q[1] + 0.22) * u_f / w;
        let sx = (ndc_x * 0.5 + 0.5) * self.w_css;
        let sy = (0.5 - ndc_y * 0.5) * self.h_css;
        let rad_ndc_y = (pose.radius * scale * u_f) / w;
        let rad_px = (rad_ndc_y * 0.5 * self.h_css).max(34.0);
        (sx, sy, rad_px, q[2])
    }

    /// Picks the closest front-most pluckable flower head under CSS cursor `(x, y)`.
    pub fn pick_flower_at(&self, x: f32, y: f32) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, pose) in self.head_poses.iter().enumerate() {
            let g = self.head_growth[i];
            if g.progress() < 0.35 {
                continue;
            }
            let (sx, sy, rad, qz) = self.project_head(pose, g.scale().max(0.5));
            let dx = x - sx;
            let dy = y - sy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= rad {
                // Favor closer click distance and front-most blossom if petals overlap.
                let score = (dist / rad.max(1.0)) - qz * 0.14;
                if best.map(|(_, bs)| score < bs).unwrap_or(true) {
                    best = Some((i, score));
                }
            }
        }
        best.map(|(idx, _)| idx)
    }

    /// Converts CSS cursor `(x, y)` into rotated world `(q.x, q.y, depth_z)` matching `LILY_VERT`.
    fn screen_to_world_at_depth(&self, x: f32, y: f32, depth_z: f64) -> [f64; 3] {
        let asp = self.w_css.max(1.0) / self.h_css.max(1.0);
        let u_f = (6.0f32 / 2.0).min(6.0 * asp / 1.8) * self.params.zoom;
        let w = (6.0 - depth_z).max(1.0);
        let ndc_x = (x / self.w_css.max(1.0)) * 2.0 - 1.0;
        let ndc_y = 1.0 - (y / self.h_css.max(1.0)) * 2.0;
        let qx = ((ndc_x - self.shift_x as f32) as f64) * w * (asp as f64) / (u_f as f64);
        let qy = (ndc_y as f64) * w / (u_f as f64) - 0.22;
        [qx, qy, depth_z]
    }

    fn snap_threshold_css(&self) -> f32 {
        (self.h_css * 0.105).clamp(62.0, 128.0)
    }

    /// Transforms a world-space delta `(wx, wy, wz)` into local plant space via `R^T` (inverse rotation).
    fn world_delta_to_local(&self, dw: [f64; 3]) -> [f64; 3] {
        let m = self.rotation_matrix();
        // Column-major orthonormal matrix -> transpose rows = columns.
        [
            m[0] as f64 * dw[0] + m[1] as f64 * dw[1] + m[2] as f64 * dw[2],
            m[3] as f64 * dw[0] + m[4] as f64 * dw[1] + m[5] as f64 * dw[2],
            m[6] as f64 * dw[0] + m[7] as f64 * dw[1] + m[8] as f64 * dw[2],
        ]
    }

    /// Detaches flower `idx` directly into a falling blossom (used by tests & API helpers).
    #[allow(dead_code)]
    pub fn pluck_flower(&mut self, idx: usize) -> bool {
        if !self.detach_to_held(idx, self.pointer_x, self.pointer_y, false) {
            return false;
        }
        self.release_held();
        true
    }

    fn detach_to_held(&mut self, idx: usize, cursor_x: f32, cursor_y: f32, keep_grab_offset: bool) -> bool {
        let Some(pose) = self.head_poses.get(idx).copied() else {
            return false;
        };
        if self.head_growth[idx].progress() < 0.35 {
            return false;
        }
        self.pluck_seq = self.pluck_seq.wrapping_add(1);
        let rot = self.rotation_matrix();
        let pull = self.head_growth[idx].pull_off;
        let pulled_pivot = [
            pose.pivot[0] + pull[0] as f32,
            pose.pivot[1] + pull[1] as f32,
            pose.pivot[2] + pull[2] as f32,
        ];
        let world_pivot = mul_mat3_vec3(&rot, pulled_pivot);
        let depth_z = (world_pivot[2] as f64 + 0.28).clamp(-1.5, 2.5);
        let wp = [
            world_pivot[0] as f64,
            world_pivot[1] as f64,
            depth_z,
        ];
        let cursor_w = self.screen_to_world_at_depth(cursor_x, cursor_y, depth_z);
        let grab_offset = if keep_grab_offset {
            [wp[0] - cursor_w[0], wp[1] - cursor_w[1], 0.0]
        } else {
            [0.0, 0.0, 0.0]
        };

        self.held = Some(HeldFlower {
            flower_idx: idx,
            depth_z,
            grab_offset,
            pos: wp,
            vel: [0.0; 3],
            tilt: [0.0; 3],
            base_rot: rot,
            age: 0.0,
        });

        self.head_growth[idx].regrow_timer = 0.0;
        self.head_growth[idx].hover_scale = 1.0;
        self.head_growth[idx].pull_off = [0.0; 3];
        self.head_growth[idx].pull_vel = [0.0; 3];
        self.grab = None;
        self.hovered_head = None;
        self.breeze_pulse = self.breeze_pulse.max(0.60);
        true
    }

    fn release_held(&mut self) {
        let Some(h) = self.held.take() else {
            return;
        };
        let seq = self.pluck_seq;
        let hash = seq
            .wrapping_mul(1_664_525)
            .wrapping_add((h.flower_idx as u32).wrapping_mul(1_013_904_223));
        let u0 = ((hash & 0xFFFF) as f64) / 65535.0;
        let u1 = (((hash >> 16) & 0xFFFF) as f64) / 65535.0;
        let side = if seq % 2 == 0 { 1.0 } else { -1.0 };

        if self.falling.len() >= MAX_FALLING {
            self.falling.remove(0);
        }
        // Preserve gentle hand momentum on release; if released still, add a soft float drift.
        let vx = (h.vel[0] * 0.45 + side * (0.28 + 0.24 * u0)).clamp(-2.2, 2.2);
        let vy = (h.vel[1] * 0.35 + 0.22 * u1).clamp(-0.6, 1.4);
        self.falling.push(FallingFlower {
            flower_idx: h.flower_idx,
            pos: h.pos,
            vel: [vx, vy, 0.14 + 0.14 * u0],
            tumble: h.tilt,
            tumble_vel: [
                1.20 + 1.05 * u1,
                side * (0.90 + 1.20 * u0),
                side * (1.35 + 1.15 * u1),
            ],
            base_rot: h.base_rot,
            sway_phase: u0 * std::f64::consts::TAU,
            age: 0.0,
            alpha: 1.0,
        });
    }

    pub fn handle_mouse(&mut self, kind: i32, x: f32, y: f32) -> bool {
        if kind == 3 {
            self.pointer_active = false;
            self.mouse_tx = 0.0;
            self.mouse_ty = 0.0;
            self.grab = None;
            self.release_held();
            self.hovered_head = None;
            return false;
        }
        self.pointer_x = x;
        self.pointer_y = y;
        self.pointer_active = true;

        // While holding or tugging a flower, pause global camera rotation so pulling feels anchored.
        let busy_flower = self.grab.is_some() || self.held.is_some();
        if !busy_flower {
            if self.params.mouse_rotate {
                self.mouse_tx = ((x / self.w_css.max(1.0)) as f64 * 2.0 - 1.0).clamp(-1.0, 1.0);
                self.mouse_ty = ((y / self.h_css.max(1.0)) as f64 * 2.0 - 1.0).clamp(-1.0, 1.0);
            } else {
                self.mouse_tx = 0.0;
                self.mouse_ty = 0.0;
            }
        }

        if kind == 2 {
            // Release mouse: drop held flower, or let an un-snapped tugged flower spring back.
            if self.held.is_some() {
                self.release_held();
                return true;
            }
            if self.grab.take().is_some() {
                return true;
            }
            return false;
        }

        if kind == 1 {
            if self.params.pluckable {
                if let Some(idx) = self.pick_flower_at(x, y) {
                    // Do NOT pluck immediately on press — start tugging on the stem!
                    self.grab = Some(FlowerGrab {
                        flower_idx: idx,
                        start_x: x,
                        start_y: y,
                        tension: 0.0,
                    });
                    self.hovered_head = Some(idx);
                    return true;
                }
            }
            // Soft organic breeze ripple when clicking empty backdrop
            self.breeze_pulse = 1.0;
            return true;
        }

        // kind == 0: pointer move / drag
        if self.params.pluckable {
            if let Some(mut g) = self.grab {
                let dx = x - g.start_x;
                let dy = y - g.start_y;
                let dist_css = (dx * dx + dy * dy).sqrt();
                let thresh = self.snap_threshold_css();
                g.tension = (dist_css / thresh).clamp(0.0, 1.0) as f64;
                if dist_css >= thresh {
                    // Pulled far enough -> SNAP free into the user's hand (held, NOT dropped yet!).
                    self.detach_to_held(g.flower_idx, x, y, true);
                    return true;
                }
                // Stretch flower elastically toward cursor while attached to its stem.
                let pose = self.head_poses[g.flower_idx];
                let rot = self.rotation_matrix();
                let q = mul_mat3_vec3(&rot, pose.pivot);
                let start_w = self.screen_to_world_at_depth(g.start_x, g.start_y, q[2] as f64);
                let cur_w = self.screen_to_world_at_depth(x, y, q[2] as f64);
                let resist = 0.56; // Firm stem tug resistance
                let dw = [
                    (cur_w[0] - start_w[0]) * resist,
                    (cur_w[1] - start_w[1]) * resist,
                    0.0,
                ];
                self.head_growth[g.flower_idx].pull_off = self.world_delta_to_local(dw);
                self.head_growth[g.flower_idx].pull_vel = [0.0; 3];
                self.grab = Some(g);
                return true;
            }
            if self.held.is_some() {
                return true;
            }
            self.hovered_head = self.pick_flower_at(x, y);
        } else {
            self.hovered_head = None;
        }
        false
    }

    pub fn step(&mut self, dt_raw: f32) {
        let dt = (dt_raw as f64).clamp(0.0, 0.05);
        self.anim_time += dt * self.params.speed as f64;
        let m_k = 1.0 - (-3.1 * dt).exp();
        self.mouse_x += (self.mouse_tx - self.mouse_x) * m_k;
        self.mouse_y += (self.mouse_ty - self.mouse_y) * m_k;

        let s_k = 1.0 - (-3.6 * dt).exp();
        self.shift_x += (self.target_shift_x - self.shift_x) * s_k;

        if self.breeze_pulse > 0.0 {
            self.breeze_pulse = (self.breeze_pulse - dt * 0.52).max(0.0);
        }

        // Advance regrowth, hover perk, and elastic stem snap-back spring
        let grabbed_idx = self.grab.map(|g| g.flower_idx);
        let h_k = 1.0 - (-10.0 * dt).exp();
        for (i, g) in self.head_growth.iter_mut().enumerate() {
            if g.regrow_timer >= 0.0 {
                g.regrow_timer += dt;
                if g.regrow_timer >= REGROW_DELAY + REGROW_DUR {
                    g.regrow_timer = -1.0;
                }
            }
            let target_hover = if (self.hovered_head == Some(i) || grabbed_idx == Some(i))
                && self.params.pluckable
            {
                1.06
            } else {
                1.0
            };
            g.hover_scale += (target_hover - g.hover_scale) * h_k;

            // Spring back cleanly to stem tip when released before snapping
            if grabbed_idx != Some(i) {
                let k_spring = 180.0;
                let damp = 14.0;
                for axis in 0..3 {
                    let acc = -k_spring * g.pull_off[axis] - damp * g.pull_vel[axis];
                    g.pull_vel[axis] += acc * dt;
                    g.pull_off[axis] += g.pull_vel[axis] * dt;
                    if g.pull_off[axis].abs() < 1e-4 && g.pull_vel[axis].abs() < 1e-3 {
                        g.pull_off[axis] = 0.0;
                        g.pull_vel[axis] = 0.0;
                    }
                }
            }
        }

        // Smoothly carry held flower under cursor (zero gravity while mouse button is held!)
        if let Some(mut h) = self.held {
            h.age += dt;
            let cursor_w = self.screen_to_world_at_depth(self.pointer_x, self.pointer_y, h.depth_z);
            let target = [
                cursor_w[0] + h.grab_offset[0],
                cursor_w[1] + h.grab_offset[1],
                h.depth_z,
            ];
            let follow = 1.0 - (-18.0 * dt).exp();
            let prev = h.pos;
            h.pos[0] += (target[0] - h.pos[0]) * follow;
            h.pos[1] += (target[1] - h.pos[1]) * follow;
            h.pos[2] = h.depth_z;
            if dt > 1e-4 {
                let ivx = (h.pos[0] - prev[0]) / dt;
                let ivy = (h.pos[1] - prev[1]) / dt;
                let v_k = 1.0 - (-12.0 * dt).exp();
                h.vel[0] += (ivx - h.vel[0]) * v_k;
                h.vel[1] += (ivy - h.vel[1]) * v_k;
            }
            // Gentle pendulum dangle tilt reacting to hand speed
            let tx = (h.vel[1] * 0.14).clamp(-0.45, 0.45);
            let tz = (-h.vel[0] * 0.22).clamp(-0.65, 0.65);
            let t_k = 1.0 - (-9.0 * dt).exp();
            h.tilt[0] += (tx - h.tilt[0]) * t_k;
            h.tilt[1] += (0.18 * (h.age * 1.9).sin() - h.tilt[1]) * t_k;
            h.tilt[2] += (tz - h.tilt[2]) * t_k;
            self.held = Some(h);
        }

        // Step falling blossoms with gravity, gentle breeze sway, air drag & 3D tumble
        let drag = (-0.75 * dt).exp();
        for f in &mut self.falling {
            f.age += dt;
            f.vel[1] -= 2.15 * dt;
            f.vel[0] *= drag;
            f.vel[2] *= (-0.9 * dt).exp();
            let sway_vx = (f.age * 3.1 + f.sway_phase).sin() * 0.34;
            f.pos[0] += (f.vel[0] + sway_vx) * dt;
            f.pos[1] += f.vel[1] * dt;
            f.pos[2] += f.vel[2] * dt;
            f.tumble[0] += f.tumble_vel[0] * dt;
            f.tumble[1] += f.tumble_vel[1] * dt;
            f.tumble[2] += f.tumble_vel[2] * dt;

            if f.pos[1] < -2.35 || f.age > 2.35 {
                let by_y = ((f.pos[1] + 3.45) / 1.1).clamp(0.0, 1.0);
                let by_age = (1.0 - (f.age - 2.35) / 0.85).clamp(0.0, 1.0);
                f.alpha = by_y.min(by_age) as f32;
            } else {
                f.alpha = 1.0;
            }
        }
        self.falling
            .retain(|f| f.alpha > 0.01 && f.age < 3.5 && f.pos[1] > -3.6);
    }

    /// Column-major 3x3 rotation matrix `R = Rx * Ry` matching `lily.html`.
    pub fn rotation_matrix(&self) -> [f32; 9] {
        let t = self.anim_time;
        let ay = (t * 0.23).sin() * 0.10 + self.mouse_x * 0.28;
        let ax = (t * 0.17 + 1.0).sin() * 0.04 + self.mouse_y * 0.16;
        let (sy, cy) = ay.sin_cos();
        let (sx, cx) = ax.sin_cos();
        [
            cy as f32,
            (sx * sy) as f32,
            (-cx * sy) as f32,
            0.0,
            cx as f32,
            sx as f32,
            sy as f32,
            (-sx * cy) as f32,
            (cx * cy) as f32,
        ]
    }
}

// ============================================================================
// 4. OPENGL 3.3 CORE RENDERER
// ============================================================================

struct GpuBuf {
    vao: GLuint,
    vbo: GLuint,
    count: GLsizei,
}

impl GpuBuf {
    unsafe fn new(gl: &GlFns) -> Self {
        let mut vao = 0;
        let mut vbo = 0;
        (gl.GenVertexArrays)(1, &mut vao);
        (gl.GenBuffers)(1, &mut vbo);
        (gl.BindVertexArray)(vao);
        (gl.BindBuffer)(GL_ARRAY_BUFFER, vbo);
        let stride = size_of::<LilyVertex>() as GLsizei;
        (gl.EnableVertexAttribArray)(0);
        (gl.VertexAttribPointer)(0, 3, GL_FLOAT, GL_FALSE, stride, 0 as *const c_void);
        (gl.EnableVertexAttribArray)(1);
        (gl.VertexAttribPointer)(1, 3, GL_FLOAT, GL_FALSE, stride, 12 as *const c_void);
        (gl.EnableVertexAttribArray)(2);
        (gl.VertexAttribPointer)(2, 3, GL_FLOAT, GL_FALSE, stride, 24 as *const c_void);
        (gl.EnableVertexAttribArray)(3);
        (gl.VertexAttribPointer)(3, 2, GL_FLOAT, GL_FALSE, stride, 36 as *const c_void);
        (gl.BindVertexArray)(0);
        (gl.BindBuffer)(GL_ARRAY_BUFFER, 0);
        Self { vao, vbo, count: 0 }
    }

    unsafe fn upload(&mut self, gl: &GlFns, verts: &[LilyVertex]) {
        (gl.BindBuffer)(GL_ARRAY_BUFFER, self.vbo);
        let byte_len = (verts.len() * size_of::<LilyVertex>()) as GLsizeiptr;
        (gl.BufferData)(
            GL_ARRAY_BUFFER,
            byte_len,
            verts.as_ptr() as *const c_void,
            GL_STATIC_DRAW,
        );
        (gl.BindBuffer)(GL_ARRAY_BUFFER, 0);
        self.count = verts.len() as GLsizei;
    }

    unsafe fn destroy(&mut self, gl: &GlFns) {
        if self.vbo != 0 {
            (gl.DeleteBuffers)(1, &self.vbo);
            self.vbo = 0;
        }
        if self.vao != 0 {
            (gl.DeleteVertexArrays)(1, &self.vao);
            self.vao = 0;
        }
        self.count = 0;
    }
}

pub struct LilyRenderer {
    prog_bg: GLuint,
    prog_scrim: GLuint,
    prog_lily: GLuint,
    dummy_vao: GLuint,

    buf_pts: GpuBuf,
    buf_hair: GpuBuf,
    buf_conn: GpuBuf,
    static_pts_count: usize,
    static_hair_count: usize,
    heads: Vec<FlowerHead>,
    uploaded_geom_rev: u64,

    // Background uniforms
    u_bg_style: GLint,
    u_bg_tint: GLint,
    u_bg_aspect: GLint,

    // Scrim uniforms
    u_sc_res: GLint,
    u_sc_icon_count: GLint,
    u_sc_icons: GLint,

    // Lily point/line uniforms
    u_r: GLint,
    u_local_rot: GLint,
    u_pivot: GLint,
    u_drop_off: GLint,
    u_scale: GLint,
    u_detached: GLint,
    u_t: GLint,
    u_f: GLint,
    u_asp: GLint,
    u_ps: GLint,
    u_alpha: GLint,
    u_bias: GLint,
    u_hair: GLint,
    u_amp: GLint,
    u_shift_x: GLint,
}

impl LilyRenderer {
    pub unsafe fn new(gl: &GlFns) -> Result<Self, String> {
        let prog_bg = gl.compile_program(crate::shaders::FULLSCREEN_VERT, LILY_BG_FRAG)?;
        let prog_scrim = match gl.compile_program(crate::shaders::FULLSCREEN_VERT, LILY_SCRIM_FRAG) {
            Ok(p) => p,
            Err(e) => {
                (gl.DeleteProgram)(prog_bg);
                return Err(e);
            }
        };
        let prog_lily = match gl.compile_program(LILY_VERT, LILY_FRAG) {
            Ok(p) => p,
            Err(e) => {
                (gl.DeleteProgram)(prog_scrim);
                (gl.DeleteProgram)(prog_bg);
                return Err(e);
            }
        };

        let mut dummy_vao = 0;
        (gl.GenVertexArrays)(1, &mut dummy_vao);

        let buf_pts = GpuBuf::new(gl);
        let buf_hair = GpuBuf::new(gl);
        let buf_conn = GpuBuf::new(gl);

        Ok(Self {
            prog_bg,
            prog_scrim,
            prog_lily,
            dummy_vao,
            buf_pts,
            buf_hair,
            buf_conn,
            static_pts_count: 0,
            static_hair_count: 0,
            heads: Vec::new(),
            uploaded_geom_rev: 0,
            u_bg_style: gl.uniform_loc(prog_bg, "u_bg_style"),
            u_bg_tint: gl.uniform_loc(prog_bg, "u_tint"),
            u_bg_aspect: gl.uniform_loc(prog_bg, "u_aspect"),
            u_sc_res: gl.uniform_loc(prog_scrim, "u_res"),
            u_sc_icon_count: gl.uniform_loc(prog_scrim, "u_icon_count"),
            u_sc_icons: gl.uniform_loc(prog_scrim, "u_icons"),
            u_r: gl.uniform_loc(prog_lily, "uR"),
            u_local_rot: gl.uniform_loc(prog_lily, "uLocalRot"),
            u_pivot: gl.uniform_loc(prog_lily, "uPivot"),
            u_drop_off: gl.uniform_loc(prog_lily, "uDropOff"),
            u_scale: gl.uniform_loc(prog_lily, "uScale"),
            u_detached: gl.uniform_loc(prog_lily, "uDetached"),
            u_t: gl.uniform_loc(prog_lily, "uT"),
            u_f: gl.uniform_loc(prog_lily, "uF"),
            u_asp: gl.uniform_loc(prog_lily, "uAsp"),
            u_ps: gl.uniform_loc(prog_lily, "uPs"),
            u_alpha: gl.uniform_loc(prog_lily, "uAlpha"),
            u_bias: gl.uniform_loc(prog_lily, "uBias"),
            u_hair: gl.uniform_loc(prog_lily, "uHair"),
            u_amp: gl.uniform_loc(prog_lily, "uAmp"),
            u_shift_x: gl.uniform_loc(prog_lily, "uShiftX"),
        })
    }

    pub unsafe fn destroy(&mut self, gl: &GlFns) {
        self.buf_pts.destroy(gl);
        self.buf_hair.destroy(gl);
        self.buf_conn.destroy(gl);
        if self.dummy_vao != 0 {
            (gl.DeleteVertexArrays)(1, &self.dummy_vao);
            self.dummy_vao = 0;
        }
        if self.prog_lily != 0 {
            (gl.DeleteProgram)(self.prog_lily);
            self.prog_lily = 0;
        }
        if self.prog_scrim != 0 {
            (gl.DeleteProgram)(self.prog_scrim);
            self.prog_scrim = 0;
        }
        if self.prog_bg != 0 {
            (gl.DeleteProgram)(self.prog_bg);
            self.prog_bg = 0;
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn set_xform(
        &self,
        gl: &GlFns,
        detached: bool,
        pivot: [f32; 3],
        drop_off: [f32; 3],
        local_rot: &[f32; 9],
        scale: f32,
    ) {
        (gl.Uniform1i)(self.u_detached, if detached { 1 } else { 0 });
        (gl.Uniform3f)(self.u_pivot, pivot[0], pivot[1], pivot[2]);
        (gl.Uniform3f)(self.u_drop_off, drop_off[0], drop_off[1], drop_off[2]);
        (gl.UniformMatrix3fv)(self.u_local_rot, 1, GL_FALSE, local_rot.as_ptr());
        (gl.Uniform1f)(self.u_scale, scale);
    }

    pub unsafe fn render(&mut self, gl: &GlFns, st: &mut AppState) {
        let pw = st.width_px.max(64);
        let ph = st.height_px.max(64);
        let dpr = st.dpi_scale.max(0.5);
        let css_w = st.css_w();
        let css_h = st.css_h();

        let ls = &mut st.lily;
        ls.resize(css_w, css_h, dpr);

        if self.uploaded_geom_rev != ls.geom_rev {
            let scene = if ls.params.flower == 1 {
                build_jasmine(ls.params.palette)
            } else {
                build_scene(ls.params.palette, ls.low_mode)
            };
            self.buf_pts.upload(gl, &scene.pts);
            self.buf_hair.upload(gl, &scene.hair);
            self.buf_conn.upload(gl, &scene.conn);
            self.static_pts_count = scene.static_pts_count;
            self.static_hair_count = scene.static_hair_count;
            self.heads = scene.heads;
            self.uploaded_geom_rev = ls.geom_rev;
        }

        let asp = pw as f32 / ph as f32;
        let t = ls.anim_time as f32;
        let base_f = (6.0f32 / 2.0).min(6.0 * asp / 1.8);
        let u_f = base_f * ls.params.zoom;
        let base_ps = ((ph as f32).min(pw as f32 * 1.2) / 900.0 * 2.5).max(1.6);
        let u_ps = (base_ps * ls.params.point_size).max(1.0);
        let u_hair = (1.0 + 0.45 * (t * 0.55).sin()) * ls.params.hair_length;
        let u_amp = 1.0 + ls.breeze_pulse as f32 * 0.9;
        let rot = ls.rotation_matrix();
        let bg_tint = if ls.params.flower == 1 {
            jasmine_accent(ls.params.palette)
        } else {
            let pal = palette_colors(ls.params.palette);
            [
                pal.crimson[0] as f32,
                pal.crimson[1] as f32,
                pal.crimson[2] as f32,
            ]
        };

        (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
        (gl.Viewport)(0, 0, pw, ph);
        (gl.Disable)(GL_SCISSOR_TEST);
        (gl.Disable)(GL_CULL_FACE);

        // Clear color & depth buffer (DepthMask MUST be true before clearing depth).
        (gl.DepthMask)(GL_TRUE);
        (gl.ClearColor)(0.0, 0.0, 0.0, 1.0);
        (gl.Clear)(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);

        // Pass 1: Background (pure obsidian black or soft palette-tinted vignette)
        (gl.Disable)(GL_DEPTH_TEST);
        (gl.Disable)(GL_BLEND);
        (gl.DepthMask)(GL_FALSE);
        (gl.UseProgram)(self.prog_bg);
        (gl.Uniform1i)(self.u_bg_style, ls.params.bg_style as GLint);
        (gl.Uniform3f)(self.u_bg_tint, bg_tint[0], bg_tint[1], bg_tint[2]);
        (gl.Uniform1f)(self.u_bg_aspect, asp);
        (gl.BindVertexArray)(self.dummy_vao);
        (gl.DrawArrays)(GL_TRIANGLES, 0, 3);

        // Pass 2: Opaque surface points (stems/leaves + standing/regrowing heads + opaque falling)
        (gl.Enable)(GL_DEPTH_TEST);
        (gl.DepthFunc)(GL_LEQUAL);
        (gl.Enable)(GL_PROGRAM_POINT_SIZE);
        (gl.Disable)(GL_BLEND);
        (gl.DepthMask)(GL_TRUE);

        (gl.UseProgram)(self.prog_lily);
        (gl.UniformMatrix3fv)(self.u_r, 1, GL_FALSE, rot.as_ptr());
        (gl.Uniform1f)(self.u_t, t);
        (gl.Uniform1f)(self.u_f, u_f);
        (gl.Uniform1f)(self.u_asp, asp);
        (gl.Uniform1f)(self.u_ps, u_ps);
        (gl.Uniform1f)(self.u_hair, u_hair);
        (gl.Uniform1f)(self.u_amp, u_amp);
        (gl.Uniform1f)(self.u_shift_x, ls.shift_x as f32);
        (gl.Uniform1f)(self.u_alpha, 1.0);
        (gl.Uniform1f)(self.u_bias, 0.0);

        (gl.BindVertexArray)(self.buf_pts.vao);
        self.set_xform(gl, false, [0.0; 3], [0.0; 3], &IDENTITY_MAT3, 1.0);
        if self.static_pts_count > 0 {
            (gl.DrawArrays)(GL_POINTS, 0, self.static_pts_count as GLsizei);
        }

        for (i, head) in self.heads.iter().enumerate() {
            let Some(g) = ls.head_growth.get(i) else {
                continue;
            };
            let sc = g.scale();
            if sc <= 0.004 || head.pts_count == 0 {
                continue;
            }
            let mut pull = [g.pull_off[0] as f32, g.pull_off[1] as f32, g.pull_off[2] as f32];
            let mut tilt_angle = g.unfurl_angle();
            let mut tilt_axis = head.axis;
            if let Some(grab) = ls.grab {
                if grab.flower_idx == i {
                    let vib = (ls.anim_time * 46.0).sin() as f32 * 0.016 * (grab.tension as f32).powi(2);
                    pull[0] += vib;
                    pull[1] -= vib * 0.6;
                    let plen = (pull[0] * pull[0] + pull[1] * pull[1]).sqrt();
                    if plen > 1e-4 {
                        tilt_axis = [-pull[1] / plen, pull[0] / plen, 0.25];
                        tilt_angle = (grab.tension as f32) * 0.42;
                    }
                }
            }
            let local_rot = axis_angle_mat3(tilt_axis, tilt_angle);
            self.set_xform(gl, false, head.pivot, pull, &local_rot, sc);
            (gl.DrawArrays)(GL_POINTS, head.pts_start as GLint, head.pts_count as GLsizei);
        }

        if let Some(h) = ls.held {
            if let Some(head) = self.heads.get(h.flower_idx) {
                let tilt = euler_mat3(h.tilt[0], h.tilt[1], h.tilt[2]);
                let local_rot = mul_mat3(&tilt, &h.base_rot);
                let drop = [h.pos[0] as f32, h.pos[1] as f32, h.pos[2] as f32];
                self.set_xform(gl, true, head.pivot, drop, &local_rot, 1.0);
                (gl.DrawArrays)(GL_POINTS, head.pts_start as GLint, head.pts_count as GLsizei);
            }
        }

        for f in &ls.falling {
            if f.alpha < 0.99 {
                continue;
            }
            let Some(head) = self.heads.get(f.flower_idx) else {
                continue;
            };
            let tumble = euler_mat3(f.tumble[0], f.tumble[1], f.tumble[2]);
            let local_rot = mul_mat3(&tumble, &f.base_rot);
            let drop = [f.pos[0] as f32, f.pos[1] as f32, f.pos[2] as f32];
            self.set_xform(gl, true, head.pivot, drop, &local_rot, 1.0);
            (gl.DrawArrays)(GL_POINTS, head.pts_start as GLint, head.pts_count as GLsizei);
        }

        // Pass 3: Blended fading falling points + connecting lines + fluttering hairs
        //         (BlendFuncSeparate keeps destination alpha strictly 1.0)
        (gl.Enable)(GL_BLEND);
        (gl.BlendFuncSeparate)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, GL_ZERO, GL_ONE);
        (gl.DepthMask)(GL_FALSE);

        for f in &ls.falling {
            if f.alpha >= 0.99 || f.alpha <= 0.01 {
                continue;
            }
            let Some(head) = self.heads.get(f.flower_idx) else {
                continue;
            };
            let tumble = euler_mat3(f.tumble[0], f.tumble[1], f.tumble[2]);
            let local_rot = mul_mat3(&tumble, &f.base_rot);
            let drop = [f.pos[0] as f32, f.pos[1] as f32, f.pos[2] as f32];
            (gl.Uniform1f)(self.u_alpha, f.alpha);
            (gl.Uniform1f)(self.u_bias, 0.0);
            self.set_xform(gl, true, head.pivot, drop, &local_rot, 1.0);
            (gl.DrawArrays)(GL_POINTS, head.pts_start as GLint, head.pts_count as GLsizei);
        }

        let conn_alpha = (0.20 * ls.params.conn_opacity).clamp(0.0, 0.95);
        if conn_alpha > 0.002 && self.buf_conn.count > 0 {
            self.set_xform(gl, false, [0.0; 3], [0.0; 3], &IDENTITY_MAT3, 1.0);
            (gl.Uniform1f)(self.u_alpha, conn_alpha);
            (gl.Uniform1f)(self.u_bias, 0.0);
            (gl.BindVertexArray)(self.buf_conn.vao);
            (gl.DrawArrays)(GL_LINES, 0, self.buf_conn.count);
        }

        if ls.params.hair_length > 0.001 && self.buf_hair.count > 0 {
            (gl.Uniform1f)(self.u_bias, 0.004);
            (gl.BindVertexArray)(self.buf_hair.vao);

            if self.static_hair_count > 0 {
                (gl.Uniform1f)(self.u_alpha, 0.70);
                self.set_xform(gl, false, [0.0; 3], [0.0; 3], &IDENTITY_MAT3, 1.0);
                (gl.DrawArrays)(GL_LINES, 0, self.static_hair_count as GLsizei);
            }

            for (i, head) in self.heads.iter().enumerate() {
                if head.hair_count == 0 {
                    continue;
                }
                let Some(g) = ls.head_growth.get(i) else {
                    continue;
                };
                let sc = g.scale();
                if sc <= 0.004 {
                    continue;
                }
                let mut pull = [g.pull_off[0] as f32, g.pull_off[1] as f32, g.pull_off[2] as f32];
                let mut tilt_angle = g.unfurl_angle();
                let mut tilt_axis = head.axis;
                if let Some(grab) = ls.grab {
                    if grab.flower_idx == i {
                        let vib = (ls.anim_time * 46.0).sin() as f32 * 0.016 * (grab.tension as f32).powi(2);
                        pull[0] += vib;
                        pull[1] -= vib * 0.6;
                        let plen = (pull[0] * pull[0] + pull[1] * pull[1]).sqrt();
                        if plen > 1e-4 {
                            tilt_axis = [-pull[1] / plen, pull[0] / plen, 0.25];
                            tilt_angle = (grab.tension as f32) * 0.42;
                        }
                    }
                }
                let local_rot = axis_angle_mat3(tilt_axis, tilt_angle);
                (gl.Uniform1f)(self.u_alpha, 0.70);
                self.set_xform(gl, false, head.pivot, pull, &local_rot, sc);
                (gl.DrawArrays)(GL_LINES, head.hair_start as GLint, head.hair_count as GLsizei);
            }

            if let Some(h) = ls.held {
                if let Some(head) = self.heads.get(h.flower_idx) {
                    if head.hair_count > 0 {
                        let tilt = euler_mat3(h.tilt[0], h.tilt[1], h.tilt[2]);
                        let local_rot = mul_mat3(&tilt, &h.base_rot);
                        let drop = [h.pos[0] as f32, h.pos[1] as f32, h.pos[2] as f32];
                        (gl.Uniform1f)(self.u_alpha, 0.70);
                        self.set_xform(gl, true, head.pivot, drop, &local_rot, 1.0);
                        (gl.DrawArrays)(GL_LINES, head.hair_start as GLint, head.hair_count as GLsizei);
                    }
                }
            }

            for f in &ls.falling {
                if f.alpha <= 0.01 {
                    continue;
                }
                let Some(head) = self.heads.get(f.flower_idx) else {
                    continue;
                };
                if head.hair_count == 0 {
                    continue;
                }
                let tumble = euler_mat3(f.tumble[0], f.tumble[1], f.tumble[2]);
                let local_rot = mul_mat3(&tumble, &f.base_rot);
                let drop = [f.pos[0] as f32, f.pos[1] as f32, f.pos[2] as f32];
                (gl.Uniform1f)(self.u_alpha, 0.70 * f.alpha);
                self.set_xform(gl, true, head.pivot, drop, &local_rot, 1.0);
                (gl.DrawArrays)(GL_LINES, head.hair_start as GLint, head.hair_count as GLsizei);
            }
        }

        // Pass 4: Subtle dark rounded scrim behind desktop icons for label contrast
        let ic_cnt = if ls.params.adaptive && ls.icons_visible {
            ls.icons.len().min(24)
        } else {
            0
        };
        if ic_cnt > 0 {
            (gl.Disable)(GL_DEPTH_TEST);
            (gl.UseProgram)(self.prog_scrim);
            (gl.Uniform2f)(self.u_sc_res, pw as f32, ph as f32);
            (gl.Uniform1i)(self.u_sc_icon_count, ic_cnt as GLint);
            let mut ibuf = [0.0f32; 24 * 4];
            for (i, ic) in ls.icons.iter().take(24).enumerate() {
                ibuf[i * 4] = ic.x * dpr;
                ibuf[i * 4 + 1] = ic.y * dpr;
                ibuf[i * 4 + 2] = ic.w * dpr;
                ibuf[i * 4 + 3] = ic.h * dpr;
            }
            (gl.Uniform4fv)(self.u_sc_icons, ic_cnt as GLsizei, ibuf.as_ptr());
            (gl.BindVertexArray)(self.dummy_vao);
            (gl.DrawArrays)(GL_TRIANGLES, 0, 3);
        }

        // Restore GL state cleanly for host / transitions / overlays
        (gl.BindVertexArray)(0);
        (gl.DepthMask)(GL_TRUE);
        (gl.Disable)(GL_DEPTH_TEST);
        (gl.Disable)(GL_PROGRAM_POINT_SIZE);
        (gl.Disable)(GL_BLEND);
    }
}

// ============================================================================
// 5. UNIT & GPU RENDER TESTS
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_heads_cover_buffers(scene: &geometry::LilySceneData, expected_heads: usize) {
        assert_eq!(scene.heads.len(), expected_heads);
        let mut p_cursor = scene.static_pts_count;
        let mut h_cursor = scene.static_hair_count;
        for head in &scene.heads {
            assert_eq!(head.pts_start, p_cursor, "pts ranges must be contiguous");
            assert_eq!(head.hair_start, h_cursor, "hair ranges must be contiguous");
            p_cursor += head.pts_count;
            h_cursor += head.hair_count;
        }
        assert_eq!(p_cursor, scene.pts.len(), "all pts must be covered");
        assert_eq!(h_cursor, scene.hair.len(), "all hair must be covered");
    }

    #[test]
    fn geometry_matches_upstream_prng_and_preserves_full_density() {
        let (a, s_end) = geometry::build_scene_with_rng_trace(0);
        let b = build_scene(0, false);
        let low = build_scene(0, true);
        assert_eq!(a.pts.len(), 373_060, "expected exact upstream point count");
        assert_eq!(a.hair.len(), 32_420, "expected exact upstream hair vertex count");
        assert_eq!(a.conn.len(), 12_000, "expected 6000 connecting line pairs");
        assert_eq!(s_end, 834_312_654, "expected exact upstream PRNG end state");
        assert_heads_cover_buffers(&a, 5);
        assert_eq!(a.pts[0].pos, b.pts[0].pos);
        assert_eq!(a.pts[12345].col, b.pts[12345].col);
        assert_eq!(a.conn[77].pos, b.conn[77].pos);
        assert_eq!(low.pts.len(), a.pts.len());
        assert_eq!(low.hair.len(), a.hair.len());
        assert_eq!(low.conn.len(), a.conn.len());
    }

    #[test]
    fn jasmine_matches_upstream_prng_and_counts() {
        let (j, s_end) = jasmine::build_jasmine_with_rng_trace(0);
        assert_eq!(j.pts.len(), 173_100, "expected exact upstream jasmine point count");
        assert_eq!(j.hair.len(), 2_050, "expected exact upstream jasmine hair count");
        assert_eq!(j.conn.len(), 12_000, "expected 6000 connecting line pairs");
        assert_eq!(s_end, 120_377_190, "expected exact upstream jasmine PRNG end state");
        assert_heads_cover_buffers(&j, 8);
    }

    #[test]
    fn params_parsing_enums_and_clamping() {
        let mut raw = HashMap::new();
        raw.insert("flower".into(), Value::String("jasmine".into()));
        raw.insert("palette".into(), Value::String("violet".into()));
        raw.insert("bgStyle".into(), Value::String("midnight".into()));
        raw.insert("zoom".into(), Value::from(1.25));
        raw.insert("pointSize".into(), Value::from(99.0));
        raw.insert("hairLength".into(), Value::from(0.5));
        raw.insert("connOpacity".into(), Value::from(1.6));
        raw.insert("speed".into(), Value::from(0.0));
        raw.insert("mouseRotate".into(), Value::from(0));
        raw.insert("pluckable".into(), Value::Bool(false));
        raw.insert("adaptive".into(), Value::Bool(false));

        let p = LilyParams::from_raw_params(&raw);
        assert_eq!(p.flower, 1);
        assert_eq!(p.palette, 2);
        assert_eq!(p.bg_style, 2);
        assert!((p.zoom - 1.25).abs() < 1e-5);
        assert!((p.point_size - 2.0).abs() < 1e-5);
        assert!((p.hair_length - 0.5).abs() < 1e-5);
        assert!((p.conn_opacity - 1.6).abs() < 1e-5);
        assert!((p.speed - 0.0).abs() < 1e-5);
        assert!(!p.mouse_rotate);
        assert!(!p.pluckable);
        assert!(!p.adaptive);
    }

    #[test]
    fn resize_threshold_and_icon_shift_adaptation() {
        let mut st = LilyState::new(1280.0, 720.0, 1.0);
        let r0 = st.rev;
        st.resize(1280.2, 720.2, 1.0);
        assert_eq!(st.rev, r0, "sub-0.5px resize must not bump rev");
        st.resize(1920.0, 1080.0, 1.0);
        assert_ne!(st.rev, r0);

        let left_icons = [
            Rect { x: 24.0, y: 40.0, w: 80.0, h: 90.0 },
            Rect { x: 24.0, y: 150.0, w: 80.0, h: 90.0 },
        ];
        st.set_icons(&left_icons, true);
        assert!(st.target_shift_x > 0.1, "expected rightward shift, got {}", st.target_shift_x);
        for _ in 0..60 {
            st.step(0.033);
        }
        assert!(st.shift_x > 0.1, "expected smoothed shift_x > 0.1, got {}", st.shift_x);

        st.set_icons(&[], false);
        assert_eq!(st.target_shift_x, 0.0);
    }

    #[test]
    fn pluck_fall_gravity_regrowth_and_hit_testing() {
        let mut st = LilyState::new(1280.0, 720.0, 1.0);
        // Project the upper-left lily bloom (head 2)
        let (sx, sy, _, _) = st.project_head(&st.head_poses[2], 1.0);
        assert_eq!(st.pick_flower_at(sx, sy), Some(2));

        // 1. Pressing WITHOUT pulling must grab, NOT pluck!
        assert!(st.handle_mouse(1, sx, sy));
        assert!(st.grab.is_some());
        assert!(st.held.is_none());
        assert!(st.falling.is_empty());
        assert_eq!(st.head_growth[2].regrow_timer, -1.0);

        // 2. Small tug (< snap threshold) stretches flower elastically, releasing snaps it back!
        assert!(st.handle_mouse(0, sx + 25.0, sy + 10.0));
        assert!(st.grab.is_some());
        assert!(st.held.is_none());
        assert!(st.head_growth[2].pull_off[0].abs() > 0.02);
        assert!(st.handle_mouse(2, sx + 25.0, sy + 10.0));
        assert!(st.grab.is_none());
        assert!(st.held.is_none());
        assert!(st.falling.is_empty());
        for _ in 0..40 {
            st.step(0.03);
        }
        assert!(st.head_growth[2].pull_off[0].abs() < 0.01);

        // 3. Pulling past threshold SNAPS flower into `held` — stays aloft while holding!
        assert!(st.handle_mouse(1, sx, sy));
        let pull_x = sx + 140.0;
        let pull_y = sy + 30.0;
        assert!(st.handle_mouse(0, pull_x, pull_y));
        assert!(st.grab.is_none());
        assert!(st.held.is_some());
        assert!(st.falling.is_empty());
        let held_y0 = st.held.unwrap().pos[1];
        for _ in 0..25 {
            st.step(0.03);
        }
        assert!(st.held.is_some(), "held flower must NOT fall while mouse button is held");
        assert!(
            (st.held.unwrap().pos[1] - held_y0).abs() < 0.25,
            "held flower must stay near cursor while held"
        );

        // 4. Releasing drops it under gravity & regrows new flower on stem!
        assert!(st.handle_mouse(2, pull_x, pull_y));
        assert!(st.held.is_none());
        assert_eq!(st.falling.len(), 1);
        let y0 = st.falling[0].pos[1];
        for _ in 0..38 {
            st.step(0.03);
        }
        assert!(
            st.falling[0].pos[1] < y0 - 0.15,
            "expected flower to fall below release y={y0}, got {}",
            st.falling[0].pos[1]
        );
        let mid_sc = st.head_growth[2].scale();
        assert!(mid_sc > 0.25, "expected active regrowth scale, got {mid_sc}");

        // Advance until despawned and regrown cleanly
        for _ in 0..120 {
            st.step(0.03);
        }
        assert!(st.falling.is_empty(), "expected fallen flower to despawn cleanly");
        assert_eq!(st.head_growth[2].regrow_timer, -1.0);
        assert!((st.head_growth[2].scale() - 1.0).abs() < 1e-4);

        // Switching to jasmine resets poses (8 heads), grab, held, and falling queue
        let mut p = st.params;
        p.flower = 1;
        st.pluck_flower(3);
        assert_eq!(st.falling.len(), 1);
        st.sync_params(p);
        assert_eq!(st.head_poses.len(), 8);
        assert!(st.grab.is_none());
        assert!(st.held.is_none());
        assert!(st.falling.is_empty());
    }

    #[test]
    fn mouse_rotation_and_empty_click_pulse() {
        let mut st = LilyState::new(1280.0, 720.0, 1.0);
        assert!(!st.handle_mouse(0, 1280.0, 360.0));
        assert!(st.mouse_tx > 0.99);
        // Click far corner (empty space) -> breeze pulse without plucking
        assert!(st.handle_mouse(1, 10.0, 10.0));
        assert!(st.falling.is_empty());
        assert!((st.breeze_pulse - 1.0).abs() < 1e-6);
        st.step(0.05);
        assert!(st.breeze_pulse < 1.0 && st.breeze_pulse > 0.8);
        assert!(!st.handle_mouse(3, 0.0, 0.0));
        assert_eq!(st.mouse_tx, 0.0);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn gpu_render_lily_windows_png_check() {
        if crate::skip_gpu_tests_in_headless_ci() {
            return;
        }
        use crate::renderer::Renderer;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExA, DefWindowProcA, DestroyWindow, RegisterClassA, WNDCLASSA, WS_POPUP,
        };

        let out_dir = std::env::var_os("DDGL_LILY_OUT_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let _ = std::fs::create_dir_all(&out_dir);

        unsafe {
            let hinst = GetModuleHandleA(std::ptr::null());
            let cls = b"DiyarGlLilyTest\0";
            let wc = WNDCLASSA {
                style: 0x0020,
                lpfnWndProc: Some(DefWindowProcA),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: cls.as_ptr(),
            };
            RegisterClassA(&wc);
            let (dw, dh) = (1280i32, 720i32);
            let hwnd = CreateWindowExA(
                0,
                cls.as_ptr(),
                b"lily_pluck\0".as_ptr(),
                WS_POPUP,
                0,
                0,
                dw,
                dh,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let ctx = WglContext::create(hwnd).expect("WGL context failed");
            assert!(ctx.make_current());
            let gl = GlFns::load().expect("OpenGL load failed");
            let mut renderer = Renderer::new(&gl).expect("Renderer init failed");
            let mut st = AppState::new(dw, dh, 1.0);
            let mut buf = vec![0u8; (dw * dh * 4) as usize];
            let mut flipped = vec![0u8; buf.len()];
            let row = (dw * 4) as usize;

            let save_frame = |name: &str, buf: &mut [u8], flipped: &mut [u8]| {
                (gl.ReadPixels)(
                    0,
                    0,
                    dw,
                    dh,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    buf.as_mut_ptr() as *mut c_void,
                );
                assert!(buf.chunks_exact(4).all(|px| px[3] == 255));
                for y in 0..dh as usize {
                    let src = (dh as usize - 1 - y) * row;
                    flipped[y * row..(y + 1) * row].copy_from_slice(&buf[src..src + row]);
                }
                image::save_buffer(
                    out_dir.join(name),
                    flipped,
                    dw as u32,
                    dh as u32,
                    image::ColorType::Rgba8,
                )
                .expect("save png");
            };

            // 1. Lily mid-pluck: upper-left flower clearly separated & tumbling + small baby sprout on stem!
            st.set_theme("lily");
            st.step(0.033);
            assert!(st.lily.pluck_flower(2));
            for _ in 0..36 {
                st.step(0.033);
            }
            renderer.render(&gl, &mut st);
            assert_eq!((gl.GetError)(), GL_NO_ERROR);
            save_frame("ddgl_lily_pluck_midair.png", &mut buf, &mut flipped);

            // 2. Jasmine mid-pluck: top-left & right blossoms falling + sprouting back
            st.handle_json(r#"{"t":"settings","theme":"lily","params":{"flower":"jasmine","palette":"crimson","bgStyle":"obsidian"}}"#);
            st.step(0.033);
            assert!(st.lily.pluck_flower(3));
            for _ in 0..10 {
                st.step(0.033);
            }
            assert!(st.lily.pluck_flower(4));
            for _ in 0..28 {
                st.step(0.033);
            }
            renderer.render(&gl, &mut st);
            assert_eq!((gl.GetError)(), GL_NO_ERROR);
            save_frame("ddgl_jasmine_pluck_midair.png", &mut buf, &mut flipped);

            renderer.destroy(&gl);
            drop(ctx);
            DestroyWindow(hwnd);
        }
    }
}
