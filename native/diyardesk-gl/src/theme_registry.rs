use crate::ai_mascots::AiMascotsRenderer;
use crate::ascii_cat_knight::AsciiCatKnightRenderer;
use crate::ascii_lab::AsciiLabRenderer;
use crate::aurora::AuroraRenderer;
use crate::beach::BeachRenderer;
use crate::cat_shore::CatShoreRenderer;
use crate::claymorph::ClaymorphRenderer;
use crate::cosmic_eye::CosmicEyeRenderer;
use crate::desert::DesertRenderer;
use crate::eye_within_words::EyeWithinWordsRenderer;
use crate::gl::{GLuint, GlFns};
use crate::glade::GladeRenderer;
use crate::istanbul::IstanbulRenderer;
use crate::lavalamp::LavaLampRenderer;
use crate::lily::LilyRenderer;
use crate::liquidglass::LiquidGlassRenderer;
use crate::lull_focus::LullFocusRenderer;
use crate::meadow::MeadowRenderer;
use crate::neobrutalism::NeobrutalismRenderer;
use crate::neumorph::NeumorphRenderer;
use crate::papercut::PapercutRenderer;
use crate::persephone::PersephoneRenderer;
use crate::pocket::PocketRenderer;
use crate::polarnight::PolarNightRenderer;
use crate::quiet_snow::QuietSnowRenderer;
use crate::rift::RiftRenderer;
use crate::roach::RoachRenderer;
use crate::rosebrook::RosebrookRenderer;
use crate::software_world::SoftwareWorldRenderer;
use crate::solar_system::SolarSystemRenderer;
use crate::state::AppState;
use crate::strike::StrikeRenderer;
use crate::studio_glass::StudioGlassRenderer;
use crate::text::TextRenderer;
use crate::thinking_orbs::ThinkingOrbsRenderer;
use crate::turkish_flag::TurkishFlagRenderer;
use crate::voxelcraft::VoxelcraftRenderer;
use crate::winter::WinterRenderer;
use crate::zen_archipelago::ZenArchipelagoRenderer;
use std::collections::{HashMap, HashSet};

pub const NATIVE_GL_THEMES: &[&str] = &[
    "material-impulse-gl",
    "material-impulse",
    "liquidglass",
    "thinking-orbs",
    "solar-system",
    "studio-glass",
    "beach",
    "meadow",
    "desert",
    "rosebrook",
    "glade",
    "zen-archipelago",
    "aurora",
    "polarnight",
    "quietsnow",
    "winter",
    "neumorph",
    "claymorph",
    "neobrutalism",
    "voxelcraft",
    "papercut",
    "istanbul",
    "software-world",
    "rift",
    "strike",
    "pocket",
    "roach",
    "ai-mascots",
    "cat-shore",
    "persephone",
    "eye-within-words",
    "cosmic-eye",
    "ascii-clownfish",
    "ascii-jellyfish",
    "ascii-shark",
    "ascii-lotus",
    "ascii-cat-knight",
    "turkish-flag",
    "lull-focus",
    "lily",
    "lavalamp",
];

pub fn is_native_theme_id(theme_id: &str) -> bool {
    let clean = theme_id.trim();
    NATIVE_GL_THEMES
        .iter()
        .any(|t| t.eq_ignore_ascii_case(clean))
}

pub struct ThemeRenderCtx<'a> {
    pub gl: &'a GlFns,
    pub state: &'a mut AppState,
    pub text: &'a mut TextRenderer,
    pub prog_blit: GLuint,
}

