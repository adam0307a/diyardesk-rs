//! LULL FOCUS (`lull-focus`) — Native Rust + OpenGL 3.3 Liquid Soft-UI Focus Companion.
//!
//! Renders an interactive porcelain/oat/slate neumorphic focus workspace with:
//! - Viscous liquid metaball spawn choreography (coalescing into cards via smooth-min SDF)
//! - Dual-light soft shadows & highlights, recessed wells, and glowing coral liquid fills
//! - Live focus timer dial, real-time 3D coral metaballs inside an obsidian soundscape card,
//!   draggable liquid ambience column, 4-7-8 breathing crater, DND toggle, and day streak ring
//! - Responsive desktop bento / vertical stack / right dock / minimal layouts + icon avoidance

pub mod layout;
pub mod shaders;

use crate::gl::*;
use crate::shaders::FULLSCREEN_VERT;
use crate::state::{AppState, Rect};
use crate::text::TextRenderer;
use jiff::{Span, Zoned};
use layout::{compute_layout, hit_test, morph_cards, HitTarget, LullLayout};
use serde_json::Value;
use shaders::LULL_SURFACE_FRAG;
use std::collections::HashMap;

// ============================================================================
// 1. PARAMETERS & PALETTE
// ============================================================================

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LullFocusParams {
    /// 0 = bento, 1 = stack, 2 = rightDock, 3 = minimal
    pub layout: usize,
    /// 0 = porcelain (#E4E9E6), 1 = warmOat (#EAE5DD), 2 = softSlate (#212529), 3 = auto
    pub surface_tone: usize,
    /// 0 = coral (#FF6B35), 1 = amber (#F29B38), 2 = mint (#2FB98A), 3 = cobalt (#4B7BFF)
    pub accent_tone: usize,
    /// Overall widget cluster scale (0.75 .. 1.35)
    pub widget_scale: f32,
    /// Play liquid metaball spawn choreography when activated or reset
    pub liquid_morph: bool,
    /// Animation speed multiplier (0.3 .. 2.0)
    pub speed: f32,
    /// 0 = 25m, 1 = 45m, 2 = 60m
    pub focus_minutes: usize,
    /// 24h vs 12h AM/PM clock display
    pub clock_24: bool,
    /// 0 = recessed, 1 = raised, 2 = off
    pub icon_cradles: usize,
    /// Avoid clustering desktop icons & adapt cradles
    pub adaptive: bool,
}

