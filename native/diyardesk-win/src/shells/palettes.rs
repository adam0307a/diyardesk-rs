//! Color palettes and dynamic HSL theme builders for Ambxst, ML4W, and Caelestia shells.

use eframe::egui::Color32;

pub fn hex_color(hex: &str) -> Color32 {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(24);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(24);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(32);
        return Color32::from_rgb(r, g, b);
    }
    Color32::from_rgb(24, 24, 32)
}

pub fn with_alpha(c: Color32, opacity: f32) -> Color32 {
    let a = (opacity.clamp(0.05, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn blend_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| ((x as f32) * (1.0 - f) + (y as f32) * f).round() as u8;
    Color32::from_rgb(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()))
}

pub fn rgb_to_hsl(r_u8: u8, g_u8: u8, b_u8: u8) -> (f64, f64, f64) {
    let r = (r_u8 as f64) / 255.0;
    let g = (g_u8 as f64) / 255.0;
    let b = (b_u8 as f64) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-6 {
        ((g - b) / d) + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / d) + 2.0
    } else {
        ((r - g) / d) + 4.0
    };
    h *= 60.0;
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

pub fn hsl_color(h: f64, s: f64, l: f64) -> Color32 {
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (((h.rem_euclid(360.0)) / 60.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;
    let (r1, g1, b1) = match (h.rem_euclid(360.0) / 60.0) as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to_u8 = |v: f64| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(to_u8(r1), to_u8(g1), to_u8(b1))
}

// ---------------------------------------------------------------------------
// 1. Ambxst Palettes (11 presets)
// ---------------------------------------------------------------------------

pub const AMBXST_PRESETS: &[(&str, &str)] = &[
    ("ambxst", "Ambxst Crimson"),
    ("kanagawa", "Kanagawa"),
    ("gruvbox_dark", "Gruvbox Dark"),
    ("gruvbox_light", "Gruvbox Light"),
    ("oled_mono", "OLED Noir"),
    ("forest_glass", "Forest Glass"),
    ("frutiger_aero", "Frutiger Aero"),
    ("spongebob", "SpongeBob Pop"),
    ("manga", "Manga Ink"),
    ("win95", "Windows 95"),
    ("dynamic", "Dynamic Wallpaper"),
];

#[derive(Clone, Debug)]
pub struct AmbxstPalette {
    pub id: &'static str,
    pub name: &'static str,
    pub is_light: bool,
    pub is_oled: bool,
    pub bg_base: Color32,
    pub bg_elevated: Color32,
    pub bg_control: Color32,
    pub bg_hover: Color32,
    pub accent: Color32,
    pub accent_strong: Color32,
    pub on_accent: Color32,
    pub border: Color32,
    pub bevel_light: Color32,
    pub pattern_dot: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub error: Color32,
    pub success: Color32,
    pub warn: Color32,
    pub media_accent: Color32,
    pub corner_radius: f32,
    pub border_width: f32,
    pub default_opacity: f32,
    pub default_bar_pos: &'static str,
    pub default_bar_style: &'static str,
    pub surface_style: &'static str,
}

impl AmbxstPalette {
    /// Copy whose surface colours (pills, chips, borders) carry the bar opacity, so the
    /// "Bar opacity" slider fades the whole bar evenly instead of leaving solid pills on a
    /// see-through strip. Text and accent colours stay opaque for legibility.
    pub fn with_surface_alpha(&self, opacity: f32) -> Self {
        let f = opacity.clamp(0.0, 1.0);
        let mut p = self.clone();
        for c in [
            &mut p.bg_base,
            &mut p.bg_elevated,
            &mut p.bg_control,
            &mut p.bg_hover,
            &mut p.border,
            &mut p.bevel_light,
            &mut p.pattern_dot,
        ] {
            *c = c.gamma_multiply(f);
        }
        p
    }
    pub fn resolve(
        preset_id: &str,
        seed: Color32,
        oled_override: bool,
        light_override: bool,
    ) -> Self {
        let key = preset_id.trim().to_lowercase();
        let mut p = match key.as_str() {
            "kanagawa" => Self {
                id: "kanagawa",
                name: "Kanagawa",
                is_light: false,
                is_oled: false,
                bg_base: hex_color("#1f1f28"),
                bg_elevated: hex_color("#16161d"),
                bg_control: hex_color("#2a2a37"),
                bg_hover: hex_color("#363646"),
                accent: hex_color("#c8b482"),
                accent_strong: hex_color("#e6c384"),
                on_accent: hex_color("#16161d"),
                border: hex_color("#444156"),
                bevel_light: hex_color("#54546d"),
                pattern_dot: hex_color("#2a2a37"),
                text: hex_color("#dcd7ba"),
                text_muted: hex_color("#9cabca"),
                error: hex_color("#e82424"),
                success: hex_color("#98bb6c"),
                warn: hex_color("#e6c384"),
                media_accent: hex_color("#e46876"),
                corner_radius: 12.0,
                border_width: 1.0,
                default_opacity: 0.95,
                default_bar_pos: "bottom",
                default_bar_style: "attached",
                surface_style: "solid",
            },
            "gruvbox_light" => Self {
                id: "gruvbox_light",
                name: "Gruvbox Light",
                is_light: true,
                is_oled: false,
                bg_base: hex_color("#ebdbb2"),
                bg_elevated: hex_color("#f2e5bc"),
                bg_control: hex_color("#dfce9f"),
                bg_hover: hex_color("#d5c4a1"),
                accent: hex_color("#79740e"),
                accent_strong: hex_color("#98971a"),
                on_accent: hex_color("#fbf1c7"),
                border: hex_color("#bdae93"),
                bevel_light: hex_color("#fbf1c7"),
                pattern_dot: hex_color("#d5c4a1"),
                text: hex_color("#282828"),
                text_muted: hex_color("#665c54"),
                error: hex_color("#cc241d"),
                success: hex_color("#79740e"),
                warn: hex_color("#b57614"),
                media_accent: hex_color("#cc241d"),
                corner_radius: 14.0,
                border_width: 1.0,
                default_opacity: 0.96,
                default_bar_pos: "bottom",
                default_bar_style: "attached",
                surface_style: "solid",
            },
            "gruvbox_dark" => Self {
                id: "gruvbox_dark",
                name: "Gruvbox Dark",
                is_light: false,
                is_oled: false,
                bg_base: hex_color("#242424"),
                bg_elevated: hex_color("#1d2021"),
                bg_control: hex_color("#32302f"),
                bg_hover: hex_color("#3c3836"),
                accent: hex_color("#b8bb26"),
                accent_strong: hex_color("#fabd2f"),
                on_accent: hex_color("#1d2021"),
                border: hex_color("#504945"),
                bevel_light: hex_color("#665c54"),
                pattern_dot: hex_color("#32302f"),
                text: hex_color("#ebdbb2"),
                text_muted: hex_color("#a89984"),
                error: hex_color("#fb4934"),
                success: hex_color("#b8bb26"),
                warn: hex_color("#fabd2f"),
                media_accent: hex_color("#fb4934"),
                corner_radius: 14.0,
                border_width: 1.0,
                default_opacity: 0.95,
                default_bar_pos: "top",
                default_bar_style: "attached",
                surface_style: "solid",
            },
            "oled_mono" => Self {
                id: "oled_mono",
                name: "OLED Noir",
                is_light: false,
                is_oled: true,
                bg_base: hex_color("#000000"),
                bg_elevated: hex_color("#0a0a0a"),
                bg_control: hex_color("#161616"),
                bg_hover: hex_color("#222222"),
                accent: hex_color("#ffffff"),
                accent_strong: hex_color("#e4e4e7"),
                on_accent: hex_color("#000000"),
                border: hex_color("#3a3a3a"),
                bevel_light: hex_color("#52525b"),
                pattern_dot: hex_color("#161616"),
                text: hex_color("#f5f5f5"),
                text_muted: hex_color("#9ca3af"),
                error: hex_color("#f87171"),
                success: hex_color("#4ade80"),
                warn: hex_color("#fbbf24"),
                media_accent: hex_color("#ffffff"),
                corner_radius: 14.0,
                border_width: 1.0,
                default_opacity: 1.0,
                default_bar_pos: "left",
                default_bar_style: "attached",
                surface_style: "solid",
            },
            "spongebob" => Self {
                id: "spongebob",
                name: "SpongeBob Pop",
                is_light: true,
                is_oled: false,
                bg_base: hex_color("#ffe029"),
                bg_elevated: hex_color("#ffea5c"),
                bg_control: hex_color("#f2cb16"),
                bg_hover: hex_color("#ffd000"),
                accent: hex_color("#ff5fa2"),
                accent_strong: hex_color("#e83e8c"),
                on_accent: hex_color("#ffffff"),
                border: hex_color("#6b5600"),
                bevel_light: hex_color("#fff59d"),
                pattern_dot: hex_color("#d9ab00"),
                text: hex_color("#231f00"),
                text_muted: hex_color("#5c4b00"),
                error: hex_color("#dc2626"),
                success: hex_color("#16a34a"),
                warn: hex_color("#d97706"),
                media_accent: hex_color("#ff5fa2"),
                corner_radius: 16.0,
                border_width: 2.0,
                default_opacity: 0.97,
                default_bar_pos: "top",
                default_bar_style: "floating",
                surface_style: "halftone_dots",
            },
            "manga" => Self {
                id: "manga",
                name: "Manga Ink",
                is_light: true,
                is_oled: false,
                bg_base: hex_color("#f2f2f2"),
                bg_elevated: hex_color("#ffffff"),
                bg_control: hex_color("#e4e4e4"),
                bg_hover: hex_color("#d4d4d4"),
                accent: hex_color("#111111"),
                accent_strong: hex_color("#000000"),
                on_accent: hex_color("#ffffff"),
                border: hex_color("#141414"),
                bevel_light: hex_color("#ffffff"),
                pattern_dot: hex_color("#bdbdbd"),
                text: hex_color("#0e0e0e"),
                text_muted: hex_color("#525252"),
                error: hex_color("#dc2626"),
                success: hex_color("#16a34a"),
                warn: hex_color("#ca8a04"),
                media_accent: hex_color("#111111"),
                corner_radius: 14.0,
                border_width: 1.8,
                default_opacity: 0.97,
                default_bar_pos: "top",
                default_bar_style: "attached",
                surface_style: "halftone_manga",
            },
            "win95" => Self {
                id: "win95",
                name: "Windows 95",
                is_light: true,
                is_oled: false,
                bg_base: hex_color("#c0c0c0"),
                bg_elevated: hex_color("#d4d0c8"),
                bg_control: hex_color("#b0b0b0"),
                bg_hover: hex_color("#dcdcdc"),
                accent: hex_color("#000080"),
                accent_strong: hex_color("#1084d0"),
                on_accent: hex_color("#ffffff"),
                border: hex_color("#404040"),
                bevel_light: hex_color("#ffffff"),
                pattern_dot: hex_color("#b0b0b0"),
                text: hex_color("#000000"),
                text_muted: hex_color("#404040"),
                error: hex_color("#a80000"),
                success: hex_color("#008000"),
                warn: hex_color("#808000"),
                media_accent: hex_color("#c96b6b"),
                corner_radius: 0.0,
                border_width: 1.5,
                default_opacity: 1.0,
                default_bar_pos: "bottom",
                default_bar_style: "attached",
                surface_style: "win95_bevel",
            },
            "forest_glass" => Self {
                id: "forest_glass",
                name: "Forest Glass",
                is_light: false,
                is_oled: false,
                bg_base: hex_color("#141b12"),
                bg_elevated: hex_color("#1d271a"),
                bg_control: hex_color("#253220"),
                bg_hover: hex_color("#31422a"),
                accent: hex_color("#c2d66b"),
                accent_strong: hex_color("#a9c445"),
                on_accent: hex_color("#141b12"),
                border: hex_color("#4f6544"),
                bevel_light: hex_color("#738f65"),
                pattern_dot: hex_color("#253220"),
                text: hex_color("#e6ede0"),
                text_muted: hex_color("#9cb092"),
                error: hex_color("#e06c75"),
                success: hex_color("#98c379"),
                warn: hex_color("#e5c07b"),
                media_accent: hex_color("#e06c75"),
                corner_radius: 16.0,
                border_width: 1.0,
                default_opacity: 0.80,
                default_bar_pos: "top",
                default_bar_style: "floating",
                surface_style: "glass",
            },
            "frutiger_aero" => Self {
                id: "frutiger_aero",
                name: "Frutiger Aero",
                is_light: true,
                is_oled: false,
                bg_base: hex_color("#ddf3ec"),
                bg_elevated: hex_color("#eefbf7"),
                bg_control: hex_color("#c8eadf"),
                bg_hover: hex_color("#b2e2d4"),
                accent: hex_color("#44b856"),
                accent_strong: hex_color("#26a4e0"),
                on_accent: hex_color("#ffffff"),
                border: hex_color("#7ccaa6"),
                bevel_light: hex_color("#ffffff"),
                pattern_dot: hex_color("#b2e2d4"),
                text: hex_color("#0e2b22"),
                text_muted: hex_color("#3c6b5c"),
                error: hex_color("#dc2626"),
                success: hex_color("#16a34a"),
                warn: hex_color("#d97706"),
                media_accent: hex_color("#26a4e0"),
                corner_radius: 16.0,
                border_width: 1.2,
                default_opacity: 0.88,
                default_bar_pos: "top",
                default_bar_style: "floating",
                surface_style: "aero",
            },
            "dynamic" => {
                let (h, s, _) = rgb_to_hsl(seed.r(), seed.g(), seed.b());
                let sat = s.clamp(0.32, 0.84);
                Self {
                    id: "dynamic",
                    name: "Dynamic Wallpaper",
                    is_light: false,
                    is_oled: false,
                    bg_base: hsl_color(h, (sat * 0.35).min(0.24), 0.08),
                    bg_elevated: hsl_color(h, (sat * 0.32).min(0.22), 0.12),
                    bg_control: hsl_color(h, (sat * 0.30).min(0.22), 0.17),
                    bg_hover: hsl_color(h, (sat * 0.32).min(0.24), 0.23),
                    accent: hsl_color(h, sat.max(0.58), 0.74),
                    accent_strong: hsl_color((h + 16.0) % 360.0, sat.max(0.64), 0.64),
                    on_accent: hsl_color(h, 0.45, 0.10),
                    border: hsl_color(h, (sat * 0.45).min(0.35), 0.32),
                    bevel_light: hsl_color(h, (sat * 0.35).min(0.30), 0.44),
                    pattern_dot: hsl_color(h, (sat * 0.30).min(0.22), 0.17),
                    text: hsl_color(h, 0.16, 0.94),
                    text_muted: hsl_color(h, 0.14, 0.65),
                    error: hex_color("#f87171"),
                    success: hex_color("#4ade80"),
                    warn: hex_color("#fbbf24"),
                    media_accent: hsl_color(h, sat.max(0.60), 0.72),
                    corner_radius: 14.0,
                    border_width: 1.0,
                    default_opacity: 0.92,
                    default_bar_pos: "top",
                    default_bar_style: "attached",
                    surface_style: "glass",
                }
            }
            _ => Self {
                id: "ambxst",
                name: "Ambxst Crimson",
                is_light: false,
                is_oled: false,
                bg_base: hex_color("#100c0c"),
                bg_elevated: hex_color("#1a1313"),
                bg_control: hex_color("#261b1a"),
                bg_hover: hex_color("#352624"),
                accent: hex_color("#f4a896"),
                accent_strong: hex_color("#ff8570"),
                on_accent: hex_color("#1c0d0b"),
                border: hex_color("#3e2927"),
                bevel_light: hex_color("#5e3f3c"),
                pattern_dot: hex_color("#261b1a"),
                text: hex_color("#f7ebe8"),
                text_muted: hex_color("#bfa39c"),
                error: hex_color("#f87171"),
                success: hex_color("#4ade80"),
                warn: hex_color("#fbbf24"),
                media_accent: hex_color("#ff7b6b"),
                corner_radius: 14.0,
                border_width: 1.0,
                default_opacity: 0.94,
                default_bar_pos: "top",
                default_bar_style: "attached",
                surface_style: "solid",
            },
        };
        if oled_override && !light_override {
            p.is_oled = true;
            p.is_light = false;
            p.bg_base = Color32::BLACK;
            p.bg_elevated = Color32::from_rgb(10, 10, 12);
            p.bg_control = Color32::from_rgb(22, 22, 26);
            p.bevel_light = Color32::from_rgb(56, 56, 62);
            p.pattern_dot = Color32::from_rgb(24, 24, 28);
        } else if light_override && !p.is_light {
            p.is_light = true;
            p.bg_base = Color32::from_rgb(245, 247, 250);
            p.bg_elevated = Color32::WHITE;
            p.bg_control = Color32::from_rgb(232, 237, 244);
            p.bg_hover = Color32::from_rgb(218, 226, 236);
            p.text = Color32::from_rgb(18, 24, 34);
            p.text_muted = Color32::from_rgb(90, 102, 120);
            p.border = Color32::from_rgb(196, 206, 220);
            p.bevel_light = Color32::WHITE;
            p.pattern_dot = Color32::from_rgb(214, 222, 232);
        }
        p
    }
}

// ---------------------------------------------------------------------------
// 2. ML4W Palettes (9 schemes)
// ---------------------------------------------------------------------------

pub const ML4W_SCHEMES: &[(&str, &str)] = &[
    ("ml4w", "ML4W Cyan"),
    ("catppuccin", "Catppuccin Mocha"),
    ("tokyonight", "Tokyo Night"),
    ("nord", "Nord Frost"),
    ("gruvbox", "Gruvbox Dark"),
    ("emerald", "Emerald Mint"),
    ("rose", "Rose Pine"),
    ("light", "ML4W Light"),
    ("dynamic", "Dynamic Wallpaper"),
];

#[derive(Clone, Debug)]
pub struct Ml4wPalette {
    pub id: &'static str,
    pub name: &'static str,
    pub is_light: bool,
    pub bg_base: Color32,
    pub bg_elevated: Color32,
    pub bg_control: Color32,
    pub bg_hover: Color32,
    pub accent: Color32,
    pub accent_strong: Color32,
    pub on_accent: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub error: Color32,
    pub success: Color32,
    pub warn: Color32,
    pub term_dots: [Color32; 8],
}

impl Ml4wPalette {
    /// See [`AmbxstPalette::with_surface_alpha`].
    pub fn with_surface_alpha(&self, opacity: f32) -> Self {
        let f = opacity.clamp(0.0, 1.0);
        let mut p = self.clone();
        for c in [
            &mut p.bg_base,
            &mut p.bg_elevated,
            &mut p.bg_control,
            &mut p.bg_hover,
            &mut p.border,
        ] {
            *c = c.gamma_multiply(f);
        }
        p
    }
    pub fn get_by_id(id: &str, seed: Color32) -> Self {
        match id.trim().to_lowercase().as_str() {
            "dynamic" => Self::build_dynamic(seed, false),
            "catppuccin" => Self {
                id: "catppuccin",
                name: "Catppuccin Mocha",
                is_light: false,
                bg_base: hex_color("#11111b"),
                bg_elevated: hex_color("#181825"),
                bg_control: hex_color("#24273a"),
                bg_hover: hex_color("#313244"),
                accent: hex_color("#cba6f7"),
                accent_strong: hex_color("#b4befe"),
                on_accent: hex_color("#11111b"),
                border: hex_color("#94e2d5"),
                text: hex_color("#cdd6f4"),
                text_muted: hex_color("#a6adc8"),
                error: hex_color("#f38ba8"),
                success: hex_color("#a6e3a1"),
                warn: hex_color("#f9e2af"),
                term_dots: [
                    hex_color("#f38ba8"),
                    hex_color("#fab387"),
                    hex_color("#f9e2af"),
                    hex_color("#a6e3a1"),
                    hex_color("#94e2d5"),
                    hex_color("#89b4fa"),
                    hex_color("#cba6f7"),
                    hex_color("#cdd6f4"),
                ],
            },
            "tokyonight" => Self {
                id: "tokyonight",
                name: "Tokyo Night",
                is_light: false,
                bg_base: hex_color("#101018"),
                bg_elevated: hex_color("#16161e"),
                bg_control: hex_color("#1f2335"),
                bg_hover: hex_color("#292e42"),
                accent: hex_color("#7dcfff"),
                accent_strong: hex_color("#7aa2f7"),
                on_accent: hex_color("#101018"),
                border: hex_color("#7aa2f7"),
                text: hex_color("#c0caf5"),
                text_muted: hex_color("#8390c2"),
                error: hex_color("#f7768e"),
                success: hex_color("#9ece6a"),
                warn: hex_color("#e0af68"),
                term_dots: [
                    hex_color("#f7768e"),
                    hex_color("#ff9e64"),
                    hex_color("#e0af68"),
                    hex_color("#9ece6a"),
                    hex_color("#73daca"),
                    hex_color("#7dcfff"),
                    hex_color("#bb9af7"),
                    hex_color("#c0caf5"),
                ],
            },
            "nord" => Self {
                id: "nord",
                name: "Nord Frost",
                is_light: false,
                bg_base: hex_color("#1b1f27"),
                bg_elevated: hex_color("#242933"),
                bg_control: hex_color("#2e3440"),
                bg_hover: hex_color("#3b4252"),
                accent: hex_color("#88c0d0"),
                accent_strong: hex_color("#8fbcbb"),
                on_accent: hex_color("#1b1f27"),
                border: hex_color("#81a1c1"),
                text: hex_color("#eceff4"),
                text_muted: hex_color("#9aa7bc"),
                error: hex_color("#bf616a"),
                success: hex_color("#a3be8c"),
                warn: hex_color("#ebcb8b"),
                term_dots: [
                    hex_color("#bf616a"),
                    hex_color("#d08770"),
                    hex_color("#ebcb8b"),
                    hex_color("#a3be8c"),
                    hex_color("#8fbcbb"),
                    hex_color("#88c0d0"),
                    hex_color("#b48ead"),
                    hex_color("#eceff4"),
                ],
            },
            "gruvbox" => Self {
                id: "gruvbox",
                name: "Gruvbox Dark",
                is_light: false,
                bg_base: hex_color("#141617"),
                bg_elevated: hex_color("#1d2021"),
                bg_control: hex_color("#282828"),
                bg_hover: hex_color("#3c3836"),
                accent: hex_color("#fabd2f"),
                accent_strong: hex_color("#fe8019"),
                on_accent: hex_color("#141617"),
                border: hex_color("#d79921"),
                text: hex_color("#ebdbb2"),
                text_muted: hex_color("#a89984"),
                error: hex_color("#fb4934"),
                success: hex_color("#b8bb26"),
                warn: hex_color("#fabd2f"),
                term_dots: [
                    hex_color("#fb4934"),
                    hex_color("#fe8019"),
                    hex_color("#fabd2f"),
                    hex_color("#b8bb26"),
                    hex_color("#8ec07c"),
                    hex_color("#83a598"),
                    hex_color("#d3869b"),
                    hex_color("#ebdbb2"),
                ],
            },
            "emerald" => Self {
                id: "emerald",
                name: "Emerald Mint",
                is_light: false,
                bg_base: hex_color("#09110e"),
                bg_elevated: hex_color("#0f1a16"),
                bg_control: hex_color("#162620"),
                bg_hover: hex_color("#20362e"),
                accent: hex_color("#6ee7b7"),
                accent_strong: hex_color("#34d399"),
                on_accent: hex_color("#062016"),
                border: hex_color("#4ade80"),
                text: hex_color("#e1f5ec"),
                text_muted: hex_color("#88b39f"),
                error: hex_color("#f87171"),
                success: hex_color("#4ade80"),
                warn: hex_color("#fbbf24"),
                term_dots: [
                    hex_color("#f87171"),
                    hex_color("#fb923c"),
                    hex_color("#fbbf24"),
                    hex_color("#4ade80"),
                    hex_color("#34d399"),
                    hex_color("#2dd4bf"),
                    hex_color("#38bdf8"),
                    hex_color("#e1f5ec"),
                ],
            },
            "rose" => Self {
                id: "rose",
                name: "Rose Pine",
                is_light: false,
                bg_base: hex_color("#161420"),
                bg_elevated: hex_color("#1f1d2e"),
                bg_control: hex_color("#26233a"),
                bg_hover: hex_color("#332f4d"),
                accent: hex_color("#ebbcba"),
                accent_strong: hex_color("#c4a7e7"),
                on_accent: hex_color("#161420"),
                border: hex_color("#ebbcba"),
                text: hex_color("#e0def4"),
                text_muted: hex_color("#908caa"),
                error: hex_color("#eb6f92"),
                success: hex_color("#9ccfd8"),
                warn: hex_color("#f6c177"),
                term_dots: [
                    hex_color("#eb6f92"),
                    hex_color("#f6c177"),
                    hex_color("#ebbcba"),
                    hex_color("#31748f"),
                    hex_color("#9ccfd8"),
                    hex_color("#c4a7e7"),
                    hex_color("#e0def4"),
                    hex_color("#908caa"),
                ],
            },
            "light" => Self {
                id: "light",
                name: "ML4W Light",
                is_light: true,
                bg_base: hex_color("#f4f9fa"),
                bg_elevated: hex_color("#ffffff"),
                bg_control: hex_color("#e5f0f2"),
                bg_hover: hex_color("#d5e6ea"),
                accent: hex_color("#0891b2"),
                accent_strong: hex_color("#0e7490"),
                on_accent: hex_color("#ffffff"),
                border: hex_color("#0891b2"),
                text: hex_color("#0f1f24"),
                text_muted: hex_color("#4b666d"),
                error: hex_color("#dc2626"),
                success: hex_color("#16a34a"),
                warn: hex_color("#d97706"),
                term_dots: [
                    hex_color("#dc2626"),
                    hex_color("#ea580c"),
                    hex_color("#d97706"),
                    hex_color("#16a34a"),
                    hex_color("#0d9488"),
                    hex_color("#0891b2"),
                    hex_color("#7c3aed"),
                    hex_color("#0f1f24"),
                ],
            },
            _ => Self {
                id: "ml4w",
                name: "ML4W Cyan",
                is_light: false,
                bg_base: hex_color("#0b1113"),
                bg_elevated: hex_color("#111a1d"),
                bg_control: hex_color("#172327"),
                bg_hover: hex_color("#1f2f35"),
                accent: hex_color("#7be8e8"),
                accent_strong: hex_color("#45d8d8"),
                on_accent: hex_color("#071315"),
                border: hex_color("#5ed4d4"),
                text: hex_color("#eaf6f6"),
                text_muted: hex_color("#8ba5aa"),
                error: hex_color("#f87171"),
                success: hex_color("#4ade80"),
                warn: hex_color("#fbbf24"),
                term_dots: [
                    hex_color("#f87171"),
                    hex_color("#fb923c"),
                    hex_color("#fbbf24"),
                    hex_color("#4ade80"),
                    hex_color("#7be8e8"),
                    hex_color("#60a5fa"),
                    hex_color("#c084fc"),
                    hex_color("#eaf6f6"),
                ],
            },
        }
    }

    pub fn build_dynamic(seed: Color32, light: bool) -> Self {
        let (h, s, _) = rgb_to_hsl(seed.r(), seed.g(), seed.b());
        let sat = s.clamp(0.32, 0.86);
        let accent = hsl_color(h, sat.max(0.62), if light { 0.36 } else { 0.72 });
        let accent_strong = hsl_color(
            (h + 14.0) % 360.0,
            sat.max(0.66),
            if light { 0.30 } else { 0.62 },
        );
        Self {
            id: "dynamic",
            name: "Dynamic Wallpaper",
            is_light: light,
            bg_base: if light {
                hsl_color(h, 0.16, 0.96)
            } else {
                hsl_color(h, (sat * 0.36).min(0.24), 0.06)
            },
            bg_elevated: if light {
                hsl_color(h, 0.12, 0.99)
            } else {
                hsl_color(h, (sat * 0.34).min(0.22), 0.095)
            },
            bg_control: if light {
                hsl_color(h, 0.18, 0.91)
            } else {
                hsl_color(h, (sat * 0.32).min(0.20), 0.135)
            },
            bg_hover: if light {
                hsl_color(h, 0.22, 0.85)
            } else {
                hsl_color(h, (sat * 0.34).min(0.22), 0.18)
            },
            accent,
            accent_strong,
            on_accent: if light {
                Color32::WHITE
            } else {
                hsl_color(h, 0.45, 0.08)
            },
            border: hsl_color(h, sat.max(0.55), if light { 0.38 } else { 0.64 }),
            text: if light {
                hsl_color(h, 0.28, 0.12)
            } else {
                hsl_color(h, 0.18, 0.94)
            },
            text_muted: if light {
                hsl_color(h, 0.16, 0.40)
            } else {
                hsl_color(h, 0.14, 0.62)
            },
            error: hex_color("#f87171"),
            success: hex_color("#4ade80"),
            warn: hex_color("#fbbf24"),
            term_dots: [
                hex_color("#f87171"),
                hex_color("#fb923c"),
                hex_color("#fbbf24"),
                hex_color("#4ade80"),
                accent,
                accent_strong,
                hsl_color((h + 210.0) % 360.0, 0.65, 0.72),
                if light {
                    hex_color("#0f1f24")
                } else {
                    hex_color("#eaf6f6")
                },
            ],
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Caelestia Material 3 Palettes (8 schemes)
// ---------------------------------------------------------------------------

pub const CAELESTIA_SCHEMES: &[(&str, &str)] = &[
    ("caelestia", "Caelestia Rose"),
    ("catppuccin", "Catppuccin Mocha"),
    ("tokyonight", "Tokyo Night"),
    ("nord", "Nord Frost"),
    ("gruvbox", "Gruvbox Dark"),
    ("emerald", "Emerald Forest"),
    ("light", "Caelestia Light"),
    ("dynamic", "Dynamic Wallpaper"),
];

#[derive(Clone, Debug)]
pub struct CaelestiaPalette {
    pub id: &'static str,
    pub name: &'static str,
    pub is_light: bool,
    pub surface: Color32,
    pub surface_lowest: Color32,
    pub surface_low: Color32,
    pub surface_container: Color32,
    pub surface_high: Color32,
    pub on_surface: Color32,
    pub on_surface_variant: Color32,
    pub outline_variant: Color32,
    pub primary: Color32,
    pub on_primary: Color32,
    pub primary_container: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
    pub error: Color32,
    pub success: Color32,
}

impl CaelestiaPalette {
    pub fn get_by_id(id: &str, seed: Color32) -> Self {
        match id.trim().to_lowercase().as_str() {
            "dynamic" => {
                let (h, s, _) = rgb_to_hsl(seed.r(), seed.g(), seed.b());
                let sat = s.clamp(0.28, 0.82);
                Self {
                    id: "dynamic",
                    name: "Dynamic Wallpaper",
                    is_light: false,
                    surface: hsl_color(h, (sat * 0.45).min(0.26), 0.085),
                    surface_lowest: hsl_color(h, (sat * 0.48).min(0.28), 0.055),
                    surface_low: hsl_color(h, (sat * 0.42).min(0.25), 0.115),
                    surface_container: hsl_color(h, (sat * 0.40).min(0.24), 0.145),
                    surface_high: hsl_color(h, (sat * 0.36).min(0.23), 0.185),
                    on_surface: hsl_color(h, 0.24, 0.91),
                    on_surface_variant: hsl_color(h, 0.18, 0.76),
                    outline_variant: hsl_color(h, 0.18, 0.30),
                    primary: hsl_color(h, sat.max(0.55), 0.78),
                    on_primary: hsl_color(h, 0.55, 0.18),
                    primary_container: hsl_color(h, (sat * 0.8).max(0.45), 0.30),
                    secondary: hsl_color((h + 28.0) % 360.0, (sat * 0.62).max(0.32), 0.78),
                    tertiary: hsl_color((h + 315.0) % 360.0, (sat * 0.72).max(0.42), 0.76),
                    error: hex_color("#ffb4ab"),
                    success: hex_color("#b5dcbe"),
                }
            }
            "catppuccin" => Self {
                id: "catppuccin",
                name: "Catppuccin Mocha",
                is_light: false,
                surface: hex_color("#181825"),
                surface_lowest: hex_color("#11111b"),
                surface_low: hex_color("#1e1e2e"),
                surface_container: hex_color("#24273a"),
                surface_high: hex_color("#313244"),
                on_surface: hex_color("#cdd6f4"),
                on_surface_variant: hex_color("#a6adc8"),
                outline_variant: hex_color("#45475a"),
                primary: hex_color("#cba6f7"),
                on_primary: hex_color("#1e1e2e"),
                primary_container: hex_color("#4c3575"),
                secondary: hex_color("#89b4fa"),
                tertiary: hex_color("#94e2d5"),
                error: hex_color("#f38ba8"),
                success: hex_color("#a6e3a1"),
            },
            "tokyonight" => Self {
                id: "tokyonight",
                name: "Tokyo Night",
                is_light: false,
                surface: hex_color("#16161e"),
                surface_lowest: hex_color("#101016"),
                surface_low: hex_color("#1a1b26"),
                surface_container: hex_color("#222436"),
                surface_high: hex_color("#292e42"),
                on_surface: hex_color("#c0caf5"),
                on_surface_variant: hex_color("#9aa5ce"),
                outline_variant: hex_color("#3b4261"),
                primary: hex_color("#7aa2f7"),
                on_primary: hex_color("#15161e"),
                primary_container: hex_color("#2b4275"),
                secondary: hex_color("#bb9af7"),
                tertiary: hex_color("#7dcfff"),
                error: hex_color("#f7768e"),
                success: hex_color("#9ece6a"),
            },
            "nord" => Self {
                id: "nord",
                name: "Nord Frost",
                is_light: false,
                surface: hex_color("#242933"),
                surface_lowest: hex_color("#1b1f27"),
                surface_low: hex_color("#2e3440"),
                surface_container: hex_color("#343b48"),
                surface_high: hex_color("#3b4252"),
                on_surface: hex_color("#eceff4"),
                on_surface_variant: hex_color("#d8dee9"),
                outline_variant: hex_color("#4c566a"),
                primary: hex_color("#88c0d0"),
                on_primary: hex_color("#1b1f27"),
                primary_container: hex_color("#355c69"),
                secondary: hex_color("#81a1c1"),
                tertiary: hex_color("#ebcb8b"),
                error: hex_color("#bf616a"),
                success: hex_color("#a3be8c"),
            },
            "gruvbox" => Self {
                id: "gruvbox",
                name: "Gruvbox Dark",
                is_light: false,
                surface: hex_color("#1d2021"),
                surface_lowest: hex_color("#141617"),
                surface_low: hex_color("#282828"),
                surface_container: hex_color("#32302f"),
                surface_high: hex_color("#3c3836"),
                on_surface: hex_color("#ebdbb2"),
                on_surface_variant: hex_color("#d5c4a1"),
                outline_variant: hex_color("#504945"),
                primary: hex_color("#fabd2f"),
                on_primary: hex_color("#1d2021"),
                primary_container: hex_color("#6b4c14"),
                secondary: hex_color("#fe8019"),
                tertiary: hex_color("#8ec07c"),
                error: hex_color("#fb4934"),
                success: hex_color("#b8bb26"),
            },
            "emerald" => Self {
                id: "emerald",
                name: "Emerald Forest",
                is_light: false,
                surface: hex_color("#0f1915"),
                surface_lowest: hex_color("#09110e"),
                surface_low: hex_color("#16231e"),
                surface_container: hex_color("#1c2c26"),
                surface_high: hex_color("#253831"),
                on_surface: hex_color("#e1f2ea"),
                on_surface_variant: hex_color("#b2cfc2"),
                outline_variant: hex_color("#324a41"),
                primary: hex_color("#7fe3b6"),
                on_primary: hex_color("#06291a"),
                primary_container: hex_color("#225941"),
                secondary: hex_color("#82d4dd"),
                tertiary: hex_color("#e8cb84"),
                error: hex_color("#ffb4ab"),
                success: hex_color("#9be09e"),
            },
            "light" => Self {
                id: "light",
                name: "Caelestia Light",
                is_light: true,
                surface: hex_color("#fff8f8"),
                surface_lowest: hex_color("#ffffff"),
                surface_low: hex_color("#fdf0f3"),
                surface_container: hex_color("#f7e8ec"),
                surface_high: hex_color("#f0dfe4"),
                on_surface: hex_color("#22191c"),
                on_surface_variant: hex_color("#534247"),
                outline_variant: hex_color("#d9c2c8"),
                primary: hex_color("#9d3b60"),
                on_primary: hex_color("#ffffff"),
                primary_container: hex_color("#ffd9e4"),
                secondary: hex_color("#755660"),
                tertiary: hex_color("#86532a"),
                error: hex_color("#ba1a1a"),
                success: hex_color("#2f6b41"),
            },
            _ => Self {
                id: "caelestia",
                name: "Caelestia Rose",
                is_light: false,
                surface: hex_color("#191114"),
                surface_lowest: hex_color("#130c0e"),
                surface_low: hex_color("#22191c"),
                surface_container: hex_color("#261d20"),
                surface_high: hex_color("#31282a"),
                on_surface: hex_color("#efdfe2"),
                on_surface_variant: hex_color("#d5c2c6"),
                outline_variant: hex_color("#514347"),
                primary: hex_color("#ffb0ca"),
                on_primary: hex_color("#541d34"),
                primary_container: hex_color("#6f334a"),
                secondary: hex_color("#e2bdc7"),
                tertiary: hex_color("#f0bc95"),
                error: hex_color("#ffb4ab"),
                success: hex_color("#b5ccba"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_shell_palettes_resolve_and_hsl_round_trips() {
        let seed = hex_color("#38bdf8");
        let (h, s, l) = rgb_to_hsl(seed.r(), seed.g(), seed.b());
        let rt = hsl_color(h, s, l);
        assert!((rt.r() as i32 - seed.r() as i32).abs() <= 2);
        assert!((rt.g() as i32 - seed.g() as i32).abs() <= 2);
        assert!((rt.b() as i32 - seed.b() as i32).abs() <= 2);

        for &(id, _) in AMBXST_PRESETS {
            let p = AmbxstPalette::resolve(id, seed, false, false);
            assert_eq!(p.id, id);
        }
        for &(id, _) in ML4W_SCHEMES {
            let p = Ml4wPalette::get_by_id(id, seed);
            assert_eq!(p.id, id);
        }
        for &(id, _) in CAELESTIA_SCHEMES {
            let p = CaelestiaPalette::get_by_id(id, seed);
            assert_eq!(p.id, id);
        }
    }
}