pub trait ThemeRenderer {
    #[allow(dead_code)]
    fn id(&self) -> &'static str;
    unsafe fn render(&mut self, ctx: &mut ThemeRenderCtx<'_>);
    unsafe fn destroy(&mut self, gl: &GlFns);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub struct ThemeCapabilities {
    pub interactive_mouse: bool,
    pub interactive_keyboard: bool,
    pub uses_text_renderer: bool,
    pub audio_reactive: bool,
    pub icon_reactive: bool,
}

const CAP_STD_ICON: ThemeCapabilities = ThemeCapabilities {
    interactive_mouse: true,
    interactive_keyboard: false,
    uses_text_renderer: false,
    audio_reactive: false,
    icon_reactive: true,
};

const CAP_TEXT_ICON: ThemeCapabilities = ThemeCapabilities {
    interactive_mouse: true,
    interactive_keyboard: false,
    uses_text_renderer: true,
    audio_reactive: false,
    icon_reactive: true,
};

pub struct ThemeDescriptor {
    pub id: &'static str,
    pub aliases: &'static [&'static str],
    #[allow(dead_code)]
    pub capabilities: ThemeCapabilities,
    pub create: unsafe fn(&GlFns) -> Result<Box<dyn ThemeRenderer>, String>,
}

impl ThemeDescriptor {
    pub fn matches(&self, theme_id: &str) -> bool {
        let clean = theme_id.trim();
        if self.id.eq_ignore_ascii_case(clean) {
            return true;
        }
        self.aliases.iter().any(|a| a.eq_ignore_ascii_case(clean))
    }
}

macro_rules! define_std_theme {
    ($adapter:ident, $factory:ident, $ty:ty, $id:expr) => {
        struct $adapter($ty);
        impl ThemeRenderer for $adapter {
            fn id(&self) -> &'static str {
                $id
            }
            unsafe fn render(&mut self, ctx: &mut ThemeRenderCtx<'_>) {
                self.0.render(ctx.gl, ctx.state);
            }
            unsafe fn destroy(&mut self, gl: &GlFns) {
                self.0.destroy(gl);
            }
        }
        unsafe fn $factory(gl: &GlFns) -> Result<Box<dyn ThemeRenderer>, String> {
            Ok(Box::new($adapter(<$ty>::new(gl)?)))
        }
    };
}

macro_rules! define_text_theme {
    ($adapter:ident, $factory:ident, $ty:ty, $id:expr) => {
        struct $adapter($ty);
        impl ThemeRenderer for $adapter {
            fn id(&self) -> &'static str {
                $id
            }
            unsafe fn render(&mut self, ctx: &mut ThemeRenderCtx<'_>) {
                self.0.render(ctx.gl, ctx.state, ctx.text);
            }
            unsafe fn destroy(&mut self, gl: &GlFns) {
                self.0.destroy(gl);
            }
        }
        unsafe fn $factory(gl: &GlFns) -> Result<Box<dyn ThemeRenderer>, String> {
            Ok(Box::new($adapter(<$ty>::new(gl)?)))
        }
    };
}

macro_rules! define_blit_theme {
    ($adapter:ident, $factory:ident, $ty:ty, $id:expr) => {
        struct $adapter($ty);
        impl ThemeRenderer for $adapter {
            fn id(&self) -> &'static str {
                $id
            }
            unsafe fn render(&mut self, ctx: &mut ThemeRenderCtx<'_>) {
                self.0.render(ctx.gl, ctx.state, ctx.prog_blit);
            }
            unsafe fn destroy(&mut self, gl: &GlFns) {
                self.0.destroy(gl);
            }
        }
        unsafe fn $factory(gl: &GlFns) -> Result<Box<dyn ThemeRenderer>, String> {
            Ok(Box::new($adapter(<$ty>::new(gl)?)))
        }
    };
}

