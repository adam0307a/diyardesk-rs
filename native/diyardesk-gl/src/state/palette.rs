#[derive(Clone, Copy)]
pub struct ThemeParams {
    pub adaptive: bool,
    pub palette: usize,
    pub color_mode: usize, // 0 Auto, 1 Dark, 2 Light
    pub backdrop: usize,   // 0 Blobs, 1 Topo Waves, 2 Starlit
    pub layout: usize,     // 0 Impulse Split, 1 Right Sidebar, 2 Bento Center, 3 Minimal
    pub show_clock: bool,
    pub clock_style: usize, // 0 Cookie Hybrid, 1 DiyarDesk Glance Card
    pub show_media: bool,
    pub show_calendar: bool,
    pub show_tasks: bool,
    pub show_tools: bool,
    pub clock_24: bool,
    pub widget_scale: f32,
    pub card_opacity: f32,
    pub glass_blur: f32,
    pub corner_radius: f32,
    pub icon_style: usize, // 0 Soft Pill, 1 Outlined, 2 Glow Aura, 3 Off
    pub motion: f32,
    pub quality: usize,
    pub seed: u32,
}

impl Default for ThemeParams {
    fn default() -> Self {
        Self {
            adaptive: true,
            palette: 0,
            color_mode: 1,
            backdrop: 0,
            layout: 0,
            show_clock: true,
            clock_style: 0,
            show_media: true,
            show_calendar: true,
            show_tasks: true,
            show_tools: true,
            clock_24: true,
            widget_scale: 1.0,
            card_opacity: 0.78,
            glass_blur: 18.0,
            corner_radius: 26.0,
            icon_style: 0,
            motion: 1.0,
            quality: 1,
            seed: 0,
        }
    }
}

#[derive(Clone, Copy)]
pub struct PaletteColors {
    pub bg0: [f32; 3],
    pub bg1: [f32; 3],
    pub bg2: [f32; 3],
    pub blobs: [[f32; 3]; 4],
    pub surface: [f32; 3],
    pub on_surface: [f32; 3],
    pub muted: [f32; 3],
    pub outline: [f32; 4],
    pub outline_hi: [f32; 4],
    pub primary: [f32; 3],
    pub on_primary: [f32; 3],
    pub primary_cont: [f32; 4],
    pub secondary: [f32; 3],
    pub tertiary: [f32; 3],
    pub cradle: [f32; 4],
    pub cradle_stroke: [f32; 4],
    pub cookie_face: [f32; 3],
    pub cookie_digit: [f32; 4],
    pub cookie_hour: [f32; 3],
    pub cookie_min: [f32; 3],
    pub cookie_month: [f32; 3],
    pub cookie_day: [f32; 3],
    pub is_light: bool,
}

const fn rgb(hex: u32) -> [f32; 3] {
    [
        ((hex >> 16) & 0xFF) as f32 / 255.0,
        ((hex >> 8) & 0xFF) as f32 / 255.0,
        (hex & 0xFF) as f32 / 255.0,
    ]
}

const fn rgba(hex: u32, a: f32) -> [f32; 4] {
    let c = rgb(hex);
    [c[0], c[1], c[2], a]
}

// DiyarDesk Brand Accents (from deskland.svg): Oasis Turquoise, Golden Sun, Dune Terracotta, Twilight Sky
pub const DIYAR_BRAND_DARK: [[f32; 3]; 4] = [
    rgb(0x32C5B8),
    rgb(0xF5C97A),
    rgb(0xE08B49),
    rgb(0x5C9BD6),
];
pub const DIYAR_BRAND_LIGHT: [[f32; 3]; 4] = [
    rgb(0x148E84),
    rgb(0xC9862A),
    rgb(0xBE6228),
    rgb(0x255885),
];