impl Default for LullFocusParams {
    fn default() -> Self {
        Self {
            layout: 0,
            surface_tone: 0,
            accent_tone: 0,
            widget_scale: 1.0,
            liquid_morph: true,
            speed: 1.0,
            focus_minutes: 1,
            clock_24: false,
            icon_cradles: 0,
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

impl LullFocusParams {
    pub fn from_raw_params(raw: &HashMap<String, Value>) -> Self {
        Self {
            layout: parse_enum(raw, "layout", &["bento", "stack", "rightDock", "minimal"], 0),
            surface_tone: parse_enum(raw, "surfaceTone", &["porcelain", "warmOat", "softSlate", "auto"], 0),
            accent_tone: parse_enum(raw, "accentTone", &["coral", "amber", "mint", "cobalt"], 0),
            widget_scale: parse_f32(raw, "widgetScale", 1.0, 0.75, 1.35),
            liquid_morph: parse_bool(raw, "liquidMorph", true),
            speed: parse_f32(raw, "speed", 1.0, 0.3, 2.0),
            focus_minutes: parse_enum(raw, "focusMinutes", &["25", "45", "60"], 1),
            clock_24: parse_bool(raw, "clock24", false),
            icon_cradles: parse_enum(raw, "iconCradles", &["recessed", "raised", "off"], 0),
            adaptive: parse_bool(raw, "adaptive", true),
        }
    }

    pub fn focus_duration_secs(&self) -> f32 {
        match self.focus_minutes {
            0 => 25.0 * 60.0,
            2 => 60.0 * 60.0,
            _ => 45.0 * 60.0,
        }
    }
}

#[derive(Clone, Copy)]
struct SurfacePalette {
    bg: [f32; 3],
    card: [f32; 3],
    hi: [f32; 3],
    sh: [f32; 3],
    ink_hi: [f32; 4],
    ink_mid: [f32; 4],
    ink_soft: [f32; 4],
    is_dark: bool,
}

fn resolve_surface(tone: usize, env_hour: f32) -> SurfacePalette {
    let resolved = if tone == 3 {
        if !(6.5..19.5).contains(&env_hour) {
            2
        } else {
            0
        }
    } else {
        tone.min(2)
    };

    match resolved {
        1 => SurfacePalette {
            // Warm Oat
            bg: [0.914, 0.894, 0.863],
            card: [0.945, 0.929, 0.902],
            hi: [1.0, 0.992, 0.976],
            sh: [0.757, 0.729, 0.690],
            ink_hi: [0.14, 0.13, 0.12, 1.0],
            ink_mid: [0.32, 0.30, 0.28, 1.0],
            ink_soft: [0.50, 0.48, 0.45, 1.0],
            is_dark: false,
        },
        2 => SurfacePalette {
            // Soft Slate (dark neumorphic)
            bg: [0.125, 0.141, 0.157],
            card: [0.157, 0.176, 0.196],
            hi: [0.243, 0.271, 0.302],
            sh: [0.055, 0.063, 0.075],
            ink_hi: [0.93, 0.95, 0.97, 1.0],
            ink_mid: [0.75, 0.79, 0.83, 1.0],
            ink_soft: [0.55, 0.59, 0.64, 1.0],
            is_dark: true,
        },
        _ => SurfacePalette {
            // Porcelain Sage (signature video palette)
            bg: [0.894, 0.914, 0.902],
            card: [0.929, 0.945, 0.937],
            hi: [1.0, 1.0, 1.0],
            sh: [0.725, 0.757, 0.741],
            ink_hi: [0.10, 0.12, 0.11, 1.0],
            ink_mid: [0.29, 0.33, 0.31, 1.0],
            ink_soft: [0.47, 0.51, 0.49, 1.0],
            is_dark: false,
        },
    }
}

fn resolve_accent(tone: usize) -> ([f32; 3], [f32; 3]) {
    match tone {
        1 => ([0.953, 0.612, 0.224], [0.996, 0.757, 0.427]), // Amber
        2 => ([0.184, 0.725, 0.541], [0.388, 0.863, 0.690]), // Mint
        3 => ([0.294, 0.482, 1.000], [0.490, 0.659, 1.000]), // Cobalt
        _ => ([1.000, 0.420, 0.208], [1.000, 0.588, 0.365]), // Coral (signature Lull orange)
    }
}

const SOUNDSCAPE_LABELS: [&str; 4] = [
    "Rainfall / Lo-Fi 02",
    "Warm Vinyl / Focus 01",
    "Night Cabin / Calm 03",
    "Cedar Rain / Deep 04",
];

const BLOCK_NAMES: [&str; 3] = ["DEEP", "FLOW", "ULTRA"];

// ============================================================================
// 2. STATE
// ============================================================================

pub struct LullFocusState {
    pub params: LullFocusParams,
    pub w_css: f32,
    pub h_css: f32,
    pub dpr: f32,
    pub low_mode: bool,
    pub env_hour: f32,
    pub rev: u64,
    layout_dirty: bool,
    cached_layout: LullLayout,

    pub anim_time: f32,
    pub morph_t: f32,
    pub focus_active: bool,
    pub focus_blend: f32,
    pub timer_elapsed_sec: f32,
    pub session_num: u32,
    pub block_kind: usize,

    pub ambience_level: f32,
    pub ambience_display: f32,
    pub ambience_wave: f32,
    dragging_ambience: bool,

    pub breathe_time: f32,
    pub breathe_cycle: u32,

    pub dnd_on: bool,
    pub dnd_anim: f32,
    pub day_streak: u32,
    pub streak_pulse: f32,

    pub local_playing: bool,
    pub soundscape_idx: usize,
    pub audio_smooth: f32,

    pub pointer_x: f32,
    pub pointer_y: f32,
    pub pointer_active: bool,
    pub hover_target: Option<HitTarget>,
    pub press_target: Option<HitTarget>,

    pub icons: Vec<Rect>,
    pub icons_visible: bool,
    outbox: Vec<String>,
}

impl Default for LullFocusState {
    fn default() -> Self {
        let mut s = Self {
            params: LullFocusParams::default(),
            w_css: 1280.0,
            h_css: 720.0,
            dpr: 1.0,
            low_mode: false,
            env_hour: 12.0,
            rev: 1,
            layout_dirty: true,
            cached_layout: LullLayout::default(),
            anim_time: 0.0,
            morph_t: 0.0,
            focus_active: true,
            focus_blend: 1.0,
            timer_elapsed_sec: 432.0, // 07:12 iconic showcase state
            session_num: 7,
            block_kind: 0,
            ambience_level: 0.64,
            ambience_display: 0.64,
            ambience_wave: 0.0,
            dragging_ambience: false,
            breathe_time: 2.0,
            breathe_cycle: 3,
            dnd_on: true,
            dnd_anim: 1.0,
            day_streak: 12,
            streak_pulse: 0.0,
            local_playing: true,
            soundscape_idx: 0,
            audio_smooth: 0.0,
            pointer_x: 0.0,
            pointer_y: 0.0,
            pointer_active: false,
            hover_target: None,
            press_target: None,
            icons: Vec::new(),
            icons_visible: false,
            outbox: Vec::new(),
        };
        s.ensure_layout();
        s
    }
}

impl LullFocusState {
    pub fn set_low_mode(&mut self, low: bool) {
        self.low_mode = low;
    }

    pub fn set_env_hour(&mut self, hour: f32) {
        self.env_hour = hour;
    }

    pub fn on_activated(&mut self) {
        self.morph_t = if self.params.liquid_morph { 0.0 } else { 1.0 };
        self.layout_dirty = true;
    }

    pub fn resize(&mut self, w_css: f32, h_css: f32, dpr: f32) {
        let nw = w_css.max(320.0);
        let nh = h_css.max(240.0);
        let ndpr = dpr.max(0.5);
        if (self.w_css - nw).abs() > 0.5
            || (self.h_css - nh).abs() > 0.5
            || (self.dpr - ndpr).abs() > 0.01
        {
            self.w_css = nw;
            self.h_css = nh;
            self.dpr = ndpr;
            self.layout_dirty = true;
            self.rev = self.rev.wrapping_add(1);
        }
    }

    pub fn sync_params(&mut self, params: LullFocusParams) {
        if self.params != params {
            let layout_changed = self.params.layout != params.layout
                || (self.params.widget_scale - params.widget_scale).abs() > 0.001
                || self.params.adaptive != params.adaptive;
            self.params = params;
            if layout_changed {
                self.layout_dirty = true;
                self.rev = self.rev.wrapping_add(1);
            }
            if !self.params.liquid_morph && self.morph_t < 1.0 {
                self.morph_t = 1.0;
            }
        }
    }

    pub fn set_icons(&mut self, icons: &[Rect], visible: bool) {
        self.icons.clear();
        if visible {
            self.icons.extend(icons.iter().copied().take(32));
        }
        self.icons_visible = visible;
        self.layout_dirty = true;
        self.rev = self.rev.wrapping_add(1);
    }

    pub fn ensure_layout(&mut self) -> LullLayout {
        if self.layout_dirty {
            self.cached_layout = compute_layout(
                self.w_css,
                self.h_css,
                self.params.layout,
                self.params.widget_scale,
                self.params.adaptive,
                &self.icons,
                self.icons_visible,
            );
            self.layout_dirty = false;
        }
        self.cached_layout
    }

    pub fn ui_rects(&mut self) -> Vec<[i32; 4]> {
        let lay = self.ensure_layout();
        let mut out = Vec::with_capacity(lay.card_count);
        for i in 0..lay.card_count.min(7) {
            let r = lay.card_rects[i];
            if r.w > 4.0 && r.h > 4.0 {
                out.push([
                    r.x.floor() as i32,
                    r.y.floor() as i32,
                    r.w.ceil() as i32,
                    r.h.ceil() as i32,
                ]);
            }
        }
        out
    }

    pub fn drain_events(&mut self) -> Vec<String> {
        std::mem::take(&mut self.outbox)
    }

    /// Computes normalized breathing orb pulse in `[0.0, 1.0]` and current phase label.
    /// 4s inhale -> 7s hold -> 8s exhale (19s full cycle).
    pub fn breathe_phase(&self) -> (f32, &'static str) {
        let t = self.breathe_time.rem_euclid(19.0);
        if t < 4.0 {
            let u = t / 4.0;
            let ease = 0.5 - 0.5 * (u * std::f32::consts::PI).cos();
            (ease, "inhale")
        } else if t < 11.0 {
            let hold_wobble = ((t - 4.0) * 1.8).sin() * 0.03;
            ((0.97 + hold_wobble).clamp(0.0, 1.0), "hold")
        } else {
            let u = (t - 11.0) / 8.0;
            let ease = 0.5 + 0.5 * (u * std::f32::consts::PI).cos();
            (ease, "exhale")
        }
    }

    pub fn step(&mut self, dt_raw: f32, audio_level: f32, _media_playing: bool, _media_active: bool) {
        let dt = dt_raw.clamp(0.0, 0.08);
        let spd = self.params.speed.clamp(0.3, 2.0);
        self.anim_time += dt * spd;

        // Liquid morph spawn choreography (~3.4 seconds)
        if !self.params.liquid_morph {
            self.morph_t = 1.0;
        } else if self.morph_t < 1.0 {
            self.morph_t = (self.morph_t + dt * (0.29 * spd.max(0.6))).min(1.0);
        }

        // Smooth animated transitions
        let target_focus = if self.focus_active { 1.0 } else { 0.0 };
        self.focus_blend += (target_focus - self.focus_blend) * (dt * 10.0).min(1.0);

        let target_dnd = if self.dnd_on { 1.0 } else { 0.0 };
        self.dnd_anim += (target_dnd - self.dnd_anim) * (dt * 12.0).min(1.0);

        self.ambience_display += (self.ambience_level - self.ambience_display) * (dt * 14.0).min(1.0);
        self.ambience_wave = (self.ambience_wave - dt * 1.6).max(0.0);
        self.streak_pulse = (self.streak_pulse - dt * 2.5).max(0.0);
        self.audio_smooth += (audio_level.clamp(0.0, 1.5) - self.audio_smooth) * (dt * 10.0).min(1.0);

        // Live focus timer progression once settled
        if self.focus_active && self.morph_t >= 0.85 {
            self.timer_elapsed_sec += dt;
            let total = self.params.focus_duration_secs();
            if self.timer_elapsed_sec >= total {
                self.timer_elapsed_sec = 0.0;
                self.session_num = self.session_num.saturating_add(1).min(99);
                self.day_streak = self.day_streak.saturating_add(1).min(365);
                self.streak_pulse = 1.0;
            }
        }

        // 4-7-8 breathing cycle progression
        let prev_cycle_idx = (self.breathe_time / 19.0).floor() as u32;
        self.breathe_time += dt;
        let next_cycle_idx = (self.breathe_time / 19.0).floor() as u32;
        if next_cycle_idx > prev_cycle_idx {
            self.breathe_cycle = (self.breathe_cycle % 6) + 1;
        }
    }

    fn set_ambience_from_pointer(&mut self, y: f32, slot: Rect) {
        let norm = ((slot.y + slot.h - y) / slot.h.max(1.0)).clamp(0.06, 0.98);
        self.ambience_level = norm;
        self.ambience_wave = 1.0;
    }

    /// Handles pointer events (`kind`: 0=move, 1=down, 2=up, 3=leave).
    /// Returns `(handled, rects_changed)`.
    pub fn handle_mouse(
        &mut self,
        kind: i32,
        x: f32,
        y: f32,
        media_active: bool,
    ) -> (bool, bool) {
        if kind == 3 {
            self.pointer_active = false;
            self.hover_target = None;
            self.press_target = None;
            self.dragging_ambience = false;
            return (false, false);
        }

        self.pointer_x = x;
        self.pointer_y = y;
        self.pointer_active = true;
        let lay = self.ensure_layout();

        if kind == 0 {
            if self.dragging_ambience {
                self.set_ambience_from_pointer(y, lay.ambience_slot);
                return (true, false);
            }
            self.hover_target = hit_test(&lay, x, y, self.morph_t);
            return (self.hover_target.is_some(), false);
        }

        if kind == 2 {
            let was_active = self.press_target.is_some() || self.dragging_ambience;
            self.press_target = None;
            self.dragging_ambience = false;
            return (was_active, false);
        }

        // kind == 1 (mouse down)
        let target = hit_test(&lay, x, y, self.morph_t);
        self.press_target = target;
        let Some(t) = target else {
            return (false, false);
        };

        let mut rects_changed = false;
        match t {
            HitTarget::MorphBtn => {
                if self.params.liquid_morph {
                    self.morph_t = 0.0;
                } else {
                    self.morph_t = 0.25;
                }
            }
            HitTarget::SessionPill | HitTarget::PlusBtn => {
                self.session_num = if self.session_num >= 99 { 1 } else { self.session_num + 1 };
                self.block_kind = (self.block_kind + 1) % BLOCK_NAMES.len();
                self.timer_elapsed_sec = 0.0;
                self.focus_active = true;
            }
            HitTarget::BlockBellBtn | HitTarget::DndCard => {
                self.dnd_on = !self.dnd_on;
            }
            HitTarget::BlockAmbBtn => {
                let next = if self.ambience_level < 0.45 {
                    0.64
                } else if self.ambience_level < 0.78 {
                    0.88
                } else {
                    0.34
                };
                self.ambience_level = next;
                self.ambience_wave = 1.0;
            }
            HitTarget::TimerDial => {
                self.timer_elapsed_sec = 0.0;
                self.focus_active = true;
            }
            HitTarget::SoundArt => {
                self.soundscape_idx = (self.soundscape_idx + 1) % SOUNDSCAPE_LABELS.len();
            }
            HitTarget::MediaPrev => {
                if media_active {
                    self.outbox.push(r#"{"t":"mediaCmd","action":"prev","pos":0}"#.into());
                } else {
                    self.soundscape_idx = (self.soundscape_idx + SOUNDSCAPE_LABELS.len() - 1)
                        % SOUNDSCAPE_LABELS.len();
                }
            }
            HitTarget::MediaPlay => {
                if media_active {
                    self.outbox.push(r#"{"t":"mediaCmd","action":"toggle","pos":0}"#.into());
                } else {
                    self.local_playing = !self.local_playing;
                }
            }
            HitTarget::FocusPill => {
                self.focus_active = !self.focus_active;
                rects_changed = true;
            }
            HitTarget::AmbienceSlot => {
                self.dragging_ambience = true;
                self.set_ambience_from_pointer(y, lay.ambience_slot);
            }
            HitTarget::BreatheCard => {
                self.breathe_time = 0.0;
                self.breathe_cycle = (self.breathe_cycle % 6) + 1;
            }
            HitTarget::StreakCard => {
                self.day_streak = if self.day_streak >= 99 { 1 } else { self.day_streak + 1 };
                self.streak_pulse = 1.0;
            }
        }

        (true, rects_changed)
    }
}

// ============================================================================
// 3. OPENGL 3.3 RENDERER
// ============================================================================

pub struct LullFocusRenderer {
    prog: GLuint,
    dummy_vao: GLuint,

    u_res: GLint,
    u_time: GLint,
    u_scale: GLint,
    u_k_goo: GLint,
    u_detail_alpha: GLint,
    u_focus_blend: GLint,
    u_amb_level: GLint,
    u_amb_wave: GLint,
    u_breathe_pulse: GLint,
    u_dnd_anim: GLint,
    u_timer_frac: GLint,
    u_streak_frac: GLint,
    u_audio: GLint,
    u_is_dark: GLint,
    u_playing: GLint,

    u_bg_col: GLint,
    u_card_col: GLint,
    u_hi_col: GLint,
    u_sh_col: GLint,
    u_accent_lo: GLint,
    u_accent_hi: GLint,

    u_pointer: GLint,
    u_pointer_on: GLint,
    u_hover_id: GLint,
    u_press_id: GLint,
    u_dnd_on: GLint,
    u_card_count: GLint,
    u_icon_style: GLint,
    u_icon_count: GLint,

    u_cards_rect: [GLint; 7],
    u_cards_r: [GLint; 7],

    u_btn_morph: GLint,
    u_pill_session: GLint,
    u_block_well: GLint,
    u_btn_bell: GLint,
    u_btn_amb: GLint,
    u_timer_dial: GLint,
    u_sound_art: GLint,
    u_media_pill: GLint,
    u_amb_slot: GLint,
    u_breathe_well: GLint,
    u_dnd_track: GLint,
    u_streak_ring: GLint,

    u_icons: [GLint; 32],
}

fn rect_to_vec4(r: Rect) -> [f32; 4] {
    [r.x + r.w * 0.5, r.y + r.h * 0.5, r.w * 0.5, r.h * 0.5]
}

impl LullFocusRenderer {
    pub unsafe fn new(gl: &GlFns) -> Result<Self, String> {
        let prog = gl.compile_program(FULLSCREEN_VERT, LULL_SURFACE_FRAG)?;
        let mut dummy_vao = 0;
        (gl.GenVertexArrays)(1, &mut dummy_vao);

        let u_cards_rect = std::array::from_fn(|i| gl.uniform_loc(prog, &format!("u_cards_rect[{i}]")));
        let u_cards_r = std::array::from_fn(|i| gl.uniform_loc(prog, &format!("u_cards_r[{i}]")));
        let u_icons = std::array::from_fn(|i| gl.uniform_loc(prog, &format!("u_icons[{i}]")));

        Ok(Self {
            prog,
            dummy_vao,
            u_res: gl.uniform_loc(prog, "u_res"),
            u_time: gl.uniform_loc(prog, "u_time"),
            u_scale: gl.uniform_loc(prog, "u_scale"),
            u_k_goo: gl.uniform_loc(prog, "u_k_goo"),
            u_detail_alpha: gl.uniform_loc(prog, "u_detail_alpha"),
            u_focus_blend: gl.uniform_loc(prog, "u_focus_blend"),
            u_amb_level: gl.uniform_loc(prog, "u_amb_level"),
            u_amb_wave: gl.uniform_loc(prog, "u_amb_wave"),
            u_breathe_pulse: gl.uniform_loc(prog, "u_breathe_pulse"),
            u_dnd_anim: gl.uniform_loc(prog, "u_dnd_anim"),
            u_timer_frac: gl.uniform_loc(prog, "u_timer_frac"),
            u_streak_frac: gl.uniform_loc(prog, "u_streak_frac"),
            u_audio: gl.uniform_loc(prog, "u_audio"),
            u_is_dark: gl.uniform_loc(prog, "u_is_dark"),
            u_playing: gl.uniform_loc(prog, "u_playing"),
            u_bg_col: gl.uniform_loc(prog, "u_bg_col"),
            u_card_col: gl.uniform_loc(prog, "u_card_col"),
            u_hi_col: gl.uniform_loc(prog, "u_hi_col"),
            u_sh_col: gl.uniform_loc(prog, "u_sh_col"),
            u_accent_lo: gl.uniform_loc(prog, "u_accent_lo"),
            u_accent_hi: gl.uniform_loc(prog, "u_accent_hi"),
            u_pointer: gl.uniform_loc(prog, "u_pointer"),
            u_pointer_on: gl.uniform_loc(prog, "u_pointer_on"),
            u_hover_id: gl.uniform_loc(prog, "u_hover_id"),
            u_press_id: gl.uniform_loc(prog, "u_press_id"),
            u_dnd_on: gl.uniform_loc(prog, "u_dnd_on"),
            u_card_count: gl.uniform_loc(prog, "u_card_count"),
            u_icon_style: gl.uniform_loc(prog, "u_icon_style"),
            u_icon_count: gl.uniform_loc(prog, "u_icon_count"),
            u_cards_rect,
            u_cards_r,
            u_btn_morph: gl.uniform_loc(prog, "u_btn_morph"),
            u_pill_session: gl.uniform_loc(prog, "u_pill_session"),
            u_block_well: gl.uniform_loc(prog, "u_block_well"),
            u_btn_bell: gl.uniform_loc(prog, "u_btn_bell"),
            u_btn_amb: gl.uniform_loc(prog, "u_btn_amb"),
            u_timer_dial: gl.uniform_loc(prog, "u_timer_dial"),
            u_sound_art: gl.uniform_loc(prog, "u_sound_art"),
            u_media_pill: gl.uniform_loc(prog, "u_media_pill"),
            u_amb_slot: gl.uniform_loc(prog, "u_amb_slot"),
            u_breathe_well: gl.uniform_loc(prog, "u_breathe_well"),
            u_dnd_track: gl.uniform_loc(prog, "u_dnd_track"),
            u_streak_ring: gl.uniform_loc(prog, "u_streak_ring"),
            u_icons,
        })
    }

    pub unsafe fn destroy(&mut self, gl: &GlFns) {
        if self.dummy_vao != 0 {
            (gl.DeleteVertexArrays)(1, &self.dummy_vao);
            self.dummy_vao = 0;
        }
        if self.prog != 0 {
            (gl.DeleteProgram)(self.prog);
            self.prog = 0;
        }
    }

    pub unsafe fn render(&mut self, gl: &GlFns, st: &mut AppState, text: &mut TextRenderer) {
        let pw = st.width_px.max(64);
        let ph = st.height_px.max(64);
        let css_w = st.css_w();
        let css_h = st.css_h();
        let dpi = st.dpi_scale.max(0.5);

        let playing = if st.media.active {
            st.media.playing
        } else {
            st.lull_focus.local_playing
        };
        let media_title = if st.media.active && !st.media.title.trim().is_empty() {
            st.media.title.clone()
        } else {
            SOUNDSCAPE_LABELS[st.lull_focus.soundscape_idx % SOUNDSCAPE_LABELS.len()].to_string()
        };

        let lf = &mut st.lull_focus;
        let lay = lf.ensure_layout();
        let (morphed, k_goo, detail_alpha) = morph_cards(&lay, lf.morph_t);
        let surf = resolve_surface(lf.params.surface_tone, lf.env_hour);
        let (acc_lo, acc_hi) = resolve_accent(lf.params.accent_tone);
        let (breathe_pulse, breathe_label) = lf.breathe_phase();

        let timer_total = lf.params.focus_duration_secs();
        let timer_frac = (lf.timer_elapsed_sec / timer_total.max(60.0)).clamp(0.0, 1.0);
        let streak_frac = ((lf.day_streak as f32 / 16.0) + lf.streak_pulse * 0.05).clamp(0.05, 1.0);

        // ---- PASS 1: Analytical SDF Soft-UI Surface ----
        (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
        (gl.Viewport)(0, 0, pw, ph);
        (gl.Disable)(GL_DEPTH_TEST);
        (gl.Disable)(GL_CULL_FACE);
        (gl.Disable)(GL_BLEND);

        (gl.UseProgram)(self.prog);
        (gl.Uniform2f)(self.u_res, css_w, css_h);
        (gl.Uniform1f)(self.u_time, lf.anim_time);
        (gl.Uniform1f)(self.u_scale, lay.scale);
        (gl.Uniform1f)(self.u_k_goo, k_goo);
        (gl.Uniform1f)(self.u_detail_alpha, detail_alpha);
        (gl.Uniform1f)(self.u_focus_blend, lf.focus_blend);
        (gl.Uniform1f)(self.u_amb_level, lf.ambience_display);
        (gl.Uniform1f)(self.u_amb_wave, lf.ambience_wave);
        (gl.Uniform1f)(self.u_breathe_pulse, breathe_pulse);
        (gl.Uniform1f)(self.u_dnd_anim, lf.dnd_anim);
        (gl.Uniform1f)(self.u_timer_frac, timer_frac);
        (gl.Uniform1f)(self.u_streak_frac, streak_frac);
        (gl.Uniform1f)(self.u_audio, lf.audio_smooth);
        (gl.Uniform1f)(self.u_is_dark, if surf.is_dark { 1.0 } else { 0.0 });
        (gl.Uniform1f)(self.u_playing, if playing { 1.0 } else { 0.0 });

        (gl.Uniform3f)(self.u_bg_col, surf.bg[0], surf.bg[1], surf.bg[2]);
        (gl.Uniform3f)(self.u_card_col, surf.card[0], surf.card[1], surf.card[2]);
        (gl.Uniform3f)(self.u_hi_col, surf.hi[0], surf.hi[1], surf.hi[2]);
        (gl.Uniform3f)(self.u_sh_col, surf.sh[0], surf.sh[1], surf.sh[2]);
        (gl.Uniform3f)(self.u_accent_lo, acc_lo[0], acc_lo[1], acc_lo[2]);
        (gl.Uniform3f)(self.u_accent_hi, acc_hi[0], acc_hi[1], acc_hi[2]);

        (gl.Uniform2f)(self.u_pointer, lf.pointer_x, lf.pointer_y);
        (gl.Uniform1i)(self.u_pointer_on, if lf.pointer_active { 1 } else { 0 });
        (gl.Uniform1i)(
            self.u_hover_id,
            lf.hover_target.map(|t| t.as_id()).unwrap_or(0),
        );
        (gl.Uniform1i)(
            self.u_press_id,
            lf.press_target.map(|t| t.as_id()).unwrap_or(0),
        );
        (gl.Uniform1i)(self.u_dnd_on, if lf.dnd_on { 1 } else { 0 });
        (gl.Uniform1i)(self.u_card_count, lay.card_count as i32);

        let icon_style = if lf.params.adaptive {
            lf.params.icon_cradles as i32
        } else {
            2
        };
        let icon_count = if lf.icons_visible && icon_style < 2 {
            lf.icons.len().min(32)
        } else {
            0
        };
        (gl.Uniform1i)(self.u_icon_style, icon_style);
        (gl.Uniform1i)(self.u_icon_count, icon_count as i32);

        for i in 0..7 {
            let c = morphed[i];
            (gl.Uniform4f)(self.u_cards_rect[i], c.cx, c.cy, c.hx, c.hy);
            (gl.Uniform1f)(self.u_cards_r[i], c.r);
        }

        let set_v4 = |loc: GLint, r: Rect| {
            let v = rect_to_vec4(r);
            (gl.Uniform4f)(loc, v[0], v[1], v[2], v[3]);
        };
        set_v4(self.u_btn_morph, lay.btn_morph);
        set_v4(self.u_pill_session, lay.pill_session);
        set_v4(self.u_block_well, lay.block_well);
        set_v4(self.u_btn_bell, lay.btn_bell);
        set_v4(self.u_btn_amb, lay.btn_amb_preset);
        set_v4(self.u_timer_dial, lay.timer_dial);
        set_v4(self.u_sound_art, lay.sound_art);
        set_v4(self.u_media_pill, lay.media_pill);
        set_v4(self.u_amb_slot, lay.ambience_slot);
        set_v4(self.u_breathe_well, lay.breathe_well);
        set_v4(self.u_dnd_track, lay.dnd_track);
        set_v4(self.u_streak_ring, lay.streak_ring);

        for i in 0..icon_count {
            let ic = lf.icons[i];
            (gl.Uniform4f)(self.u_icons[i], ic.x, ic.y, ic.w, ic.h);
        }

        (gl.BindVertexArray)(self.dummy_vao);
        (gl.DrawArrays)(GL_TRIANGLES, 0, 3);
        (gl.BindVertexArray)(0);

        // ---- PASS 2: Crisp Typography (Destination-Alpha Safe Blending) ----
        if detail_alpha > 0.02 {
            let fade = |c: [f32; 4]| [c[0], c[1], c[2], c[3] * detail_alpha];
            let ink_hi = fade(surf.ink_hi);
            let ink_mid = fade(surf.ink_mid);
            let ink_soft = fade(surf.ink_soft);

            let sc = lay.scale;
            let hr = lay.card_rects[0];
            let hx_s = hr.w / 344.0;
            let hy_s = hr.h / 314.0;
            let hs = hx_s.min(hy_s);

            let now = Zoned::now();
            let date_str = format!("{:02}/{:02}", now.day(), now.month());
            let time_str = if lf.params.clock_24 {
                format!("{:02}:{:02}", now.hour(), now.minute())
            } else {
                let h24 = now.hour() as u32;
                let is_pm = h24 >= 12;
                let h12 = if h24 % 12 == 0 { 12 } else { h24 % 12 };
                format!("{}:{:02} {}", h12, now.minute(), if is_pm { "PM" } else { "AM" })
            };

            text.begin();

            // Hero: Date & Time
            text.push(
                gl,
                &date_str,
                hr.x + 22.0 * hx_s,
                hr.y + 39.0 * hy_s,
                19.5 * hs,
                dpi,
                true,
                ink_hi,
                0,
                None,
            );
            text.push(
                gl,
                &time_str,
                hr.x + 22.0 * hx_s,
                hr.y + 67.0 * hy_s,
                25.5 * hs,
                dpi,
                true,
                ink_hi,
                0,
                None,
            );

            // Top-right session badge ("07")
            let ps = lay.pill_session;
            text.push(
                gl,
                &format!("{:02}", lf.session_num),
                ps.x + ps.w * 0.5,
                ps.y + ps.h * 0.5 + 3.6 * hs,
                10.5 * hs,
                dpi,
                true,
                ink_mid,
                1,
                None,
            );

            // Current block bar
            let bw = lay.block_well;
            text.push(
                gl,
                "Current block",
                bw.x + 14.0 * hs,
                bw.y + bw.h * 0.39,
                8.5 * hs,
                dpi,
                false,
                ink_soft,
                0,
                None,
            );
            let sess_lbl = format!("S.{:02}", lf.session_num);
            let sess_x = bw.x + 14.0 * hs;
            let sess_y = bw.y + bw.h * 0.78;
            text.push(gl, &sess_lbl, sess_x, sess_y, 15.5 * hs, dpi, true, ink_hi, 0, None);
            let sess_w = text.measure(gl, &sess_lbl, 15.5 * hs, dpi, true);
            text.push(
                gl,
                BLOCK_NAMES[lf.block_kind % BLOCK_NAMES.len()],
                sess_x + sess_w + 8.0 * hs,
                bw.y + bw.h * 0.76,
                8.8 * hs,
                dpi,
                true,
                ink_soft,
                0,
                None,
            );

            // Timer Dial readout
            let td = lay.timer_dial;
            let mins = (lf.timer_elapsed_sec as u32) / 60;
            let secs = (lf.timer_elapsed_sec as u32) % 60;
            let total_mins = (timer_total / 60.0).round() as u32;
            text.push(
                gl,
                &format!("{mins:02}:{secs:02}"),
                td.x + td.w * 0.5,
                td.y + td.h * 0.54,
                20.0 * hs,
                dpi,
                true,
                ink_hi,
                1,
                None,
            );
            text.push(
                gl,
                &format!("{total_mins:02}:00 total"),
                td.x + td.w * 0.5,
                td.y + td.h * 0.67,
                8.6 * hs,
                dpi,
                false,
                ink_soft,
                1,
                None,
            );

            // Soundscape track title
            let sa = lay.sound_art;
            text.push(
                gl,
                &media_title,
                sa.x + sa.w * 0.5,
                sa.y + sa.h + 13.5 * hy_s,
                8.8 * hs,
                dpi,
                false,
                ink_mid,
                1,
                Some(sa.w + 20.0 * hs),
            );

            // Focus CTA Pill text
            if lay.card_count > 1 {
                let fp = lay.card_rects[1];
                let fp_col = if lf.focus_blend > 0.5 {
                    [1.0, 0.98, 0.95, detail_alpha]
                } else {
                    ink_mid
                };
                let fp_label = if lf.focus_active {
                    "focusing  \u{00B7}  deep work"
                } else {
                    "start focus"
                };
                text.push(
                    gl,
                    fp_label,
                    fp.x + fp.w * 0.5 + 8.0 * sc,
                    fp.y + fp.h * 0.5 + 4.4 * sc,
                    12.8 * sc,
                    dpi,
                    true,
                    fp_col,
                    1,
                    Some(fp.w - 48.0 * sc),
                );
            }

            // Secondary cards
            if lay.card_count > 3 {
                // Ambience
                let ac = lay.card_rects[3];
                let pct = (lf.ambience_display * 100.0).round() as i32;
                text.push(
                    gl,
                    &format!("{pct}%"),
                    ac.x + ac.w * 0.5,
                    ac.y + ac.h * 0.215,
                    15.5 * sc,
                    dpi,
                    true,
                    ink_hi,
                    1,
                    None,
                );
                text.push(
                    gl,
                    "ambience",
                    ac.x + ac.w * 0.5,
                    ac.y + ac.h * 0.285,
                    9.2 * sc,
                    dpi,
                    false,
                    ink_soft,
                    1,
                    None,
                );

                // Breathe
                let bc = lay.card_rects[4];
                text.push(
                    gl,
                    "Breathe",
                    bc.x + bc.w * 0.5,
                    bc.y + 30.0 * sc,
                    13.0 * sc,
                    dpi,
                    true,
                    ink_hi,
                    1,
                    None,
                );
                text.push(
                    gl,
                    "4 \u{00B7} 7 \u{00B7} 8 rhythm",
                    bc.x + bc.w * 0.5,
                    bc.y + 44.0 * sc,
                    8.2 * sc,
                    dpi,
                    false,
                    ink_soft,
                    1,
                    None,
                );
                text.push(
                    gl,
                    breathe_label,
                    bc.x + bc.w * 0.5,
                    bc.y + bc.h - 33.0 * sc,
                    12.5 * sc,
                    dpi,
                    true,
                    ink_hi,
                    1,
                    None,
                );
                text.push(
                    gl,
                    &format!("cycle {} of 6", lf.breathe_cycle),
                    bc.x + bc.w * 0.5,
                    bc.y + bc.h - 19.0 * sc,
                    8.2 * sc,
                    dpi,
                    false,
                    ink_soft,
                    1,
                    None,
                );

                // Do Not Disturb
                let dc = lay.card_rects[5];
                text.push(
                    gl,
                    "Do not disturb",
                    dc.x + 12.0 * sc,
                    dc.y + 22.0 * sc,
                    10.2 * sc,
                    dpi,
                    true,
                    ink_hi,
                    0,
                    Some(dc.w - 20.0 * sc),
                );
                let rem_mins = ((timer_total - lf.timer_elapsed_sec).max(60.0) / 60.0).ceil() as i64;
                let until_dt = Span::new()
                    .try_minutes(rem_mins)
                    .ok()
                    .and_then(|s| now.checked_add(s).ok())
                    .unwrap_or_else(|| now.clone());
                let dnd_sub = if lf.dnd_on {
                    format!("until {:02}:{:02}", until_dt.hour(), until_dt.minute())
                } else {
                    "off".to_string()
                };
                text.push(
                    gl,
                    &dnd_sub,
                    dc.x + 12.0 * sc,
                    dc.y + 34.5 * sc,
                    8.2 * sc,
                    dpi,
                    false,
                    ink_soft,
                    0,
                    Some(dc.w - 20.0 * sc),
                );

                // Day Streak
                let scard = lay.card_rects[6];
                let sring = lay.streak_ring;
                text.push(
                    gl,
                    &format!("{}", lf.day_streak),
                    sring.x + sring.w * 0.5,
                    sring.y + sring.h * 0.5 + 5.0 * sc,
                    14.5 * sc,
                    dpi,
                    true,
                    ink_hi,
                    1,
                    None,
                );
                text.push(
                    gl,
                    "day streak",
                    scard.x + scard.w * 0.5,
                    scard.y + scard.h - 14.0 * sc,
                    9.0 * sc,
                    dpi,
                    false,
                    ink_soft,
                    1,
                    None,
                );
            }

            (gl.Enable)(GL_BLEND);
            (gl.BlendFuncSeparate)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, GL_ZERO, GL_ONE);
            text.flush(gl, css_w, css_h);
            (gl.Disable)(GL_BLEND);
        }
    }
}

// ============================================================================
// 4. UNIT & GPU VISUAL VERIFICATION TESTS
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lull_params_parse_and_defaults() {
        let def = LullFocusParams::default();
        assert_eq!(def.layout, 0);
        assert_eq!(def.surface_tone, 0);
        assert_eq!(def.accent_tone, 0);
        assert!(def.liquid_morph);
        assert_eq!(def.focus_minutes, 1);

        let mut raw = HashMap::new();
        raw.insert("layout".into(), Value::String("rightDock".into()));
        raw.insert("surfaceTone".into(), Value::String("softSlate".into()));
        raw.insert("accentTone".into(), Value::String("mint".into()));
        raw.insert("widgetScale".into(), serde_json::json!(1.25));
        raw.insert("liquidMorph".into(), Value::Bool(false));
        raw.insert("focusMinutes".into(), Value::String("60".into()));
        raw.insert("clock24".into(), Value::Bool(true));

        let p = LullFocusParams::from_raw_params(&raw);
        assert_eq!(p.layout, 2);
        assert_eq!(p.surface_tone, 2);
        assert_eq!(p.accent_tone, 2);
        assert!((p.widget_scale - 1.25).abs() < 1e-4);
        assert!(!p.liquid_morph);
        assert_eq!(p.focus_minutes, 2);
        assert!(p.clock_24);
    }

    #[test]
    fn lull_layout_modes_and_icon_avoidance() {
        let bento = compute_layout(1920.0, 1080.0, 0, 1.0, true, &[], false);
        assert_eq!(bento.card_count, 7);
        assert!(bento.card_rects[1].x > bento.card_rects[0].x + bento.card_rects[0].w);

        // Portrait screen auto-falls back from bento (0) to vertical stack
        let portrait = compute_layout(720.0, 1280.0, 0, 1.0, true, &[], false);
        assert!(portrait.card_rects[1].y > portrait.card_rects[0].y + portrait.card_rects[0].h);

        // Left-side desktop icons push bento rightwards cleanly
        let left_icons = [
            Rect { x: 24.0, y: 32.0, w: 72.0, h: 86.0 },
            Rect { x: 24.0, y: 140.0, w: 72.0, h: 86.0 },
            Rect { x: 112.0, y: 32.0, w: 72.0, h: 86.0 },
        ];
        let avoided = compute_layout(1280.0, 720.0, 0, 1.0, true, &left_icons, true);
        assert!(
            avoided.card_rects[0].x > 184.0,
            "hero card should clear left icons, x={}",
            avoided.card_rects[0].x
        );

        // Minimal mode has 3 cards
        let minimal = compute_layout(1280.0, 720.0, 3, 1.0, true, &[], false);
        assert_eq!(minimal.card_count, 3);
    }

    #[test]
    fn lull_liquid_morph_progression() {
        let lay = compute_layout(1280.0, 720.0, 0, 1.0, true, &[], false);
        let (c0, k0, d0) = morph_cards(&lay, 0.0);
        let (cm, km, dm) = morph_cards(&lay, 0.42);
        let (c1, k1, d1) = morph_cards(&lay, 1.0);

        assert!((k0 - 0.0).abs() < 1e-4);
        assert!(km > 10.0, "mid morph must have viscous smooth-min bridge k={km}");
        assert!((k1 - 0.0).abs() < 1e-4);
        assert_eq!(d0, 0.0);
        assert!(dm < 0.01);
        assert_eq!(d1, 1.0);
        assert!((c0[0].cx - c0[3].cx).abs() < 1e-3);
        assert!((c1[0].cx - lay.cards[0].cx).abs() < 1e-3);
        assert!(cm[3].cx != c1[3].cx);
    }

    #[test]
    fn lull_mouse_interactions_and_media_events() {
        let mut st = LullFocusState::default();
        st.resize(1280.0, 720.0, 1.0);
        st.morph_t = 1.0;
        let lay = st.ensure_layout();

        // Click Focus Pill -> toggles focus_active
        let fc = lay.cards[1];
        let (handled, rects_changed) = st.handle_mouse(1, fc.cx, fc.cy, false);
        assert!(handled && rects_changed);
        assert!(!st.focus_active);
        st.handle_mouse(2, fc.cx, fc.cy, false);

        // Click DND card -> toggles dnd_on
        let dc = lay.cards[5];
        let (handled, _) = st.handle_mouse(1, dc.cx, dc.cy, false);
        assert!(handled);
        assert!(!st.dnd_on);
        st.handle_mouse(2, dc.cx, dc.cy, false);

        // Drag Ambience slot near top -> raises ambience_level
        let slot = lay.ambience_slot;
        st.handle_mouse(1, slot.x + slot.w * 0.5, slot.y + slot.h * 0.15, false);
        assert!(st.ambience_level > 0.78);
        st.handle_mouse(2, slot.x + slot.w * 0.5, slot.y + slot.h * 0.15, false);

        // Click Media Play while OS media is active -> emits mediaCmd
        let mp = lay.btn_media_play;
        st.handle_mouse(1, mp.x + mp.w * 0.5, mp.y + mp.h * 0.5, true);
        let evs = st.drain_events();
        assert_eq!(evs.len(), 1);
        assert!(evs[0].contains("mediaCmd"));

        // Click Morph Replay -> restarts morph_t at 0
        let mb = lay.btn_morph;
        st.handle_mouse(1, mb.x + mb.w * 0.5, mb.y + mb.h * 0.5, false);
        assert_eq!(st.morph_t, 0.0);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn gpu_render_lull_focus_pngs() {
        if crate::skip_gpu_tests_in_headless_ci() {
            return;
        }
        use crate::gl::WglContext;
        use crate::renderer::Renderer;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExA, DefWindowProcA, DestroyWindow, RegisterClassA, WNDCLASSA, WS_POPUP,
        };

        unsafe {
            let hinst = GetModuleHandleA(std::ptr::null());
            let cls = b"DiyarLullFocusGpuTest\0";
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
            let (pw, ph) = (1280i32, 720i32);
            let hwnd = CreateWindowExA(
                0,
                cls.as_ptr(),
                b"lullfocustest\0".as_ptr(),
                WS_POPUP,
                0,
                0,
                64,
                64,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let ctx = WglContext::create(hwnd).expect("WglContext failed");
            assert!(ctx.make_current());
            let gl = GlFns::load().expect("GlFns::load failed");

            let mut fbo = 0u32;
            let mut tex = 0u32;
            (gl.GenFramebuffers)(1, &mut fbo);
            (gl.GenTextures)(1, &mut tex);
            (gl.BindTexture)(GL_TEXTURE_2D, tex);
            (gl.TexImage2D)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA8 as GLint,
                pw,
                ph,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                std::ptr::null(),
            );
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR as GLint);
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR as GLint);
            (gl.BindFramebuffer)(GL_FRAMEBUFFER, fbo);
            (gl.FramebufferTexture2D)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, tex, 0);
            assert_eq!((gl.CheckFramebufferStatus)(GL_FRAMEBUFFER), GL_FRAMEBUFFER_COMPLETE);

            let mut renderer = Renderer::new(&gl).expect("Renderer::new failed");
            let mut st = AppState::new(pw, ph, 1.0);
            st.set_theme("lull-focus");
            st.handle_json(r#"{"t":"icons","vis":true,"r":[[36,36,104,124],[36,148,104,236],[36,260,104,348]]}"#);

            let out_dir = std::env::var_os("DIYARDESK_LULL_VERIFY_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            let _ = std::fs::create_dir_all(&out_dir);

            let mut raw = vec![0u8; (pw * ph * 4) as usize];
            let mut flipped = vec![0u8; (pw * ph * 4) as usize];

            let mut render_shot = |name: &str, st: &mut AppState| -> Vec<u8> {
                while (gl.GetError)() != GL_NO_ERROR {}
                let _guard = DefaultFboGuard::new(fbo);
                (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
                renderer.render(&gl, st);
                let err = (gl.GetError)();
                assert_eq!(err, GL_NO_ERROR, "GL error 0x{:X} on {name}", err);
                (gl.Finish)();
                (gl.ReadPixels)(
                    0,
                    0,
                    pw,
                    ph,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    raw.as_mut_ptr() as *mut std::ffi::c_void,
                );
                drop(_guard);
                assert!(raw.chunks_exact(4).all(|px| px[3] == 255), "{name} leaked non-opaque alpha");
                crate::flip_rgba_vertical(&raw, &mut flipped, pw as usize, ph as usize);
                if std::env::var_os("DIYARDESK_LULL_VERIFY_DIR").is_some() {
                    let png_path = out_dir.join(name);
                    image::save_buffer(&png_path, &flipped, pw as u32, ph as u32, image::ColorType::Rgba8)
                        .expect("save lull png");
                }
                raw.clone()
            };

            // 1. Mid-morph liquid melting state
            st.lull_focus.morph_t = 0.42;
            let morph_buf = render_shot("verify_lull_morph_mid.png", &mut st);

            // 2. Settled Desktop Bento (Porcelain Sage + Coral + Left Icons)
            st.lull_focus.morph_t = 1.0;
            st.step(0.1);
            let bento_buf = render_shot("verify_lull_bento_settled.png", &mut st);
            assert_ne!(morph_buf, bento_buf);
            let coral_px = bento_buf
                .chunks_exact(4)
                .filter(|px| px[0] > 210 && px[1] > 80 && px[1] < 175 && px[2] < 130)
                .count();
            assert!(coral_px > 5_000, "expected coral accent pixels, got {coral_px}");
            let dark_obs_px = bento_buf
                .chunks_exact(4)
                .filter(|px| px[0] < 48 && px[1] < 48 && px[2] < 52)
                .count();
            assert!(dark_obs_px > 2_000, "expected obsidian soundscape pixels, got {dark_obs_px}");

            // 3. Classic vertical stack
            st.handle_json(r#"{"t":"settings","v":{"layout":"stack","surfaceTone":"porcelain"}}"#);
            st.lull_focus.morph_t = 1.0;
            st.step(0.05);
            let stack_buf = render_shot("verify_lull_stack_classic.png", &mut st);
            assert_ne!(bento_buf, stack_buf);

            // 4. Dark Soft Slate theme
            st.handle_json(r#"{"t":"settings","v":{"layout":"bento","surfaceTone":"softSlate"}}"#);
            st.lull_focus.morph_t = 1.0;
            st.step(0.05);
            let slate_buf = render_shot("verify_lull_soft_slate.png", &mut st);
            assert_ne!(bento_buf, slate_buf);

            renderer.destroy(&gl);
            (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
            (gl.DeleteTextures)(1, &tex);
            (gl.DeleteFramebuffers)(1, &fbo);
            drop(ctx);
            DestroyWindow(hwnd);
        }
    }
}