define_std_theme!(VoxelcraftAdapter, create_voxelcraft, VoxelcraftRenderer, "voxelcraft");
define_std_theme!(DesertAdapter, create_desert, DesertRenderer, "desert");
define_std_theme!(PapercutAdapter, create_papercut, PapercutRenderer, "papercut");
define_std_theme!(ClaymorphAdapter, create_claymorph, ClaymorphRenderer, "claymorph");
define_std_theme!(NeobrutalismAdapter, create_neobrutalism, NeobrutalismRenderer, "neobrutalism");
define_std_theme!(LiquidGlassAdapter, create_liquidglass, LiquidGlassRenderer, "liquidglass");
define_std_theme!(ZenArchipelagoAdapter, create_zen_archipelago, ZenArchipelagoRenderer, "zen-archipelago");
define_std_theme!(MeadowAdapter, create_meadow, MeadowRenderer, "meadow");
define_std_theme!(BeachAdapter, create_beach, BeachRenderer, "beach");
define_std_theme!(AuroraAdapter, create_aurora, AuroraRenderer, "aurora");
define_std_theme!(GladeAdapter, create_glade, GladeRenderer, "glade");
define_std_theme!(RiftAdapter, create_rift, RiftRenderer, "rift");
define_std_theme!(StrikeAdapter, create_strike, StrikeRenderer, "strike");
define_std_theme!(PocketAdapter, create_pocket, PocketRenderer, "pocket");
define_std_theme!(RoachAdapter, create_roach, RoachRenderer, "roach");
define_std_theme!(PolarNightAdapter, create_polarnight, PolarNightRenderer, "polarnight");
define_std_theme!(RosebrookAdapter, create_rosebrook, RosebrookRenderer, "rosebrook");
define_std_theme!(IstanbulAdapter, create_istanbul, IstanbulRenderer, "istanbul");
define_std_theme!(SolarSystemAdapter, create_solar_system, SolarSystemRenderer, "solar-system");
define_std_theme!(ThinkingOrbsAdapter, create_thinking_orbs, ThinkingOrbsRenderer, "thinking-orbs");
define_std_theme!(EyeWithinWordsAdapter, create_eye_within_words, EyeWithinWordsRenderer, "eye-within-words");
define_std_theme!(CosmicEyeAdapter, create_cosmic_eye, CosmicEyeRenderer, "cosmic-eye");
define_std_theme!(AsciiLabAdapter, create_ascii_lab, AsciiLabRenderer, "ascii-lab");
define_std_theme!(AsciiCatKnightAdapter, create_ascii_cat_knight, AsciiCatKnightRenderer, "ascii-cat-knight");
define_std_theme!(TurkishFlagAdapter, create_turkish_flag, TurkishFlagRenderer, "turkish-flag");
define_std_theme!(LilyAdapter, create_lily, LilyRenderer, "lily");
define_std_theme!(LavaLampAdapter, create_lavalamp, LavaLampRenderer, "lavalamp");

define_text_theme!(StudioGlassAdapter, create_studio_glass, StudioGlassRenderer, "studio-glass");
define_text_theme!(AiMascotsAdapter, create_ai_mascots, AiMascotsRenderer, "ai-mascots");
define_text_theme!(CatShoreAdapter, create_cat_shore, CatShoreRenderer, "cat-shore");
define_text_theme!(PersephoneAdapter, create_persephone, PersephoneRenderer, "persephone");
define_text_theme!(LullFocusAdapter, create_lull_focus, LullFocusRenderer, "lull-focus");

define_blit_theme!(QuietSnowAdapter, create_quiet_snow, QuietSnowRenderer, "quietsnow");
define_blit_theme!(SoftwareWorldAdapter, create_software_world, SoftwareWorldRenderer, "software-world");
define_blit_theme!(NeumorphAdapter, create_neumorph, NeumorphRenderer, "neumorph");
define_blit_theme!(WinterAdapter, create_winter, WinterRenderer, "winter");

pub struct ThemeRegistry {
    descriptors: Vec<ThemeDescriptor>,
    active: HashMap<&'static str, Box<dyn ThemeRenderer>>,
    failed: HashSet<&'static str>,
}

impl ThemeRegistry {
    pub fn new() -> Self {
        Self {
            descriptors: Vec::new(),
            active: HashMap::new(),
            failed: HashSet::new(),
        }
    }

    pub fn with_builtins() -> Self {
        let mut reg = Self::new();
        let mut add = |id: &'static str,
                       aliases: &'static [&'static str],
                       capabilities: ThemeCapabilities,
                       create: unsafe fn(&GlFns) -> Result<Box<dyn ThemeRenderer>, String>| {
            reg.register(ThemeDescriptor {
                id,
                aliases,
                capabilities,
                create,
            });
        };