pub fn resolve_palette(idx: usize, light: bool) -> PaletteColors {
    let (cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day) = match idx {
        1 => (rgb(0x1A4C3E), rgba(0x9EE0C6, 0.54), rgb(0xB3F0D5), rgb(0xECE2A8), rgb(0x46584B), rgb(0x2E3B36)),
        2 => (rgb(0x5C2A32), rgba(0xFFC0B2, 0.54), rgb(0xFFD0C2), rgb(0xF6D59C), rgb(0x634157), rgb(0x443238)),
        3 => (rgb(0x154463), rgba(0x94D2F5, 0.56), rgb(0xA8E0FF), rgb(0xE4C2EA), rgb(0x4B4464), rgb(0x313D48)),
        4 => (rgb(0x2B2F38), rgba(0xD7DEEC, 0.50), rgb(0xE2E6F0), rgb(0xD4C9E6), rgb(0x4B4E5A), rgb(0x3A3E47)),
        _ => (rgb(0x19456B), rgba(0x9BC8EE, 0.56), rgb(0xB4DCFF), rgb(0xE4C2EA), rgb(0x564765), rgb(0x383E48)),
    };

    if !light {
        match idx {
            1 => PaletteColors {
                bg0: rgb(0x0B1411), bg1: rgb(0x11211B), bg2: rgb(0x121D20),
                blobs: [rgb(0x2F8F6B), rgb(0x4BA38B), rgb(0x80A85B), rgb(0x226554)],
                surface: rgb(0x121C18), on_surface: rgb(0xE6F2EC), muted: rgb(0xA4BBB0),
                outline: rgba(0xA2E6C6, 0.19), outline_hi: rgba(0xA2E6C6, 0.36), primary: rgb(0x97E2BF), on_primary: rgb(0x083623),
                primary_cont: rgba(0x369E73, 0.36), secondary: rgb(0xA3D9C9), tertiary: rgb(0xD8D294),
                cradle: rgba(0x97E2BF, 0.15), cradle_stroke: rgba(0x97E2BF, 0.36),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: false,
            },
            2 => PaletteColors {
                bg0: rgb(0x181014), bg1: rgb(0x26161C), bg2: rgb(0x1E1624),
                blobs: [rgb(0xE06A5A), rgb(0xD98A4E), rgb(0xA94F86), rgb(0x9B404D)],
                surface: rgb(0x21161A), on_surface: rgb(0xF8EBE9), muted: rgb(0xC7AEB2),
                outline: rgba(0xFFC0AF, 0.19), outline_hi: rgba(0xFFC0AF, 0.36), primary: rgb(0xFFB5A0), on_primary: rgb(0x521B0F),
                primary_cont: rgba(0xDA6C52, 0.36), secondary: rgb(0xF6CF94), tertiary: rgb(0xE5A8D4),
                cradle: rgba(0xFFB5A0, 0.15), cradle_stroke: rgba(0xFFB5A0, 0.36),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: false,
            },
            3 => PaletteColors {
                bg0: rgb(0x09131C), bg1: rgb(0x0E2030), bg2: rgb(0x0C1B29),
                blobs: [rgb(0x2485C7), rgb(0x21A6A6), rgb(0x4664CC), rgb(0x186496)],
                surface: rgb(0x101B26), on_surface: rgb(0xE6F3FB), muted: rgb(0x9DB7CA),
                outline: rgba(0x96D7FF, 0.19), outline_hi: rgba(0x96D7FF, 0.36), primary: rgb(0x8CD6FF), on_primary: rgb(0x06334F),
                primary_cont: rgba(0x2A90D4, 0.36), secondary: rgb(0x7EE6DA), tertiary: rgb(0xB5C2FF),
                cradle: rgba(0x8CD6FF, 0.15), cradle_stroke: rgba(0x8CD6FF, 0.36),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: false,
            },
            4 => PaletteColors {
                bg0: rgb(0x0E0F12), bg1: rgb(0x17191F), bg2: rgb(0x121318),
                blobs: [rgb(0x525866), rgb(0x3D424E), rgb(0x697080), rgb(0x313640)],
                surface: rgb(0x181A1F), on_surface: rgb(0xF0F2F7), muted: rgb(0xA4AAB6),
                outline: rgba(0xDCE2EE, 0.18), outline_hi: rgba(0xDCE2EE, 0.34), primary: rgb(0xDCE0EA), on_primary: rgb(0x1A1D24),
                primary_cont: rgba(0xAFB6C6, 0.24), secondary: rgb(0xB8C0CF), tertiary: rgb(0xC9C4D4),
                cradle: rgba(0xDCE0EA, 0.13), cradle_stroke: rgba(0xDCE0EA, 0.32),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: false,
            },
            _ => PaletteColors {
                bg0: rgb(0x0E0D18), bg1: rgb(0x17142B), bg2: rgb(0x12192C),
                blobs: [rgb(0x6F52E6), rgb(0x3D8AD4), rgb(0xB85AA4), rgb(0x4D3BB8)],
                surface: rgb(0x171622), on_surface: rgb(0xEFEAF8), muted: rgb(0xB5AECB),
                outline: rgba(0xCDC0FF, 0.19), outline_hi: rgba(0xCDC0FF, 0.38), primary: rgb(0xC9B9FF), on_primary: rgb(0x241459),
                primary_cont: rgba(0x745ADA, 0.38), secondary: rgb(0x8FD5EB), tertiary: rgb(0xF2B6CC),
                cradle: rgba(0xC9B9FF, 0.16), cradle_stroke: rgba(0xC9B9FF, 0.38),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: false,
            },
        }
    } else {
        match idx {
            1 => PaletteColors {
                bg0: rgb(0xEEF7F2), bg1: rgb(0xE1F2E8), bg2: rgb(0xE6F1EE),
                blobs: [rgb(0x8FDCB8), rgb(0xA6D8C8), rgb(0xCDE29E), rgb(0x9ED9BE)],
                surface: rgb(0xF9FEFB), on_surface: rgb(0x14241C), muted: rgb(0x4E665A),
                outline: rgba(0x1F7454, 0.16), outline_hi: rgba(0x1F7454, 0.34), primary: rgb(0x1F7454), on_primary: rgb(0xFFFFFF),
                primary_cont: rgba(0x1F7454, 0.15), secondary: rgb(0x2D7068), tertiary: rgb(0x786E20),
                cradle: rgba(0x1F7454, 0.10), cradle_stroke: rgba(0x1F7454, 0.28),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: true,
            },
            2 => PaletteColors {
                bg0: rgb(0xFDF2EF), bg1: rgb(0xFAE8E3), bg2: rgb(0xF6EAF2),
                blobs: [rgb(0xFFB8A4), rgb(0xFCD49D), rgb(0xEAB4D7), rgb(0xF7A99B)],
                surface: rgb(0xFFFAF8), on_surface: rgb(0x281817), muted: rgb(0x6D5555),
                outline: rgba(0xB94832, 0.16), outline_hi: rgba(0xB94832, 0.34), primary: rgb(0xB94832), on_primary: rgb(0xFFFFFF),
                primary_cont: rgba(0xB94832, 0.15), secondary: rgb(0x96611B), tertiary: rgb(0x8F3F74),
                cradle: rgba(0xB94832, 0.10), cradle_stroke: rgba(0xB94832, 0.28),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: true,
            },
            3 => PaletteColors {
                bg0: rgb(0xEDF6FC), bg1: rgb(0xDFF0FA), bg2: rgb(0xE5F6F5),
                blobs: [rgb(0x8FD0F7), rgb(0x8CE0D8), rgb(0xB0C5FA), rgb(0x99D5F5)],
                surface: rgb(0xF8FDFF), on_surface: rgb(0x12222D), muted: rgb(0x4F6778),
                outline: rgba(0x0E699C, 0.16), outline_hi: rgba(0x0E699C, 0.34), primary: rgb(0x0E699C), on_primary: rgb(0xFFFFFF),
                primary_cont: rgba(0x0E699C, 0.15), secondary: rgb(0x0F7A72), tertiary: rgb(0x4955A8),
                cradle: rgba(0x0E699C, 0.10), cradle_stroke: rgba(0x0E699C, 0.28),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: true,
            },
            4 => PaletteColors {
                bg0: rgb(0xF3F4F7), bg1: rgb(0xE8EAEF), bg2: rgb(0xEFF0F3),
                blobs: [rgb(0xCFD4DF), rgb(0xBFC6D4), rgb(0xDADDE6), rgb(0xC5CBD8)],
                surface: rgb(0xFCFCFE), on_surface: rgb(0x181A20), muted: rgb(0x5D6270),
                outline: rgba(0x2C313D, 0.15), outline_hi: rgba(0x2C313D, 0.32), primary: rgb(0x2C313D), on_primary: rgb(0xFFFFFF),
                primary_cont: rgba(0x2C313D, 0.13), secondary: rgb(0x4B5364), tertiary: rgb(0x5A5666),
                cradle: rgba(0x2C313D, 0.09), cradle_stroke: rgba(0x2C313D, 0.25),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: true,
            },
            _ => PaletteColors {
                bg0: rgb(0xF3EFFD), bg1: rgb(0xE8E4FB), bg2: rgb(0xE2EEF9),
                blobs: [rgb(0xB8A5FF), rgb(0x9CD4F5), rgb(0xF3B7D4), rgb(0xCBBCFF)],
                surface: rgb(0xFCFAFF), on_surface: rgb(0x1D192B), muted: rgb(0x5C5570),
                outline: rgba(0x483880, 0.16), outline_hi: rgba(0x483880, 0.34), primary: rgb(0x5B42C4), on_primary: rgb(0xFFFFFF),
                primary_cont: rgba(0x5B42C4, 0.16), secondary: rgb(0x127692), tertiary: rgb(0xB2416D),
                cradle: rgba(0x5B42C4, 0.11), cradle_stroke: rgba(0x5B42C4, 0.30),
                cookie_face, cookie_digit, cookie_hour, cookie_min, cookie_month, cookie_day, is_light: true,
            },
        }
    }
}
