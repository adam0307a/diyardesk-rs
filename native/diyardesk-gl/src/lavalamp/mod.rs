//! Interactive Neon Lava Lamps — Native Rust + OpenGL 3.3 Core / ES 3.0 theme.
//!
//! Inspired by the 4-column neon glass lava lamp showcase (Cyan · Violet · Magenta · Emerald)
//! on deep obsidian black, rebuilt from scratch as a real-time interactive Rust physics
//! simulation + analytical-gradient subsurface-scattering metaball GLSL shader.
//!
//! Interactive features (pure Rust physics):
//!   - **Mouse hover / slow glide**: warms nearby wax and gently draws it toward the cursor
//!     with a glowing subsurface heat boost and soft glass condensation halo
//!   - **Fast mouse swipe**: stirs fluid momentum, shearing necks and slinging wax blobs
//!   - **Left click on a wax blob**: pops/splits it with elastic wobble, bright thermal flash,
//!     and 2–3 bouncy satellite micro-droplets that later coalesce back
//!   - **Left click in empty liquid**: emits an expanding pressure shockwave ripple + rising
//!     micro-bubbles that wobble and deflect nearby blobs
//!   - **Left click near the bottom heater**: surges the incandescent bulb coil, sending a
//!     fresh hot wax plume rising upward
//!   - **Click & drag on a wax blob**: grabs, stretches, and slings molten wax across the tube
//!   - **4 layouts**: Quartet (4 lamps — video faithful default), Trio, Single Wide, Full-Screen Fluid
//!   - **5 palettes**: Neon Quartet (exact video colors), Cyber Sunset, Classic Warm,
//!     Bioluminescent, and Monochrome Frost
//!   - **Desktop icon scrims**: adaptive soft dark rounded-rect scrims keep icon labels sharp

pub mod shaders;

use crate::gl::*;
use crate::shaders::FULLSCREEN_VERT;
use crate::state::{AppState, Rect};
use serde_json::Value;
use shaders::{LAVALAMP_FRAG, LAVALAMP_SCRIM_FRAG};
use std::collections::HashMap;

pub const MAX_LAMPS: usize = 4;
pub const MAX_BLOBS: usize = 40;
pub const MAX_DROPS: usize = 24;
pub const MAX_BUBBLES: usize = 20;
pub const MAX_RIPPLES: usize = 8;

// ============================================================================
// 1. PARAMETERS & PALETTES
// ============================================================================

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LavaLampParams {
    /// 0 = quartet (4 lamps), 1 = trio (3 lamps), 2 = single wide, 3 = full-screen fluid
    pub layout: usize,
    /// 0 = neon-quartet (video default), 1 = sunset, 2 = classic, 3 = bio, 4 = frost
    pub palette: usize,
    /// Bottom heater intensity & buoyancy drive (0.3 .. 2.0)
    pub heat: f32,
    /// Wax wobble damping & viscosity feel (0.3 .. 2.0)
    pub viscosity: f32,
    /// Neon bloom & ambient wall spill (0.0 .. 2.0)
    pub glow: f32,
    /// Glass tube Fresnel edges & specular reflections (0.0 .. 1.5)
    pub glass: f32,
    /// Primary blobs per column (4 .. 10; in single/fullscreen scales up to 12/24)
    pub blob_count: usize,
    /// Animation speed multiplier (0.0 .. 2.5)
    pub speed: f32,
    /// 0 = stir & attract (default), 1 = heat finger, 2 = repel, 3 = off
    pub mouse_mode: usize,
    /// Soft dark rounded-rect scrims behind desktop icons
    pub adaptive: bool,
}