        add("voxelcraft", &[], CAP_STD_ICON, create_voxelcraft);
        add("desert", &[], CAP_STD_ICON, create_desert);
        add("papercut", &[], CAP_STD_ICON, create_papercut);
        add("claymorph", &[], CAP_STD_ICON, create_claymorph);
        add("neobrutalism", &[], CAP_STD_ICON, create_neobrutalism);
        add("liquidglass", &[], CAP_STD_ICON, create_liquidglass);
        add("zen-archipelago", &[], CAP_STD_ICON, create_zen_archipelago);
        add("meadow", &[], CAP_STD_ICON, create_meadow);
        add("beach", &[], CAP_STD_ICON, create_beach);
        add("aurora", &[], CAP_STD_ICON, create_aurora);
        add("glade", &[], CAP_STD_ICON, create_glade);
        add("rift", &[], CAP_STD_ICON, create_rift);
        add("strike", &[], CAP_STD_ICON, create_strike);
        add("pocket", &[], CAP_STD_ICON, create_pocket);
        add("roach", &[], CAP_STD_ICON, create_roach);
        add("polarnight", &[], CAP_STD_ICON, create_polarnight);
        add("rosebrook", &[], CAP_STD_ICON, create_rosebrook);
        add("istanbul", &[], CAP_STD_ICON, create_istanbul);
        add("solar-system", &[], CAP_STD_ICON, create_solar_system);
        add("thinking-orbs", &[], CAP_STD_ICON, create_thinking_orbs);
        add("eye-within-words", &[], CAP_STD_ICON, create_eye_within_words);
        add("cosmic-eye", &[], CAP_STD_ICON, create_cosmic_eye);
        add(
            "ascii-lab",
            &[
                "ascii-clownfish",
                "ascii-jellyfish",
                "ascii-shark",
                "ascii-lotus",
            ],
            CAP_STD_ICON,
            create_ascii_lab,
        );
        add("ascii-cat-knight", &[], CAP_STD_ICON, create_ascii_cat_knight);
        add("turkish-flag", &[], CAP_STD_ICON, create_turkish_flag);
        add("lily", &[], CAP_STD_ICON, create_lily);
        add("lavalamp", &[], CAP_STD_ICON, create_lavalamp);

        add("studio-glass", &[], CAP_TEXT_ICON, create_studio_glass);
        add("ai-mascots", &[], CAP_TEXT_ICON, create_ai_mascots);
        add("cat-shore", &[], CAP_TEXT_ICON, create_cat_shore);
        add("persephone", &[], CAP_TEXT_ICON, create_persephone);
        add(
            "lull-focus",
            &[],
            ThemeCapabilities {
                interactive_mouse: true,
                interactive_keyboard: true,
                uses_text_renderer: true,
                audio_reactive: true,
                icon_reactive: true,
            },
            create_lull_focus,
        );

        add("quietsnow", &[], CAP_STD_ICON, create_quiet_snow);
        add("software-world", &[], CAP_STD_ICON, create_software_world);
        add("neumorph", &[], CAP_STD_ICON, create_neumorph);
        add("winter", &[], CAP_STD_ICON, create_winter);
        reg
    }

    pub fn register(&mut self, desc: ThemeDescriptor) {
        self.descriptors.push(desc);
    }

    pub fn find(&self, theme_id: &str) -> Option<&ThemeDescriptor> {
        self.descriptors.iter().find(|d| d.matches(theme_id))
    }

    pub fn canonical_id(&self, theme_id: &str) -> Option<&'static str> {
        self.find(theme_id).map(|d| d.id)
    }

    #[allow(dead_code)]
    pub fn capabilities_for(&self, theme_id: &str) -> Option<ThemeCapabilities> {
        self.find(theme_id).map(|d| d.capabilities)
    }

    #[allow(dead_code)]
    pub fn descriptor_count(&self) -> usize {
        self.descriptors.len()
    }

    pub fn loaded_count(&self) -> usize {
        self.active.len()
    }

    #[allow(dead_code)]
    pub fn is_loaded(&self, theme_id: &str) -> bool {
        let Some(canon) = self.canonical_id(theme_id) else {
            return false;
        };
        self.active.contains_key(canon)
    }

    fn ensure_loaded_with<F>(&mut self, theme_id: &str, loader: F) -> Option<&mut Box<dyn ThemeRenderer>>
    where
        F: FnOnce(unsafe fn(&GlFns) -> Result<Box<dyn ThemeRenderer>, String>) -> Result<Box<dyn ThemeRenderer>, String>,
    {
        let Some((canon_id, factory)) = self.find(theme_id).map(|d| (d.id, d.create)) else {
            return None;
        };
        if !self.active.contains_key(canon_id) {
            if self.failed.contains(canon_id) {
                return None;
            }
            match loader(factory) {
                Ok(renderer) => {
                    self.active.insert(canon_id, renderer);
                }
                Err(err) => {
                    eprintln!("DiyarDeskGl: {canon_id} init failed: {err}");
                    self.failed.insert(canon_id);
                    return None;
                }
            }
        }
        self.active.get_mut(canon_id)
    }

    pub unsafe fn try_render(&mut self, theme_id: &str, ctx: &mut ThemeRenderCtx<'_>) -> bool {
        let gl = ctx.gl;
        let Some(renderer) = self.ensure_loaded_with(theme_id, |factory| factory(gl)) else {
            return false;
        };
        renderer.render(ctx);
        true
    }

    fn evict_except_with<F>(&mut self, keep_theme_id: &str, mut on_evict: F)
    where
        F: FnMut(Box<dyn ThemeRenderer>),
    {
        let keep_canon = self.canonical_id(keep_theme_id);
        let to_remove: Vec<&'static str> = self
            .active
            .keys()
            .copied()
            .filter(|id| Some(*id) != keep_canon)
            .collect();
        for id in to_remove {
            if let Some(renderer) = self.active.remove(id) {
                on_evict(renderer);
            }
        }
    }

    pub unsafe fn evict_except(&mut self, gl: &GlFns, keep_theme_id: &str) {
        self.evict_except_with(keep_theme_id, |mut renderer| renderer.destroy(gl));
    }

    pub unsafe fn destroy_all(&mut self, gl: &GlFns) {
        let keys: Vec<&'static str> = self.active.keys().copied().collect();
        for id in keys {
            if let Some(mut renderer) = self.active.remove(id) {
                renderer.destroy(gl);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static MOCK_CREATES: AtomicUsize = AtomicUsize::new(0);
    static MOCK_RENDERS: AtomicUsize = AtomicUsize::new(0);
    static MOCK_DESTROYS: AtomicUsize = AtomicUsize::new(0);
    static FAIL_ATTEMPTS: AtomicUsize = AtomicUsize::new(0);

    struct MockRenderer;
    impl ThemeRenderer for MockRenderer {
        fn id(&self) -> &'static str {
            "mock-ok"
        }
        unsafe fn render(&mut self, _ctx: &mut ThemeRenderCtx<'_>) {
            MOCK_RENDERS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe fn destroy(&mut self, _gl: &GlFns) {
            MOCK_DESTROYS.fetch_add(1, Ordering::Relaxed);
        }
    }
    impl Drop for MockRenderer {
        fn drop(&mut self) {
            MOCK_DESTROYS.fetch_add(1, Ordering::Relaxed);
        }
    }

    unsafe fn mock_create_ok(_gl: &GlFns) -> Result<Box<dyn ThemeRenderer>, String> {
        MOCK_CREATES.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(MockRenderer))
    }

    unsafe fn mock_create_fail(_gl: &GlFns) -> Result<Box<dyn ThemeRenderer>, String> {
        FAIL_ATTEMPTS.fetch_add(1, Ordering::Relaxed);
        Err("simulated init error".to_string())
    }

    #[test]
    fn every_native_gl_theme_is_registered_or_impulse() {
        let reg = ThemeRegistry::with_builtins();
        assert_eq!(reg.descriptor_count(), 36);
        assert_eq!(NATIVE_GL_THEMES.len(), 41);

        let mut seen = HashSet::new();
        for desc in &reg.descriptors {
            assert!(seen.insert(desc.id.to_ascii_lowercase()), "duplicate descriptor id: {}", desc.id);
            for &alias in desc.aliases {
                assert!(seen.insert(alias.to_ascii_lowercase()), "duplicate alias: {alias}");
            }
        }

        for &tid in NATIVE_GL_THEMES {
            assert!(is_native_theme_id(tid));
            if tid == "material-impulse" || tid == "material-impulse-gl" {
                assert!(reg.find(tid).is_none());
            } else {
                assert!(
                    reg.find(tid).is_some(),
                    "missing ThemeRegistry entry for built-in theme: {tid}"
                );
            }
        }
    }

    #[test]
    fn builtins_lookup_handles_canonical_aliases_and_case() {
        let reg = ThemeRegistry::with_builtins();
        assert_eq!(reg.canonical_id("cosmic-eye"), Some("cosmic-eye"));
        assert_eq!(reg.canonical_id("ASCII-CLOWNFISH"), Some("ascii-lab"));
        assert_eq!(reg.canonical_id("ascii-jellyfish"), Some("ascii-lab"));
        assert_eq!(reg.canonical_id("ascii-shark"), Some("ascii-lab"));
        assert_eq!(reg.canonical_id("ascii-lotus"), Some("ascii-lab"));
        assert_eq!(reg.canonical_id("turkish-flag"), Some("turkish-flag"));
        assert_eq!(reg.canonical_id("papercut"), Some("papercut"));
        assert_eq!(reg.canonical_id("unknown-theme"), None);

        let lull = reg.capabilities_for("lull-focus").expect("lull-focus registered");
        assert!(lull.uses_text_renderer);
        assert!(lull.interactive_keyboard);
    }

    #[test]
    fn registry_lifecycle_lazy_inits_evicts_and_records_failures() {
        MOCK_CREATES.store(0, Ordering::Relaxed);
        MOCK_RENDERS.store(0, Ordering::Relaxed);
        MOCK_DESTROYS.store(0, Ordering::Relaxed);
        FAIL_ATTEMPTS.store(0, Ordering::Relaxed);

        let mut reg = ThemeRegistry::new();
        reg.register(ThemeDescriptor {
            id: "mock-ok",
            aliases: &["mock-alias"],
            capabilities: ThemeCapabilities {
                interactive_mouse: true,
                interactive_keyboard: false,
                uses_text_renderer: false,
                audio_reactive: false,
                icon_reactive: false,
            },
            create: mock_create_ok,
        });
        reg.register(ThemeDescriptor {
            id: "mock-fail",
            aliases: &[],
            capabilities: ThemeCapabilities {
                interactive_mouse: false,
                interactive_keyboard: false,
                uses_text_renderer: false,
                audio_reactive: false,
                icon_reactive: false,
            },
            create: mock_create_fail,
        });

        let r1 = reg
            .ensure_loaded_with("mock-ok", |f| {
                let _ = f;
                MOCK_CREATES.fetch_add(1, Ordering::Relaxed);
                Ok(Box::new(MockRenderer))
            })
            .expect("mock-ok loaded");
        assert_eq!(r1.id(), "mock-ok");
        MOCK_RENDERS.fetch_add(1, Ordering::Relaxed);

        let r2 = reg
            .ensure_loaded_with("mock-alias", |_f| {
                MOCK_CREATES.fetch_add(1, Ordering::Relaxed);
                Ok(Box::new(MockRenderer))
            })
            .expect("mock-alias reused");
        assert_eq!(r2.id(), "mock-ok");
        MOCK_RENDERS.fetch_add(1, Ordering::Relaxed);

        assert_eq!(MOCK_CREATES.load(Ordering::Relaxed), 1);
        assert_eq!(MOCK_RENDERS.load(Ordering::Relaxed), 2);
        assert_eq!(reg.loaded_count(), 1);
        assert!(reg.is_loaded("mock-alias"));

        reg.evict_except_with("mock-alias", drop);
        assert_eq!(reg.loaded_count(), 1);
        assert_eq!(MOCK_DESTROYS.load(Ordering::Relaxed), 0);

        reg.evict_except_with("other-theme", drop);
        assert_eq!(reg.loaded_count(), 0);
        assert_eq!(MOCK_DESTROYS.load(Ordering::Relaxed), 1);

        assert!(reg
            .ensure_loaded_with("mock-fail", |_| {
                FAIL_ATTEMPTS.fetch_add(1, Ordering::Relaxed);
                Err("simulated init error".to_string())
            })
            .is_none());
        assert!(reg
            .ensure_loaded_with("mock-fail", |_| {
                FAIL_ATTEMPTS.fetch_add(1, Ordering::Relaxed);
                Err("simulated init error".to_string())
            })
            .is_none());
        assert_eq!(FAIL_ATTEMPTS.load(Ordering::Relaxed), 1);

        let _ = (mock_create_ok, mock_create_fail);
    }
}