impl Default for LavaLampParams {
    fn default() -> Self {
        Self {
            layout: 0,
            palette: 0,
            heat: 1.0,
            viscosity: 1.0,
            glow: 1.15,
            glass: 0.85,
            blob_count: 6,
            speed: 1.0,
            mouse_mode: 0,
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
        Value::Number(n) => n.as_f64().unwrap_or(if def { 1.0 } else { 0.0 }) >= 0.5,
        Value::String(s) => {
            let l = s.trim().to_ascii_lowercase();
            !(l == "0" || l == "false" || l == "off" || l == "no")
        }
        _ => def,
    }
}

impl LavaLampParams {
    pub fn from_raw_params(raw: &HashMap<String, Value>) -> Self {
        let def = Self::default();
        Self {
            layout: parse_enum(raw, "layout", &["quartet", "trio", "single", "fluid"], def.layout),
            palette: parse_enum(
                raw,
                "palette",
                &["neon-quartet", "sunset", "classic", "bio", "frost"],
                def.palette,
            ),
            heat: parse_f32(raw, "heat", def.heat, 0.3, 2.0),
            viscosity: parse_f32(raw, "viscosity", def.viscosity, 0.3, 2.0),
            glow: parse_f32(raw, "glow", def.glow, 0.0, 2.0),
            glass: parse_f32(raw, "glass", def.glass, 0.0, 1.5),
            blob_count: parse_f32(raw, "blobCount", def.blob_count as f32, 4.0, 10.0).round() as usize,
            speed: parse_f32(raw, "speed", def.speed, 0.0, 2.5),
            mouse_mode: parse_enum(
                raw,
                "mouseMode",
                &["stir", "heat", "repel", "off"],
                def.mouse_mode,
            ),
            adaptive: parse_bool(raw, "adaptive", def.adaptive),
        }
    }
}

#[derive(Clone, Copy)]
pub struct LampColors {
    pub body: [f32; 3],
    pub hot: [f32; 3],
    pub core: [f32; 3],
}

fn hex(rgb: u32) -> [f32; 3] {
    [
        ((rgb >> 16) & 0xFF) as f32 / 255.0,
        ((rgb >> 8) & 0xFF) as f32 / 255.0,
        (rgb & 0xFF) as f32 / 255.0,
    ]
}

/// Exact RGB palettes — Palette 0 matches the uploaded `lavalamp_480p.mp4` video per column:
/// Cyan (#0c979d -> #58e3fd), Violet (#5100c2 -> #ee1bf9),
/// Magenta (#ea00dd -> #f44be7 / incandescent peach-white), Emerald (#0b9272 -> #5cf7ff).
pub fn lamp_palette(palette: usize) -> [LampColors; MAX_LAMPS] {
    match palette {
        1 => [
            // Cyber Sunset
            LampColors { body: hex(0xe11d48), hot: hex(0xff6b35), core: hex(0xfff1c4) },
            LampColors { body: hex(0x9333ea), hot: hex(0xf43f8e), core: hex(0xffdaf2) },
            LampColors { body: hex(0xd946ef), hot: hex(0xfb923c), core: hex(0xfff4d4) },
            LampColors { body: hex(0x0ea5e9), hot: hex(0x38bdf8), core: hex(0xe0f8ff) },
        ],
        2 => [
            // Classic Warm (70s lava lamp trio/quartet)
            LampColors { body: hex(0xdc2626), hot: hex(0xf97316), core: hex(0xfff0a8) },
            LampColors { body: hex(0xea580c), hot: hex(0xfacc15), core: hex(0xffffdf) },
            LampColors { body: hex(0xbe123c), hot: hex(0xfb7185), core: hex(0xffe9dc) },
            LampColors { body: hex(0xca8a04), hot: hex(0xfde047), core: hex(0xffffec) },
        ],
        3 => [
            // Bioluminescent Abyss
            LampColors { body: hex(0x0284c7), hot: hex(0x22d3ee), core: hex(0xdcfaff) },
            LampColors { body: hex(0x0d9488), hot: hex(0x2dd4bf), core: hex(0xd7fff8) },
            LampColors { body: hex(0x4f46e5), hot: hex(0x67e8f9), core: hex(0xe4fbff) },
            LampColors { body: hex(0x16a34a), hot: hex(0x4ade80), core: hex(0xe6ffe8) },
        ],
        4 => [
            // Monochrome Frost
            LampColors { body: hex(0x64748b), hot: hex(0xcbd5e1), core: hex(0xf8fafc) },
            LampColors { body: hex(0x475569), hot: hex(0x94a3b8), core: hex(0xf1f5f9) },
            LampColors { body: hex(0x6366f1), hot: hex(0xc7d2fe), core: hex(0xffffff) },
            LampColors { body: hex(0x334155), hot: hex(0x7dd3fc), core: hex(0xf0f9ff) },
        ],
        _ => [
            // 0: Neon Quartet (exact match to uploaded lavalamp_480p.mp4)
            LampColors { body: hex(0x0c979d), hot: hex(0x58e3fd), core: hex(0xd6fcff) },
            LampColors { body: hex(0x5808cc), hot: hex(0xee1bf9), core: hex(0xffcffb) },
            LampColors { body: hex(0xea00dd), hot: hex(0xff52ea), core: hex(0xfff0d4) },
            LampColors { body: hex(0x0b9272), hot: hex(0x5cf7ff), core: hex(0xd9fff6) },
        ],
    }
}

// ============================================================================
// 2. DETERMINISTIC PRNG
// ============================================================================

#[derive(Clone, Copy)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 16) as u32
    }
    fn next_f32(&mut self) -> f32 {
        (self.next_u32() as f32) / (u32::MAX as f32)
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

// ============================================================================
// 3. PHYSICS STATE (Pure Rust, unit-testable without GPU)
// ============================================================================

#[derive(Clone, Copy, Debug)]
pub struct LampColumn {
    pub center_x: f32,
    pub half_w: f32,
    pub surge: f32,
    pub phase: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct WaxBlob {
    pub lamp: usize,
    /// Horizontal offset normalized inside column `[-1..1]` (in fluid mode: world x in `[0..aspect]`)
    pub x: f32,
    /// Vertical height `[0..1]` (`0` = heated bottom, `1` = cool top)
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    /// World-space nominal radius
    pub r: f32,
    /// Thermal buoyancy state `0..1`
    pub temp: f32,
    /// Extra glow flash on click/drag/heat `0..1.4`
    pub flash: f32,
    /// Harmonic wobble amplitude & phase
    pub wobble_amp: f32,
    pub wobble_phase: f32,
    pub seed: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Droplet {
    pub lamp: usize,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub r: f32,
    pub age: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Bubble {
    pub lamp: usize,
    pub x: f32,
    pub y: f32,
    pub vy: f32,
    pub r: f32,
    pub phase: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Ripple {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub strength: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct GrabState {
    pub blob_idx: usize,
    pub off_x: f32,
    pub off_y: f32,
}

pub struct LavaLampState {
    pub params: LavaLampParams,
    pub low_mode: bool,
    pub css_w: f32,
    pub css_h: f32,
    pub dpr: f32,
    pub anim_time: f32,
    pub lamps: Vec<LampColumn>,
    pub blobs: Vec<WaxBlob>,
    pub drops: Vec<Droplet>,
    pub bubbles: Vec<Bubble>,
    pub ripples: Vec<Ripple>,
    pub icons: Vec<Rect>,
    pub icons_vis: bool,
    pub icons_rev: u64,
    pub layout_rev: u64,

    // Pointer interaction state
    pub pointer_wx: f32,
    pub pointer_wy: f32,
    pub prev_pointer_wx: f32,
    pub prev_pointer_wy: f32,
    pub pointer_vx: f32,
    pub pointer_vy: f32,
    pub pointer_active: bool,
    pub pointer_down: bool,
    pub pointer_glow: f32,
    pub grab: Option<GrabState>,

    rng: Rng,
    seeded_layout: Option<(usize, usize)>,
}

impl Default for LavaLampState {
    fn default() -> Self {
        let mut s = Self {
            params: LavaLampParams::default(),
            low_mode: false,
            css_w: 1280.0,
            css_h: 720.0,
            dpr: 1.0,
            anim_time: 0.0,
            lamps: Vec::with_capacity(MAX_LAMPS),
            blobs: Vec::with_capacity(MAX_BLOBS),
            drops: Vec::with_capacity(MAX_DROPS),
            bubbles: Vec::with_capacity(MAX_BUBBLES),
            ripples: Vec::with_capacity(MAX_RIPPLES),
            icons: Vec::new(),
            icons_vis: false,
            icons_rev: 1,
            layout_rev: 1,
            pointer_wx: 0.89,
            pointer_wy: 0.5,
            prev_pointer_wx: 0.89,
            prev_pointer_wy: 0.5,
            pointer_vx: 0.0,
            pointer_vy: 0.0,
            pointer_active: false,
            pointer_down: false,
            pointer_glow: 0.0,
            grab: None,
            rng: Rng::new(0x1A7A_1A49_2026_u64),
            seeded_layout: None,
        };
        s.rebuild_columns();
        s.seed_scene();
        s
    }
}

impl LavaLampState {
    fn aspect(&self) -> f32 {
        (self.css_w.max(64.0)) / (self.css_h.max(64.0))
    }

    pub fn set_low_mode(&mut self, low: bool) {
        self.low_mode = low;
    }

    pub fn resize(&mut self, w: f32, h: f32, dpr: f32) {
        let nw = w.max(64.0);
        let nh = h.max(64.0);
        let ndpr = dpr.max(0.5);
        if (self.css_w - nw).abs() > 0.5
            || (self.css_h - nh).abs() > 0.5
            || (self.dpr - ndpr).abs() > 0.01
        {
            self.css_w = nw;
            self.css_h = nh;
            self.dpr = ndpr;
            self.rebuild_columns();
            self.layout_rev = self.layout_rev.wrapping_add(1);
        }
    }

    pub fn sync_params(&mut self, next: LavaLampParams) {
        let needs_reseed =
            next.layout != self.params.layout || next.blob_count != self.params.blob_count;
        self.params = next;
        self.rebuild_columns();
        if needs_reseed || self.seeded_layout != Some((self.params.layout, self.params.blob_count)) {
            self.seed_scene();
        }
    }

    pub fn set_icons(&mut self, icons: &[Rect], vis: bool) {
        let changed = self.icons_vis != vis
            || self.icons.len() != icons.len()
            || self.icons.iter().zip(icons.iter()).any(|(a, b)| {
                (a.x - b.x).abs() > 0.5
                    || (a.y - b.y).abs() > 0.5
                    || (a.w - b.w).abs() > 0.5
                    || (a.h - b.h).abs() > 0.5
            });
        if changed {
            self.icons.clear();
            self.icons.extend_from_slice(icons);
            self.icons_vis = vis;
            self.icons_rev = self.icons_rev.wrapping_add(1);
        }
    }

    fn rebuild_columns(&mut self) {
        let asp = self.aspect();
        let old_surges: Vec<f32> = self.lamps.iter().map(|l| l.surge).collect();
        self.lamps.clear();

        let (count, hw, pitch) = match self.params.layout {
            // 0: Quartet — 4 tall sleek neon lamps with clean obsidian breathing room (matches video!)
            0 => {
                let max_span = asp * 0.88;
                let pitch = (0.382f32).min(max_span / 3.92);
                let hw = (pitch * 0.395).min(0.156);
                (4usize, hw, pitch)
            }
            // 1: Trio — 3 wider heroic lamps
            1 => {
                let max_span = asp * 0.84;
                let pitch = (0.48f32).min(max_span / 2.86);
                let hw = (pitch * 0.44).min(0.21);
                (3usize, hw, pitch)
            }
            // 2: Single Wide center glass vessel
            2 => {
                let hw = (asp * 0.25).min(0.28);
                (1usize, hw, 0.0)
            }
            // 3: Full-Screen Fluid (virtual 4 color families across entire canvas)
            _ => (4usize, asp * 0.5, 0.0),
        };

        let start_x = asp * 0.5 - pitch * (count.saturating_sub(1) as f32) * 0.5;
        for i in 0..count {
            let cx = if self.params.layout == 3 {
                asp * ((i as f32 + 0.5) / count as f32)
            } else {
                start_x + i as f32 * pitch
            };
            self.lamps.push(LampColumn {
                center_x: cx,
                half_w: hw,
                surge: old_surges.get(i).copied().unwrap_or(0.0),
                phase: i as f32 * 1.57 + 0.35,
            });
        }
    }

    pub fn seed_scene(&mut self) {
        self.blobs.clear();
        self.drops.clear();
        self.bubbles.clear();
        self.ripples.clear();
        self.grab = None;
        self.rng = Rng::new(0x1A7A_1A49_2026_u64 ^ ((self.params.layout as u64) << 12));

        let asp = self.aspect();
        let lamp_count = self.lamps.len().max(1);
        let is_fluid = self.params.layout == 3;

        let per_lamp = if is_fluid {
            ((self.params.blob_count.clamp(4, 10) + 1) / 2 + 2).min(MAX_BLOBS / lamp_count)
        } else if self.params.layout == 2 {
            (self.params.blob_count + 3).min(12)
        } else {
            self.params.blob_count.clamp(4, 10).min(MAX_BLOBS / lamp_count)
        };

        for l in 0..lamp_count {
            let hw = self.lamps[l].half_w;
            for b in 0..per_lamp {
                if self.blobs.len() >= MAX_BLOBS {
                    break;
                }
                let frac = (b as f32 + 0.5) / per_lamp as f32;
                let (x, y, r, vy, temp) = if is_fluid {
                    let lane = (l as f32 + 0.5) / lamp_count as f32;
                    let x = (lane * asp + self.rng.range(-0.22 * asp, 0.22 * asp)).clamp(0.10 * asp, 0.90 * asp);
                    let y = (0.14 + frac * 0.72 + self.rng.range(-0.08, 0.08)).clamp(0.11, 0.89);
                    let r = self.rng.range(0.056, 0.102);
                    let temp = if b % 2 == 0 {
                        self.rng.range(0.62, 0.92)
                    } else {
                        self.rng.range(0.12, 0.38)
                    };
                    (x, y, r, (temp - 0.5) * 0.09, temp)
                } else {
                    // Spread blobs gracefully from bottom pool to upper column like the video!
                    let y = (0.14 + frac * 0.72 + self.rng.range(-0.07, 0.07)).clamp(0.12, 0.88);
                    let x = self.rng.range(-0.32, 0.32);
                    // Hero blobs larger, secondary pearls medium
                    let size_k = if b % 3 == 0 {
                        self.rng.range(0.54, 0.70)
                    } else if b % 3 == 1 {
                        self.rng.range(0.38, 0.52)
                    } else {
                        self.rng.range(0.28, 0.42)
                    };
                    let r = (hw * size_k).max(0.042);
                    let temp = if b % 2 == 0 {
                        self.rng.range(0.62, 0.95)
                    } else {
                        self.rng.range(0.10, 0.38)
                    };
                    let vy = (temp - 0.5) * 0.095;
                    (x, y, r, vy, temp)
                };

                self.blobs.push(WaxBlob {
                    lamp: l,
                    x,
                    y,
                    vx: self.rng.range(-0.02, 0.02),
                    vy,
                    r,
                    temp,
                    flash: if y < 0.25 { 0.28 } else { 0.0 },
                    wobble_amp: 0.06,
                    wobble_phase: self.rng.range(0.0, std::f32::consts::TAU),
                    seed: self.rng.range(0.0, 100.0),
                });
            }

            // Seed 1 cute satellite pearl per lamp (like the floating droplet in the video!)
            if self.drops.len() < MAX_DROPS {
                let dx = if is_fluid {
                    self.rng.range(0.1 * asp, 0.9 * asp)
                } else {
                    self.rng.range(-0.28, 0.28)
                };
                self.drops.push(Droplet {
                    lamp: l,
                    x: dx,
                    y: self.rng.range(0.32, 0.74),
                    vx: self.rng.range(-0.02, 0.02),
                    vy: self.rng.range(-0.03, 0.04),
                    r: if is_fluid { 0.024 } else { (hw * 0.14).max(0.018) },
                    age: 0.0,
                });
            }

            // Subtle rising micro-bubbles inside the oil
            let bub_n = if is_fluid { 4 } else { 3 };
            for _ in 0..bub_n {
                if self.bubbles.len() >= MAX_BUBBLES {
                    break;
                }
                self.bubbles.push(Bubble {
                    lamp: l,
                    x: if is_fluid {
                        self.rng.range(0.05 * asp, 0.95 * asp)
                    } else {
                        self.rng.range(-0.78, 0.78)
                    },
                    y: self.rng.range(0.05, 0.95),
                    vy: self.rng.range(0.04, 0.11),
                    r: self.rng.range(0.004, 0.0095),
                    phase: self.rng.range(0.0, std::f32::consts::TAU),
                });
            }
        }

        self.seeded_layout = Some((self.params.layout, self.params.blob_count));
    }

    fn css_to_world(&self, css_x: f32, css_y: f32) -> (f32, f32) {
        let asp = self.aspect();
        let wx = (css_x / self.css_w.max(1.0)) * asp;
        let wy = 1.0 - (css_y / self.css_h.max(1.0));
        (wx, wy)
    }

    fn blob_world_pos(&self, b: &WaxBlob) -> (f32, f32) {
        if self.params.layout == 3 {
            (b.x, b.y)
        } else {
            let lp = &self.lamps[b.lamp.min(self.lamps.len() - 1)];
            let waist = 1.0 + 0.065 * (b.y.clamp(0.0, 1.0) * std::f32::consts::PI).sin()
                - 0.055 * smoothstep(0.45, 1.0, b.y.clamp(0.0, 1.0));
            (lp.center_x + b.x * lp.half_w * waist, b.y)
        }
    }

    fn drop_world_pos(&self, d: &Droplet) -> (f32, f32) {
        if self.params.layout == 3 {
            (d.x, d.y)
        } else {
            let lp = &self.lamps[d.lamp.min(self.lamps.len() - 1)];
            let waist = 1.0 + 0.065 * (d.y.clamp(0.0, 1.0) * std::f32::consts::PI).sin()
                - 0.055 * smoothstep(0.45, 1.0, d.y.clamp(0.0, 1.0));
            (lp.center_x + d.x * lp.half_w * waist, d.y)
        }
    }

    fn bubble_world_pos(&self, bu: &Bubble) -> (f32, f32) {
        if self.params.layout == 3 {
            (bu.x, bu.y)
        } else {
            let lp = &self.lamps[bu.lamp.min(self.lamps.len() - 1)];
            let waist = 1.0 + 0.065 * (bu.y.clamp(0.0, 1.0) * std::f32::consts::PI).sin()
                - 0.055 * smoothstep(0.45, 1.0, bu.y.clamp(0.0, 1.0));
            (lp.center_x + bu.x * lp.half_w * waist, bu.y)
        }
    }

    fn hit_test_lamp(&self, wx: f32, wy: f32) -> Option<usize> {
        if self.params.layout == 3 {
            return Some(0);
        }
        let waist = 1.0 + 0.065 * (wy.clamp(0.0, 1.0) * std::f32::consts::PI).sin()
            - 0.055 * smoothstep(0.45, 1.0, wy.clamp(0.0, 1.0));
        for (i, lp) in self.lamps.iter().enumerate() {
            if (wx - lp.center_x).abs() <= lp.half_w * waist * 1.18 {
                return Some(i);
            }
        }
        None
    }

    fn find_blob_at(&self, wx: f32, wy: f32, max_scale: f32) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, b) in self.blobs.iter().enumerate() {
            let (bx, by) = self.blob_world_pos(b);
            let dist = (wx - bx).hypot(wy - by);
            if dist <= b.r * max_scale {
                if best.map(|(_, d)| dist < d).unwrap_or(true) {
                    best = Some((i, dist));
                }
            }
        }
        best.map(|(i, _)| i)
    }

    fn spawn_ripple(&mut self, wx: f32, wy: f32, strength: f32) {
        if self.ripples.len() >= MAX_RIPPLES {
            self.ripples.remove(0);
        }
        self.ripples.push(Ripple {
            x: wx,
            y: wy,
            radius: 0.015,
            strength: strength.clamp(0.2, 1.4),
        });
    }

    fn spawn_droplet(&mut self, lamp: usize, x: f32, y: f32, vx: f32, vy: f32, r: f32) {
        let cap = if self.low_mode { MAX_DROPS / 2 } else { MAX_DROPS };
        if self.drops.len() >= cap {
            if let Some(oldest) = self
                .drops
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.age.partial_cmp(&b.1.age).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(idx, _)| idx)
            {
                self.drops.remove(oldest);
            }
        }
        self.drops.push(Droplet {
            lamp,
            x,
            y,
            vx,
            vy,
            r,
            age: 0.0,
        });
    }

    fn spawn_bubble_burst(&mut self, lamp: usize, wx: f32, wy: f32, count: usize) {
        let cap = if self.low_mode { MAX_BUBBLES / 2 } else { MAX_BUBBLES };
        let is_fluid = self.params.layout == 3;
        for _ in 0..count {
            if self.bubbles.len() >= cap {
                self.bubbles.remove(0);
            }
            let x = if is_fluid {
                wx + self.rng.range(-0.04, 0.04)
            } else {
                let lp = &self.lamps[lamp.min(self.lamps.len() - 1)];
                ((wx - lp.center_x) / lp.half_w.max(0.01) + self.rng.range(-0.18, 0.18))
                    .clamp(-0.85, 0.85)
            };
            self.bubbles.push(Bubble {
                lamp,
                x,
                y: (wy + self.rng.range(-0.03, 0.03)).clamp(0.05, 0.92),
                vy: self.rng.range(0.09, 0.18),
                r: self.rng.range(0.005, 0.011),
                phase: self.rng.range(0.0, std::f32::consts::TAU),
            });
        }
    }

    /// Triggers a thermal surge in a specific lamp column (e.g. clicking near its heater base).
    pub fn surge_lamp(&mut self, lamp_idx: usize) {
        let Some(lp) = self.lamps.get_mut(lamp_idx) else {
            return;
        };
        lp.surge = (lp.surge + 1.15).min(2.0);
        let cx = lp.center_x;
        let is_fluid = self.params.layout == 3;
        let hw = lp.half_w;
        for b in &mut self.blobs {
            if !is_fluid && b.lamp != lamp_idx {
                continue;
            }
            let heat_gain = if b.y < 0.45 { 0.42 } else { 0.18 };
            b.temp = (b.temp + heat_gain).min(1.0);
            b.flash = (b.flash + (1.0 - b.y * 0.7).max(0.25) * 0.85).min(1.35);
            b.vy += (1.0 - b.y * 0.65).max(0.15) * 0.18;
            b.wobble_amp = (b.wobble_amp + 0.18).min(0.45);
        }
        self.spawn_ripple(cx, 0.06, 1.1);
        self.spawn_bubble_burst(lamp_idx, cx, 0.09, 4);
        // Also eject a rising glowing pearl off the bottom heater pool!
        let dx = if is_fluid { cx } else { self.rng.range(-0.22, 0.22) };
        let r = if is_fluid { 0.028 } else { (hw * 0.18).max(0.022) };
        let vx = self.rng.range(-0.08, 0.08);
        self.spawn_droplet(lamp_idx, dx, 0.11, vx, 0.28, r);
    }

    /// Handles pointer events (`kind`: 0=move, 1=down, 2=up, 3=leave) in CSS pixel coords.
    pub fn handle_mouse(&mut self, kind: i32, x: f32, y: f32) -> bool {
        if self.params.mouse_mode == 3 && kind != 3 {
            self.pointer_active = false;
            self.pointer_down = false;
            self.grab = None;
            return false;
        }
        if kind == 3 {
            self.pointer_active = false;
            self.pointer_down = false;
            self.grab = None;
            return false;
        }

        let (wx, wy) = self.css_to_world(x, y);
        let dx = wx - self.pointer_wx;
        let dy = wy - self.pointer_wy;
        if self.pointer_active {
            // Instantaneous velocity impulse clamped smoothly
            self.pointer_vx = (self.pointer_vx * 0.45 + dx * 28.0).clamp(-3.5, 3.5);
            self.pointer_vy = (self.pointer_vy * 0.45 + dy * 28.0).clamp(-3.5, 3.5);
        }
        self.prev_pointer_wx = self.pointer_wx;
        self.prev_pointer_wy = self.pointer_wy;
        self.pointer_wx = wx;
        self.pointer_wy = wy;
        self.pointer_active = true;

        match kind {
            0 => {
                // Mouse move: if dragging a blob, sling/stretch it smoothly!
                if let Some(grab) = self.grab {
                    let asp = self.aspect();
                    let is_fluid = self.params.layout == 3;
                    if let Some(b) = self.blobs.get_mut(grab.blob_idx) {
                        let twx = wx + grab.off_x;
                        let twy = (wy + grab.off_y).clamp(0.11, 0.89);
                        if is_fluid {
                            let nx = twx.clamp(0.06, asp - 0.06);
                            b.vx = (nx - b.x) * 8.0;
                            b.vy = (twy - b.y) * 8.0;
                            b.x = b.x * 0.52 + nx * 0.48;
                            b.y = b.y * 0.52 + twy * 0.48;
                        } else {
                            let lp = &self.lamps[b.lamp.min(self.lamps.len() - 1)];
                            let nx = ((twx - lp.center_x) / lp.half_w.max(0.01)).clamp(-0.62, 0.62);
                            b.vx = (nx - b.x) * 9.0;
                            b.vy = (twy - b.y) * 9.0;
                            b.x = b.x * 0.5 + nx * 0.5;
                            b.y = b.y * 0.5 + twy * 0.5;
                        }
                        b.flash = (b.flash + 0.08).min(1.25);
                        b.wobble_amp = (b.wobble_amp + 0.04).min(0.42);
                        return true;
                    }
                }
                false
            }
            1 => {
                // Mouse down: heater coil base takes priority in column modes, then blob grab/pop, then oil ripple!
                self.pointer_down = true;
                self.pointer_glow = 1.0;

                // 1) Hit near the bottom heater coil of a lamp column? Always fire a surge plume!
                if self.params.layout != 3 && wy < 0.17 {
                    if let Some(lamp_idx) = self.hit_test_lamp(wx, wy) {
                        self.surge_lamp(lamp_idx);
                        return true;
                    }
                }

                // 2) Hit a wax blob directly? Pop/wobble + spawn pearls + begin grab!
                if let Some(idx) = self.find_blob_at(wx, wy, 1.32) {
                    let (bx, by) = self.blob_world_pos(&self.blobs[idx]);
                    let lamp = self.blobs[idx].lamp;
                    let r_parent = self.blobs[idx].r;
                    let bx_local = self.blobs[idx].x;
                    let by_local = self.blobs[idx].y;
                    let is_fluid = self.params.layout == 3;

                    // Elastic splash impulse & thermal flash
                    self.blobs[idx].flash = 1.25;
                    self.blobs[idx].wobble_amp = (self.blobs[idx].wobble_amp + 0.34).min(0.55);
                    self.blobs[idx].temp = (self.blobs[idx].temp + 0.28).min(1.0);
                    self.blobs[idx].vy += self.rng.range(0.06, 0.16);

                    // Spawn 2–3 bouncy satellite micro-droplets bursting off the clicked blob
                    let n_pearls = if self.low_mode { 1 } else { 3 };
                    for k in 0..n_pearls {
                        let ang = self.rng.range(0.0, std::f32::consts::TAU)
                            + k as f32 * (std::f32::consts::TAU / n_pearls as f32);
                        let speed = self.rng.range(0.18, 0.36);
                        let dr = (r_parent * self.rng.range(0.24, 0.36)).clamp(0.016, 0.036);
                        let dx = if is_fluid {
                            bx_local + ang.cos() * r_parent * 0.55
                        } else {
                            (bx_local + ang.cos() * 0.22).clamp(-0.76, 0.76)
                        };
                        let dy = (by_local + ang.sin() * 0.04).clamp(0.12, 0.88);
                        self.spawn_droplet(
                            lamp,
                            dx,
                            dy,
                            ang.cos() * speed * if is_fluid { 1.0 } else { 3.2 },
                            ang.sin() * speed,
                            dr,
                        );
                    }
                    self.spawn_ripple(bx, by, 1.0);
                    self.spawn_bubble_burst(lamp, wx, wy, 3);
                    self.grab = Some(GrabState {
                        blob_idx: idx,
                        off_x: bx - wx,
                        off_y: by - wy,
                    });
                    return true;
                }

                // 3) Empty oil click: pressure shockwave ripple + micro-bubbles + nudge nearby wax!
                if let Some(lamp_idx) = self.hit_test_lamp(wx, wy) {
                    self.spawn_ripple(wx, wy, 0.95);
                    self.spawn_bubble_burst(lamp_idx, wx, wy, 4);
                    for b in &mut self.blobs {
                        if self.params.layout != 3 && b.lamp != lamp_idx {
                            continue;
                        }
                        let (bx, by) = if self.params.layout == 3 {
                            (b.x, b.y)
                        } else {
                            let lp = &self.lamps[b.lamp];
                            (lp.center_x + b.x * lp.half_w, b.y)
                        };
                        let dvx = bx - wx;
                        let dvy = by - wy;
                        let dist = dvx.hypot(dvy).max(0.02);
                        if dist < 0.42 {
                            let push = (1.0 - dist / 0.42) * 0.28;
                            b.vx += (dvx / dist) * push * if self.params.layout == 3 { 1.0 } else { 3.5 };
                            b.vy += (dvy / dist) * push;
                            b.flash = (b.flash + (1.0 - dist / 0.42) * 0.55).min(1.1);
                            b.wobble_amp = (b.wobble_amp + 0.22).min(0.45);
                        }
                    }
                    return true;
                }

                // Clicked dark background between lamps: subtle ambient ripple
                self.spawn_ripple(wx, wy, 0.65);
                true
            }
            2 => {
                // Mouse up: release grabbed wax with velocity fling & optional trailing droplet
                if let Some(grab) = self.grab.take() {
                    if let Some(b) = self.blobs.get(grab.blob_idx) {
                        let speed = b.vx.hypot(b.vy);
                        if speed > 0.32 && !self.low_mode {
                            let lamp = b.lamp;
                            let bx = b.x;
                            let by = b.y;
                            let dr = (b.r * 0.26).clamp(0.016, 0.032);
                            self.spawn_droplet(lamp, bx, by, -b.vx * 0.25, -b.vy * 0.2, dr);
                        }
                    }
                }
                self.pointer_down = false;
                false
            }
            _ => false,
        }
    }

    pub fn step(&mut self, dt_raw: f32) {
        let dt = dt_raw.clamp(0.0, 0.05);
        if dt <= 0.0001 {
            return;
        }
        let spd = self.params.speed.clamp(0.0, 2.5);
        let sim_dt = dt * spd;
        self.anim_time += sim_dt;

        // Always decay visual feedback cleanly even if speed == 0
        self.pointer_vx *= (-7.0 * dt).exp();
        self.pointer_vy *= (-7.0 * dt).exp();
        let target_pglow = if self.pointer_active && self.params.mouse_mode != 3 {
            if self.pointer_down { 1.0 } else { 0.72 }
        } else {
            0.0
        };
        self.pointer_glow += (target_pglow - self.pointer_glow) * (1.0 - (-8.0 * dt).exp());

        for lp in &mut self.lamps {
            lp.surge = (lp.surge - dt * 0.42).max(0.0);
        }

        // Update click shockwave ripples (responsive even at low speed)
        for r in &mut self.ripples {
            r.radius += dt * 0.72;
            r.strength *= (-2.6 * dt).exp();
        }
        self.ripples.retain(|r| r.strength > 0.025 && r.radius < 0.95);

        let is_fluid = self.params.layout == 3;
        let asp = self.aspect();
        let visc = self.params.viscosity.clamp(0.3, 2.0);
        let drag = 1.45 + visc * 1.15;
        let heat_lvl = self.params.heat.clamp(0.3, 2.0);

        // Precompute world positions for gentle blob-to-blob soft repulsion & attraction
        let n_blobs = self.blobs.len();
        let mut world_pos = Vec::with_capacity(n_blobs);
        for b in &self.blobs {
            world_pos.push(self.blob_world_pos(b));
        }

        let grabbed_idx = self.grab.map(|g| g.blob_idx);
        let mouse_mode = self.params.mouse_mode;
        let p_active = self.pointer_active && mouse_mode != 3;
        let p_wx = self.pointer_wx;
        let p_wy = self.pointer_wy;
        let p_vx = self.pointer_vx;
        let p_vy = self.pointer_vy;
        let t = self.anim_time;

        for i in 0..n_blobs {
            let lamp_idx = self.blobs[i].lamp;
            let surge = self.lamps.get(lamp_idx).map(|l| l.surge).unwrap_or(0.0);
            let is_grabbed = grabbed_idx == Some(i);
            let (wx, wy) = world_pos[i];

            // Decay thermal flash & wobble
            self.blobs[i].flash = (self.blobs[i].flash - dt * 0.85).max(0.0);
            self.blobs[i].wobble_amp = (self.blobs[i].wobble_amp - dt * (0.28 + visc * 0.12)).max(0.045);
            self.blobs[i].wobble_phase += dt * (2.6 + (2.0 - visc.min(1.6)) * 1.8);

            if is_grabbed {
                continue;
            }

            if sim_dt > 0.0001 {
                let b = &mut self.blobs[i];
                // Thermal convection cycle: warm at bottom, cool at top
                if b.y < 0.24 {
                    let rate = (0.28 + 0.24 * heat_lvl + 0.45 * surge) * (1.0 - b.y / 0.24).max(0.15);
                    b.temp = (b.temp + rate * sim_dt).min(1.0);
                } else if b.y > 0.76 {
                    let rate = (0.28 + 0.16 * (2.0 - heat_lvl.min(1.7))) * ((b.y - 0.76) / 0.24).max(0.15);
                    b.temp = (b.temp - rate * sim_dt).max(0.0);
                } else {
                    // Slight gradual cooling mid-column so wax eventually cycles
                    b.temp = (b.temp - 0.022 * sim_dt).clamp(0.0, 1.0);
                }

                // Buoyancy force
                let buoy = (b.temp - 0.48) * (0.34 + 0.18 * heat_lvl);
                b.vy += buoy * sim_dt;

                // Subtle organic lateral convection drift
                let sway_x = (t * 0.48 + b.seed).sin() * 0.055 + (t * 0.83 - b.seed * 1.3).cos() * 0.032;
                if is_fluid {
                    b.vx += sway_x * 0.55 * sim_dt;
                    b.vy += (t * 0.34 + b.seed * 0.7).cos() * 0.025 * sim_dt;
                } else {
                    b.vx += (sway_x * 2.2 - b.x * 0.38) * sim_dt;
                }
            }

            // Live cursor interaction (works even if speed is low!)
            if p_active && !self.pointer_down {
                let dpx = p_wx - wx;
                let dpy = p_wy - wy;
                let dist = dpx.hypot(dpy).max(0.015);
                let influence_r = if is_fluid { 0.36 } else { 0.26 };
                if dist < influence_r {
                    let fall = (1.0 - dist / influence_r).powi(2);
                    let x_scale = if is_fluid { 1.0 } else { 3.6 };
                    let b = &mut self.blobs[i];
                    match mouse_mode {
                        0 => {
                            // Stir & Attract: slow hover gently warms & attracts; fast swipe stirs!
                            b.vx += (dpx / dist) * fall * 0.18 * x_scale * dt;
                            b.vy += (dpy / dist) * fall * 0.18 * dt;
                            b.vx += p_vx * fall * 0.55 * x_scale * dt;
                            b.vy += p_vy * fall * 0.55 * dt;
                            b.temp = (b.temp + fall * 0.18 * dt).min(1.0);
                            b.flash = (b.flash + fall * 0.52 * dt).min(0.85);
                            b.wobble_amp = (b.wobble_amp + fall * (p_vx.hypot(p_vy) * 0.14) * dt).min(0.32);
                        }
                        1 => {
                            // Heat Finger: warms wax directly so cool sinking blobs surge upward!
                            b.temp = (b.temp + fall * 0.95 * dt).min(1.0);
                            b.vy += fall * 0.24 * dt;
                            b.flash = (b.flash + fall * 1.15 * dt).min(1.25);
                        }
                        2 => {
                            // Repel / Part wax cleanly away from cursor
                            b.vx -= (dpx / dist) * fall * 0.55 * x_scale * dt;
                            b.vy -= (dpy / dist) * fall * 0.55 * dt;
                            b.wobble_amp = (b.wobble_amp + fall * 0.18 * dt).min(0.34);
                        }
                        _ => {}
                    }
                }
            }

            // Gentle blob-to-blob soft repulsion so columns stay lively & rhythmic (no clumping into 1 ball)
            if sim_dt > 0.0001 {
                for j in 0..n_blobs {
                    if i == j {
                        continue;
                    }
                    if !is_fluid && self.blobs[j].lamp != lamp_idx {
                        continue;
                    }
                    let (ox, oy) = world_pos[j];
                    let dx = wx - ox;
                    let dy = wy - oy;
                    let dist = dx.hypot(dy).max(0.008);
                    let min_sep = (self.blobs[i].r + self.blobs[j].r) * (if is_fluid { 1.52 } else { 0.90 });
                    if dist < min_sep {
                        let push = (1.0 - dist / min_sep) * (if is_fluid { 0.28 } else { 0.18 });
                        let x_scale = if is_fluid { 1.0 } else { 2.8 };
                        self.blobs[i].vx += (dx / dist) * push * x_scale * sim_dt;
                        self.blobs[i].vy += (dy / dist) * push * sim_dt;
                    }
                }
            }

            // Viscous damping & integrate
            let step_t = if sim_dt > 0.0001 { sim_dt } else { dt * 0.35 };
            let damp = (-drag * dt).exp();
            let b = &mut self.blobs[i];
            b.vx *= damp;
            b.vy *= damp;
            b.x += b.vx * step_t;
            b.y += b.vy * step_t;

            // Soft glass cylinder walls (or viewport wrap/bounce in Full-Screen Fluid mode)
            if is_fluid {
                if b.x < 0.08 {
                    b.x = 0.08;
                    b.vx = b.vx.abs() * 0.72;
                } else if b.x > asp - 0.08 {
                    b.x = asp - 0.08;
                    b.vx = -b.vx.abs() * 0.72;
                }
                if b.y < 0.09 {
                    b.y = 0.09;
                    b.vy = b.vy.abs() * 0.65;
                    b.temp = (b.temp + 0.45).min(1.0);
                } else if b.y > 0.91 {
                    b.y = 0.91;
                    b.vy = -b.vy.abs() * 0.65;
                    b.temp = (b.temp - 0.45).max(0.0);
                }
            } else {
                if b.x < -0.58 {
                    b.x = -0.58;
                    b.vx = b.vx.abs() * 0.55;
                } else if b.x > 0.58 {
                    b.x = 0.58;
                    b.vx = -b.vx.abs() * 0.55;
                }
                if b.y < 0.095 {
                    b.y = 0.095;
                    b.vy = b.vy.abs() * 0.42;
                    b.temp = (b.temp + 0.14).min(1.0);
                } else if b.y > 0.905 {
                    b.y = 0.905;
                    b.vy = -b.vy.abs() * 0.42;
                    b.temp = (b.temp - 0.14).max(0.0);
                }
            }
        }

        // Update satellite micro-droplets (gentle gravity/buoyancy + coalesce back into parent wax)
        let mut drop_idx = 0;
        while drop_idx < self.drops.len() {
            let mut absorb = false;
            {
                let d = &mut self.drops[drop_idx];
                d.age += dt;
                // Gentle buoyancy bobbing
                d.vy += (0.045 - d.age * 0.015).clamp(-0.08, 0.08) * dt;
                let damp = (-1.9 * dt).exp();
                d.vx *= damp;
                d.vy *= damp;
                d.x += d.vx * dt;
                d.y += d.vy * dt;

                if is_fluid {
                    if d.x < 0.04 { d.x = 0.04; d.vx = d.vx.abs() * 0.6; }
                    if d.x > asp - 0.04 { d.x = asp - 0.04; d.vx = -d.vx.abs() * 0.6; }
                } else {
                    if d.x < -0.78 { d.x = -0.78; d.vx = d.vx.abs() * 0.6; }
                    if d.x > 0.78 { d.x = 0.78; d.vx = -d.vx.abs() * 0.6; }
                }
                if d.y < 0.07 || d.y > 0.94 {
                    if d.age > 1.8 {
                        absorb = true;
                    } else {
                        d.y = d.y.clamp(0.07, 0.94);
                        d.vy = -d.vy * 0.5;
                    }
                }
            }
            if !absorb && self.drops[drop_idx].age > 2.2 {
                let (dx, dy) = self.drop_world_pos(&self.drops[drop_idx]);
                let dlamp = self.drops[drop_idx].lamp;
                for b in &self.blobs {
                    if !is_fluid && b.lamp != dlamp {
                        continue;
                    }
                    let (bx, by) = self.blob_world_pos(b);
                    if (dx - bx).hypot(dy - by) < b.r * 0.85 {
                        absorb = true;
                        break;
                    }
                }
            }
            if absorb || self.drops[drop_idx].age > 9.5 {
                // Keep at least 1 tiny decorative pearl floating in the column
                if self.drops.len() > self.lamps.len() {
                    self.drops.remove(drop_idx);
                    continue;
                } else {
                    self.drops[drop_idx].age = 0.0;
                    self.drops[drop_idx].y = 0.22;
                    self.drops[drop_idx].vy = 0.08;
                }
            }
            drop_idx += 1;
        }

        // Update tiny rising oil bubbles
        for bu in &mut self.bubbles {
            bu.y += bu.vy * (0.45 + 0.55 * heat_lvl) * dt;
            bu.x += (t * 2.2 + bu.phase).sin() * 0.035 * dt;
            if bu.y > 0.97 {
                bu.y = 0.04;
                bu.x = if is_fluid {
                    (bu.x + 0.27).rem_euclid(asp.max(0.2))
                } else {
                    ((bu.x + 0.9) % 1.4) - 0.7
                };
            }
        }
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ============================================================================
// 4. OPENGL 3.3 CORE / ES 3.0 RENDERER
// ============================================================================

pub struct LavaLampRenderer {
    dummy_vao: GLuint,
    prog_main: GLuint,
    prog_scrim: GLuint,

    // Cached uniform locations for main shader
    u_res: GLint,
    u_time: GLint,
    u_layout: GLint,
    u_low_mode: GLint,
    u_lamp_count: GLint,
    u_blob_count: GLint,
    u_drop_count: GLint,
    u_bubble_count: GLint,
    u_ripple_count: GLint,
    u_heat: GLint,
    u_glow: GLint,
    u_glass: GLint,
    u_pointer_glow: GLint,
    u_pointer: GLint,
    u_lamps: GLint,
    u_col_body: GLint,
    u_col_hot: GLint,
    u_col_core: GLint,
    u_blobs_a: GLint,
    u_blobs_b: GLint,
    u_drops: GLint,
    u_bubbles: GLint,
    u_ripples: GLint,

    // Cached uniform locations for scrim shader
    u_scrim_res: GLint,
    u_scrim_count: GLint,
    u_scrim_icons: GLint,
}

impl LavaLampRenderer {
    pub unsafe fn new(gl: &GlFns) -> Result<Self, String> {
        let mut dummy_vao = 0;
        (gl.GenVertexArrays)(1, &mut dummy_vao);

        let prog_main = match gl.compile_program(FULLSCREEN_VERT, LAVALAMP_FRAG) {
            Ok(p) => p,
            Err(e) => {
                (gl.DeleteVertexArrays)(1, &dummy_vao);
                return Err(format!("lavalamp main shader failed: {e}"));
            }
        };
        let prog_scrim = match gl.compile_program(FULLSCREEN_VERT, LAVALAMP_SCRIM_FRAG) {
            Ok(p) => p,
            Err(e) => {
                (gl.DeleteProgram)(prog_main);
                (gl.DeleteVertexArrays)(1, &dummy_vao);
                return Err(format!("lavalamp scrim shader failed: {e}"));
            }
        };

        Ok(Self {
            dummy_vao,
            prog_main,
            prog_scrim,
            u_res: gl.uniform_loc(prog_main, "u_res"),
            u_time: gl.uniform_loc(prog_main, "u_time"),
            u_layout: gl.uniform_loc(prog_main, "u_layout"),
            u_low_mode: gl.uniform_loc(prog_main, "u_low_mode"),
            u_lamp_count: gl.uniform_loc(prog_main, "u_lamp_count"),
            u_blob_count: gl.uniform_loc(prog_main, "u_blob_count"),
            u_drop_count: gl.uniform_loc(prog_main, "u_drop_count"),
            u_bubble_count: gl.uniform_loc(prog_main, "u_bubble_count"),
            u_ripple_count: gl.uniform_loc(prog_main, "u_ripple_count"),
            u_heat: gl.uniform_loc(prog_main, "u_heat"),
            u_glow: gl.uniform_loc(prog_main, "u_glow"),
            u_glass: gl.uniform_loc(prog_main, "u_glass"),
            u_pointer_glow: gl.uniform_loc(prog_main, "u_pointer_glow"),
            u_pointer: gl.uniform_loc(prog_main, "u_pointer"),
            u_lamps: gl.uniform_loc(prog_main, "u_lamps"),
            u_col_body: gl.uniform_loc(prog_main, "u_col_body"),
            u_col_hot: gl.uniform_loc(prog_main, "u_col_hot"),
            u_col_core: gl.uniform_loc(prog_main, "u_col_core"),
            u_blobs_a: gl.uniform_loc(prog_main, "u_blobs_a"),
            u_blobs_b: gl.uniform_loc(prog_main, "u_blobs_b"),
            u_drops: gl.uniform_loc(prog_main, "u_drops"),
            u_bubbles: gl.uniform_loc(prog_main, "u_bubbles"),
            u_ripples: gl.uniform_loc(prog_main, "u_ripples"),
            u_scrim_res: gl.uniform_loc(prog_scrim, "u_res"),
            u_scrim_count: gl.uniform_loc(prog_scrim, "u_icon_count"),
            u_scrim_icons: gl.uniform_loc(prog_scrim, "u_icons"),
        })
    }

    pub unsafe fn destroy(&mut self, gl: &GlFns) {
        if self.prog_scrim != 0 {
            (gl.DeleteProgram)(self.prog_scrim);
            self.prog_scrim = 0;
        }
        if self.prog_main != 0 {
            (gl.DeleteProgram)(self.prog_main);
            self.prog_main = 0;
        }
        if self.dummy_vao != 0 {
            (gl.DeleteVertexArrays)(1, &self.dummy_vao);
            self.dummy_vao = 0;
        }
    }

    pub unsafe fn render(&mut self, gl: &GlFns, st: &mut AppState) {
        let pw = st.width_px.max(64);
        let ph = st.height_px.max(64);
        let dpr = st.dpi_scale.max(0.5);
        let css_w = st.css_w();
        let css_h = st.css_h();

        let ll = &mut st.lavalamp;
        ll.resize(css_w, css_h, dpr);

        let pal = lamp_palette(ll.params.palette);
        let mut lamps_arr = [[0.0f32; 4]; MAX_LAMPS];
        let mut body_arr = [[0.0f32; 4]; MAX_LAMPS];
        let mut hot_arr = [[0.0f32; 4]; MAX_LAMPS];
        let mut core_arr = [[0.0f32; 4]; MAX_LAMPS];

        let lamp_count = ll.lamps.len().min(MAX_LAMPS);
        for i in 0..lamp_count {
            let lp = ll.lamps[i];
            lamps_arr[i] = [lp.center_x, lp.half_w, lp.surge, lp.phase];
            body_arr[i] = [pal[i].body[0], pal[i].body[1], pal[i].body[2], 1.0];
            hot_arr[i] = [pal[i].hot[0], pal[i].hot[1], pal[i].hot[2], 1.0];
            core_arr[i] = [pal[i].core[0], pal[i].core[1], pal[i].core[2], 1.0];
        }

        let mut blobs_a = [[0.0f32; 4]; MAX_BLOBS];
        let mut blobs_b = [[0.0f32; 4]; MAX_BLOBS];
        let blob_count = ll.blobs.len().min(MAX_BLOBS);
        for i in 0..blob_count {
            let b = ll.blobs[i];
            let (wx, wy) = ll.blob_world_pos(&b);
            // Volume-conserving vertical stretch + harmonic wobble for authentic molten wax feel
            let vel_stretch = (b.vy.abs() * 2.2 + b.vx.abs() * 0.45).clamp(0.0, 0.52);
            let wob = (b.wobble_phase).sin() * b.wobble_amp;
            let sy = (1.0 + vel_stretch * 0.72 + wob * 0.45).clamp(0.68, 1.58);
            let rx = (b.r / sy.sqrt()).max(0.015);
            let ry = (b.r * sy.sqrt()).max(0.015);
            let angle = (b.vx.atan2(b.vy.abs().max(0.08))).clamp(-0.65, 0.65) * 0.52;
            blobs_a[i] = [wx, wy, rx, ry];
            blobs_b[i] = [angle.cos(), angle.sin(), b.lamp as f32, b.flash];
        }

        let mut drops_arr = [[0.0f32; 4]; MAX_DROPS];
        let drop_count = ll.drops.len().min(MAX_DROPS);
        for i in 0..drop_count {
            let d = ll.drops[i];
            let (wx, wy) = ll.drop_world_pos(&d);
            drops_arr[i] = [wx, wy, d.r, d.lamp as f32];
        }

        let mut bubbles_arr = [[0.0f32; 4]; MAX_BUBBLES];
        let bubble_count = if ll.low_mode { 0 } else { ll.bubbles.len().min(MAX_BUBBLES) };
        for i in 0..bubble_count {
            let bu = ll.bubbles[i];
            let (wx, wy) = ll.bubble_world_pos(&bu);
            bubbles_arr[i] = [wx, wy, bu.r, bu.lamp as f32];
        }

        let mut ripples_arr = [[0.0f32; 4]; MAX_RIPPLES];
        let ripple_count = ll.ripples.len().min(MAX_RIPPLES);
        for i in 0..ripple_count {
            let r = ll.ripples[i];
            ripples_arr[i] = [r.x, r.y, r.radius, r.strength];
        }

        (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
        (gl.Viewport)(0, 0, pw, ph);
        (gl.Disable)(GL_SCISSOR_TEST);
        (gl.Disable)(GL_DEPTH_TEST);
        (gl.Disable)(GL_CULL_FACE);
        (gl.Disable)(GL_BLEND);
        (gl.DepthMask)(GL_FALSE);

        (gl.UseProgram)(self.prog_main);
        (gl.Uniform2f)(self.u_res, pw as f32, ph as f32);
        (gl.Uniform1f)(self.u_time, ll.anim_time);
        (gl.Uniform1i)(self.u_layout, ll.params.layout as GLint);
        (gl.Uniform1i)(self.u_low_mode, if ll.low_mode { 1 } else { 0 });
        (gl.Uniform1i)(self.u_lamp_count, lamp_count as GLint);
        (gl.Uniform1i)(self.u_blob_count, blob_count as GLint);
        (gl.Uniform1i)(self.u_drop_count, drop_count as GLint);
        (gl.Uniform1i)(self.u_bubble_count, bubble_count as GLint);
        (gl.Uniform1i)(self.u_ripple_count, ripple_count as GLint);
        (gl.Uniform1f)(self.u_heat, ll.params.heat);
        (gl.Uniform1f)(self.u_glow, ll.params.glow);
        (gl.Uniform1f)(self.u_glass, ll.params.glass);
        (gl.Uniform1f)(self.u_pointer_glow, ll.pointer_glow);
        (gl.Uniform4f)(
            self.u_pointer,
            ll.pointer_wx,
            ll.pointer_wy,
            if ll.pointer_active { 1.0 } else { 0.0 },
            if ll.pointer_down { 1.0 } else { 0.0 },
        );
        (gl.Uniform4fv)(self.u_lamps, MAX_LAMPS as GLsizei, lamps_arr.as_ptr() as *const f32);
        (gl.Uniform4fv)(self.u_col_body, MAX_LAMPS as GLsizei, body_arr.as_ptr() as *const f32);
        (gl.Uniform4fv)(self.u_col_hot, MAX_LAMPS as GLsizei, hot_arr.as_ptr() as *const f32);
        (gl.Uniform4fv)(self.u_col_core, MAX_LAMPS as GLsizei, core_arr.as_ptr() as *const f32);
        (gl.Uniform4fv)(self.u_blobs_a, MAX_BLOBS as GLsizei, blobs_a.as_ptr() as *const f32);
        (gl.Uniform4fv)(self.u_blobs_b, MAX_BLOBS as GLsizei, blobs_b.as_ptr() as *const f32);
        (gl.Uniform4fv)(self.u_drops, MAX_DROPS as GLsizei, drops_arr.as_ptr() as *const f32);
        (gl.Uniform4fv)(self.u_bubbles, MAX_BUBBLES as GLsizei, bubbles_arr.as_ptr() as *const f32);
        (gl.Uniform4fv)(self.u_ripples, MAX_RIPPLES as GLsizei, ripples_arr.as_ptr() as *const f32);

        (gl.BindVertexArray)(self.dummy_vao);
        (gl.DrawArrays)(GL_TRIANGLES, 0, 3);

        // Pass 2: Soft dark scrim behind desktop icons preserving destination alpha == 1.0
        if ll.params.adaptive && ll.icons_vis && !ll.icons.is_empty() {
            let mut icon_arr = [[0.0f32; 4]; 24];
            let ic = ll.icons.len().min(24);
            for (dst, r) in icon_arr.iter_mut().zip(ll.icons.iter().take(ic)) {
                *dst = [r.x * dpr, r.y * dpr, r.w * dpr, r.h * dpr];
            }
            (gl.Enable)(GL_BLEND);
            (gl.BlendFuncSeparate)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, GL_ZERO, GL_ONE);
            (gl.UseProgram)(self.prog_scrim);
            (gl.Uniform2f)(self.u_scrim_res, pw as f32, ph as f32);
            (gl.Uniform1i)(self.u_scrim_count, ic as GLint);
            (gl.Uniform4fv)(self.u_scrim_icons, 24, icon_arr.as_ptr() as *const f32);
            (gl.DrawArrays)(GL_TRIANGLES, 0, 3);
            (gl.Disable)(GL_BLEND);
        }

        (gl.BindVertexArray)(0);
        (gl.UseProgram)(0);
        (gl.DepthMask)(GL_TRUE);
    }
}

// ============================================================================
// 5. UNIT & GPU VISUAL VERIFICATION TESTS
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    #[test]
    fn params_parse_strings_numbers_and_bounds() {
        let mut m = HashMap::new();
        m.insert("layout".into(), Value::String("fluid".into()));
        m.insert("palette".into(), Value::String("sunset".into()));
        m.insert("heat".into(), Value::from(9.9));
        m.insert("glow".into(), Value::from(-1.0));
        m.insert("blobCount".into(), Value::from(99));
        m.insert("mouseMode".into(), Value::String("heat".into()));
        m.insert("adaptive".into(), Value::Bool(false));

        let p = LavaLampParams::from_raw_params(&m);
        assert_eq!(p.layout, 3);
        assert_eq!(p.palette, 1);
        assert_eq!(p.heat, 2.0);
        assert_eq!(p.glow, 0.0);
        assert_eq!(p.blob_count, 10);
        assert_eq!(p.mouse_mode, 1);
        assert!(!p.adaptive);
    }

    #[test]
    fn mouse_click_blob_spawns_droplets_and_ripple_and_drag_moves_blob() {
        let mut st = LavaLampState::default();
        st.resize(1280.0, 720.0, 1.0);
        let init_drops = st.drops.len();
        let (bx, by) = st.blob_world_pos(&st.blobs[0]);
        let css_x = (bx / st.aspect()) * st.css_w;
        let css_y = (1.0 - by) * st.css_h;

        assert!(st.handle_mouse(1, css_x, css_y));
        assert!(st.grab.is_some());
        assert!(!st.ripples.is_empty());
        assert!(st.drops.len() > init_drops);
        assert!(st.blobs[0].flash > 0.9);

        // Drag upward and verify blob follows cursor
        let old_y = st.blobs[0].y;
        assert!(st.handle_mouse(0, css_x, (css_y - 120.0).max(40.0)));
        assert!(st.blobs[0].y > old_y);
        assert!(!st.handle_mouse(2, css_x, (css_y - 120.0).max(40.0)));
        assert!(st.grab.is_none());
    }

    #[test]
    fn clicking_heater_base_surges_column_and_step_stays_finite() {
        let mut st = LavaLampState::default();
        st.resize(1280.0, 720.0, 1.0);
        let cx = st.lamps[1].center_x;
        let css_x = (cx / st.aspect()) * st.css_w;
        let css_y = st.css_h * 0.94;
        assert!(st.handle_mouse(1, css_x, css_y));
        assert!(st.lamps[1].surge > 0.9);
        for _ in 0..120 {
            st.step(0.033);
        }
        assert!(st.blobs.iter().all(|b| b.x.is_finite() && b.y.is_finite() && b.r > 0.0));
        assert!(st.drops.iter().all(|d| d.x.is_finite() && d.y.is_finite()));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn gpu_render_lavalamp_windows_png_check() {
        if crate::skip_gpu_tests_in_headless_ci() {
            return;
        }
        use crate::renderer::Renderer;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExA, DefWindowProcA, DestroyWindow, RegisterClassA, WNDCLASSA, WS_POPUP,
        };

        let out_dir = std::env::var_os("DDGL_LAVALAMP_OUT_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let _ = std::fs::create_dir_all(&out_dir);

        unsafe {
            let hinst = GetModuleHandleA(std::ptr::null());
            let cls = b"DiyarGlLavaLampTest\0";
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
                b"lavalamp_test\0".as_ptr(),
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

            // 1. Default Neon Quartet (4 lamps matching uploaded video)
            st.set_theme("lavalamp");
            for _ in 0..35 {
                st.step(0.033);
            }
            renderer.render(&gl, &mut st);
            assert_eq!((gl.GetError)(), GL_NO_ERROR);
            save_frame("ddgl_lavalamp_quartet.png", &mut buf, &mut flipped);

            // 2. Interactive click burst + bottom heater surge + icon scrims
            st.handle_json(r#"{"t":"icons","vis":true,"r":[[24,24,92,102],[24,132,92,210],[124,24,192,102]]}"#);
            let (bx, by) = st.lavalamp.blob_world_pos(&st.lavalamp.blobs[8]);
            let mx = (bx / st.lavalamp.aspect()) * dw as f32;
            let my = (1.0 - by) * dh as f32;
            st.handle_mouse(1, mx, my);
            st.handle_mouse(2, mx, my);
            let cx3 = (st.lavalamp.lamps[3].center_x / st.lavalamp.aspect()) * dw as f32;
            st.handle_mouse(1, cx3, dh as f32 * 0.94);
            st.handle_mouse(2, cx3, dh as f32 * 0.94);
            for _ in 0..8 {
                st.step(0.033);
            }
            renderer.render(&gl, &mut st);
            assert_eq!((gl.GetError)(), GL_NO_ERROR);
            save_frame("ddgl_lavalamp_interactive.png", &mut buf, &mut flipped);

            // 3. Full-Screen Fluid mode with swirling blended neon wax
            st.handle_json(r#"{"t":"settings","theme":"lavalamp","params":{"layout":"fluid","palette":"neon-quartet","glow":1.25}}"#);
            for _ in 0..25 {
                st.step(0.033);
            }
            let cx = dw as f32 * 0.5;
            let cy = dh as f32 * 0.5;
            st.handle_mouse(1, cx, cy);
            for _ in 0..6 {
                st.step(0.033);
            }
            renderer.render(&gl, &mut st);
            assert_eq!((gl.GetError)(), GL_NO_ERROR);
            save_frame("ddgl_lavalamp_fluid.png", &mut buf, &mut flipped);

            renderer.destroy(&gl);
            drop(ctx);
            DestroyWindow(hwnd);
        }
    }
}
