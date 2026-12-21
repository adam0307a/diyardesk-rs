mod interaction;
mod palette;
mod persist;
mod tools;
mod types;

pub use palette::{resolve_palette, PaletteColors, ThemeParams, DIYAR_BRAND_DARK, DIYAR_BRAND_LIGHT};
pub use persist::{CalEvent, TaskItem};
pub use types::{DragInfo, MediaInfo, Rect, TextField, WidgetId};

use persist::{
    load_persisted_from, sanitize_persisted, save_persisted_to, state_save_path, PersistedImpulse,
    PERSIST_SCHEMA_VERSION, SAVE_DEBOUNCE,
};
use tools::{decode_data_url_image, simple_hash};
use crate::ai_mascots::{AiMascotsParams, AiMascotsState};
use crate::ascii_cat_knight::{AsciiCatKnightParams, AsciiCatKnightState};
use crate::ascii_lab::clownfish::AsciiClownfishState;
use crate::ascii_lab::jellyfish::AsciiJellyfishState;
use crate::ascii_lab::lotus::AsciiLotusState;
use crate::ascii_lab::shark::AsciiSharkState;
use crate::ascii_lab::AsciiLabParams;
use crate::audio_reactive::AudioReactiveState;
use crate::aurora::{AuroraParams, AuroraState};
use crate::beach::{BeachParams, BeachState};
use crate::cat_shore::{CatShoreParams, CatShoreState};
use crate::claymorph::{ClaymorphParams, ClaymorphState};
use crate::cosmic_eye::{CosmicEyeParams, CosmicEyeState};
use crate::custom_glsl::CustomGlSpec;
use crate::desert::{DesertParams, DesertState};
use crate::eye_within_words::{EyeWithinWordsParams, EyeWithinWordsState};
use crate::glade::{GladeParams, GladeState};
use crate::istanbul::{IstanbulParams, IstanbulState};
use crate::lavalamp::{LavaLampParams, LavaLampState};
use crate::lily::{LilyParams, LilyState};
use crate::liquidglass::{LgParams, LiquidGlassState};
use crate::lull_focus::{LullFocusParams, LullFocusState};
use crate::zen_archipelago::{ZenArchipelagoParams, ZenArchipelagoState};
use crate::meadow::{MeadowParams, MeadowState};
use crate::neobrutalism::{NbParams, NeobrutalismState};
use crate::neumorph::{NeumorphParams, NeumorphState};
use crate::papercut::{PapercutParams, PapercutState};
use crate::persephone::{PersephoneParams, PersephoneState};
use crate::pocket::{PocketParams, PocketState};
use crate::polarnight::{PolarNightParams, PolarNightState};
use crate::quiet_snow::{QuietSnowParams, QuietSnowState, WindowInput};
use crate::rift::{RiftParams, RiftState};
use crate::roach::{RoachParams, RoachState};
use crate::rosebrook::{RosebrookParams, RosebrookState};
use crate::software_world::{SoftwareWorldParams, SoftwareWorldState};
use crate::solar_system::{SolarSystemParams, SolarSystemState};
use crate::strike::{StrikeParams, StrikeState};
use crate::studio_glass::StudioGlassState;
use crate::thinking_orbs::{ThinkingOrbsParams, ThinkingOrbsState};
use crate::transition::{TransitionConfig, TransitionKind};
use crate::turkish_flag::{TurkishFlagParams, TurkishFlagState};
use crate::voxelcraft::{VoxelcraftParams, VoxelcraftState};
use crate::winter::{WinterParams, WinterState};
use crate::themes::common::str_index;
use jiff::Zoned;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Instant;

pub struct AppState {
    pub theme_id: String,
    pub raw_params: HashMap<String, Value>,
    pub width_px: i32,
    pub height_px: i32,
    pub dpi_scale: f32,
    pub paused: bool,
    pub low_mode: bool,
    pub params: ThemeParams,
    pub icons: Vec<Rect>,
    pub icon_names: Vec<String>,
    pub icon_islands: bool,
    pub icon_islands_gap: f32,
    pub icons_vis: bool,
    pub effective_icons: Vec<Rect>,
    pub effective_icon_names: Vec<String>,
    pub audio: AudioReactiveState,
    pub pointer_x: f32,
    pub pointer_y: f32,
    pub pointer_active: bool,
    pub env_hour: f32,
    pub env_season: Option<u8>,
    pub env_solar_sync: bool,
    pub cpu: f32,
    pub mem: f32,
    pub battery: f32,
    pub media: MediaInfo,
    // Calendar state
    pub view_year: i32,
    pub view_month: u32,
    pub selected_day: u32,
    pub events: Vec<CalEvent>,
    pub ev_form_open: bool,
    pub ev_time_input: String,
    pub ev_title_input: String,
    // Tasks state
    pub tasks: Vec<TaskItem>,
    pub task_filter: usize, // 0 All, 1 Open, 2 Done
    pub task_input: String,
    // Tools state (3 tabs: 0=Komut, 1=Notlar, 2=Odak)
    pub tools_tab: usize,
    pub cmd_input: String,
    pub cmd_result: String,
    pub cmd_has_apply: bool,
    pub note_text: String,
    pub pomo_running: bool,
    pub pomo_break: bool,
    pub pomo_left_sec: f32,
    // Focus & animation
    pub active_field: TextField,
    pub caret_blink: f32,
    pub clock_hover_alpha: f32,
    // Widget rects (CSS px) & custom user drag positions
    pub rect_clock: Rect,
    pub rect_media: Rect,
    pub rect_cal: Rect,
    pub rect_tasks: Rect,
    pub rect_tools: Rect,
    pub custom_pos: [Option<(f32, f32)>; 5],
    pub drag: Option<DragInfo>,
    pub seeking_media: bool,
    // Interactive sub-rects updated every render
    pub hit_clock_toggle: Rect,
    pub hit_clock_reset: Rect,
    pub hit_media_play: Rect,
    pub hit_media_prev: Rect,
    pub hit_media_next: Rect,
    pub hit_media_wave: Rect,
    pub hit_cal_prev: Rect,
    pub hit_cal_next: Rect,
    pub hit_cal_add_toggle: Rect,
    pub hit_cal_ev_time: Rect,
    pub hit_cal_ev_title: Rect,
    pub hit_cal_ev_submit: Rect,
    pub hit_cal_days: Vec<(u32, Rect)>,
    pub hit_cal_ev_dels: Vec<(usize, Rect)>,
    pub hit_task_tabs: [Rect; 3],
    pub hit_task_toggles: Vec<(usize, Rect)>,
    pub hit_task_stars: Vec<(usize, Rect)>,
    pub hit_task_dels: Vec<(usize, Rect)>,
    pub hit_task_input: Rect,
    pub hit_task_submit: Rect,
    pub hit_tool_tabs: [Rect; 3],
    pub hit_cmd_input: Rect,
    pub hit_cmd_apply: Rect,
    pub hit_cmd_hints: [Rect; 4],
    pub hit_note_area: Rect,
    pub hit_note_to_task: Rect,
    pub hit_pomo_toggle: Rect,
    pub hit_pomo_reset: Rect,
    pub hit_pomo_mode: Rect,
    pub studio: StudioGlassState,
    pub quiet_snow: QuietSnowState,
    pub papercut: PapercutState,
    pub voxelcraft: VoxelcraftState,
    pub desert: DesertState,
    pub claymorph: ClaymorphState,
    pub neobrutalism: NeobrutalismState,
    pub software_world: SoftwareWorldState,
    pub meadow: MeadowState,
    pub beach: BeachState,
    pub aurora: AuroraState,
    pub glade: GladeState,
    pub liquidglass: LiquidGlassState,
    pub zen_archipelago: ZenArchipelagoState,
    pub rift: RiftState,
    pub strike: StrikeState,
    pub pocket: PocketState,
    pub roach: RoachState,
    pub rosebrook: RosebrookState,
    pub polarnight: PolarNightState,
    pub winter: WinterState,
    pub neumorph: NeumorphState,
    pub istanbul: IstanbulState,
    pub solar_system: SolarSystemState,
    pub thinking_orbs: ThinkingOrbsState,
    pub ai_mascots: AiMascotsState,
    pub cat_shore: CatShoreState,
    pub persephone: PersephoneState,
    pub eye_within_words: EyeWithinWordsState,
    pub cosmic_eye: CosmicEyeState,
    pub ascii_clownfish: AsciiClownfishState,
    pub ascii_jellyfish: AsciiJellyfishState,
    pub ascii_shark: AsciiSharkState,
    pub ascii_lotus: AsciiLotusState,
    pub ascii_cat_knight: AsciiCatKnightState,
    pub turkish_flag: TurkishFlagState,
    pub lull_focus: LullFocusState,
    pub lily: LilyState,
    pub lavalamp: LavaLampState,
    /// When true (headless/snapshot/tests), heavy CPU-baked themes block until
    /// their baked layers are ready on the first frame; interactive hosts leave
    /// this false so baking runs asynchronously off the UI/render thread.
    pub sync_bake: bool,
    pub custom_gl: CustomGlSpec,
    pub custom_plugin_inbox: VecDeque<String>,
    pub plugin_frame: Option<std::sync::Arc<crate::custom_plugin::PluginFrameSlot>>,
    pub windows: Vec<WindowInput>,
    pub outbox: VecDeque<String>,
    pub last_ui_rects_sig: String,
    pub sim_time: f32,
    pub fps_smooth: f32,
    pub transition_cfg: TransitionConfig,
    pub transition_pending: bool,
    pub transition_active: bool,
    pub transition_seq: u64,
    pub last_dt: f32,
    pub prev_theme_id: String,
    pub prev_raw_params: HashMap<String, Value>,
    pub prev_custom_gl: Option<CustomGlSpec>,
    save_due: Option<Instant>,
}

impl Drop for AppState {
    fn drop(&mut self) {
        if self.save_due.take().is_some() {
            self.save_persisted();
        }
    }
}

impl AppState {
    pub fn new(w: i32, h: i32, dpi: f32) -> Self {
        let now = Zoned::now();
        let y = now.year() as i32;
        let m = now.month() as u32;
        let d = now.day() as u32;

        let mut events = vec![
            CalEvent { day: d, month: m, year: y, time: "10:30".into(), title: "Tasarım & Sprint Kontrolü".into(), color_idx: 0 },
            CalEvent { day: d, month: m, year: y, time: "13:00".into(), title: "Öğle Yürüyüşü".into(), color_idx: 1 },
            CalEvent { day: d, month: m, year: y, time: "16:30".into(), title: "DiyarDesk Sürüm Planı".into(), color_idx: 2 },
        ];
        let mut tasks = vec![
            TaskItem { text: "Takvim .ics dosyasını içeri aktar".into(), done: false, star: true },
            TaskItem { text: "Masaüstü widget düzenini özelleştir".into(), done: false, star: false },
            TaskItem { text: "25 dk odak oturumunu tamamla".into(), done: true, star: false },
        ];
        let mut note_text = String::new();
        let mut custom_pos = [None; 5];

        if let Some(path) = state_save_path() {
            if let Some(saved) = load_persisted_from(&path) {
                events = saved.events;
                tasks = saved.tasks;
                note_text = saved.note;
                custom_pos = saved.custom_pos;
            }
        }

        let mut st = Self {
            theme_id: "material-impulse-gl".into(),
            raw_params: HashMap::new(),
            width_px: crate::validate_dimensions(w, h)
                .map(|(uw, _)| (uw as i32).max(crate::MIN_DIM_PX))
                .unwrap_or_else(|_| w.clamp(crate::MIN_DIM_PX, 8000)),
            height_px: crate::validate_dimensions(w, h)
                .map(|(_, uh)| (uh as i32).max(crate::MIN_DIM_PX))
                .unwrap_or_else(|_| h.clamp(crate::MIN_DIM_PX, 8000)),
            dpi_scale: crate::sanitize_dpi_scale(dpi),
            paused: false,
            low_mode: false,
            params: ThemeParams::default(),
            icons: Vec::new(),
            icon_names: Vec::new(),
            icon_islands: false,
            icon_islands_gap: 36.0,
            icons_vis: false,
            effective_icons: Vec::new(),
            effective_icon_names: Vec::new(),
            audio: AudioReactiveState::default(),
            pointer_x: -999.0,
            pointer_y: -999.0,
            pointer_active: false,
            env_hour: now.hour() as f32 + now.minute() as f32 / 60.0,
            env_season: None,
            env_solar_sync: false,
            cpu: 12.0,
            mem: 38.0,
            battery: 88.0,
            media: MediaInfo::default(),
            view_year: y,
            view_month: m,
            selected_day: d,
            events,
            ev_form_open: false,
            ev_time_input: "14:00".into(),
            ev_title_input: String::new(),
            tasks,
            task_filter: 0,
            task_input: String::new(),
            tools_tab: 0,
            cmd_input: String::new(),
            cmd_result: String::new(),
            cmd_has_apply: false,
            note_text,
            pomo_running: false,
            pomo_break: false,
            pomo_left_sec: 25.0 * 60.0,
            active_field: TextField::None,
            caret_blink: 0.0,
            clock_hover_alpha: 0.0,
            rect_clock: Rect::default(),
            rect_media: Rect::default(),
            rect_cal: Rect::default(),
            rect_tasks: Rect::default(),
            rect_tools: Rect::default(),
            custom_pos,
            drag: None,
            seeking_media: false,
            hit_clock_toggle: Rect::default(),
            hit_clock_reset: Rect::default(),
            hit_media_play: Rect::default(),
            hit_media_prev: Rect::default(),
            hit_media_next: Rect::default(),
            hit_media_wave: Rect::default(),
            hit_cal_prev: Rect::default(),
            hit_cal_next: Rect::default(),
            hit_cal_add_toggle: Rect::default(),
            hit_cal_ev_time: Rect::default(),
            hit_cal_ev_title: Rect::default(),
            hit_cal_ev_submit: Rect::default(),
            hit_cal_days: Vec::new(),
            hit_cal_ev_dels: Vec::new(),
            hit_task_tabs: [Rect::default(); 3],
            hit_task_toggles: Vec::new(),
            hit_task_stars: Vec::new(),
            hit_task_dels: Vec::new(),
            hit_task_input: Rect::default(),
            hit_task_submit: Rect::default(),
            hit_tool_tabs: [Rect::default(); 3],
            hit_cmd_input: Rect::default(),
            hit_cmd_apply: Rect::default(),
            hit_cmd_hints: [Rect::default(); 4],
            hit_note_area: Rect::default(),
            hit_note_to_task: Rect::default(),
            hit_pomo_toggle: Rect::default(),
            hit_pomo_reset: Rect::default(),
            hit_pomo_mode: Rect::default(),
            studio: StudioGlassState::default(),
            quiet_snow: QuietSnowState::default(),
            papercut: PapercutState::default(),
            voxelcraft: VoxelcraftState::default(),
            desert: DesertState::default(),
            claymorph: ClaymorphState::default(),
            neobrutalism: NeobrutalismState::default(),
            software_world: SoftwareWorldState::default(),
            meadow: MeadowState::default(),
            beach: BeachState::default(),
            aurora: AuroraState::default(),
            glade: GladeState::default(),
            liquidglass: LiquidGlassState::default(),
            zen_archipelago: ZenArchipelagoState::default(),
            rift: RiftState::default(),
            strike: StrikeState::default(),
            pocket: PocketState::default(),
            roach: RoachState::default(),
            rosebrook: RosebrookState::default(),
            polarnight: PolarNightState::default(),
            winter: WinterState::default(),
            neumorph: NeumorphState::default(),
            istanbul: IstanbulState::default(),
            solar_system: SolarSystemState::default(),
            thinking_orbs: ThinkingOrbsState::default(),
            ai_mascots: AiMascotsState::default(),
            cat_shore: CatShoreState::default(),
            persephone: PersephoneState::default(),
            eye_within_words: EyeWithinWordsState::default(),
            cosmic_eye: CosmicEyeState::default(),
            ascii_clownfish: AsciiClownfishState::default(),
            ascii_jellyfish: AsciiJellyfishState::default(),
            ascii_shark: AsciiSharkState::default(),
            ascii_lotus: AsciiLotusState::default(),
            ascii_cat_knight: AsciiCatKnightState::default(),
            turkish_flag: TurkishFlagState::default(),
            lull_focus: LullFocusState::default(),
            lily: LilyState::default(),
            lavalamp: LavaLampState::default(),
            sync_bake: false,
            custom_gl: CustomGlSpec::default(),
            custom_plugin_inbox: VecDeque::new(),
            plugin_frame: None,
            windows: Vec::new(),
            outbox: VecDeque::new(),
            last_ui_rects_sig: String::new(),
            sim_time: 0.0,
            fps_smooth: 60.0,
            transition_cfg: TransitionConfig::default(),
            transition_pending: false,
            transition_active: false,
            transition_seq: 0,
            last_dt: 0.0,
            prev_theme_id: String::new(),
            prev_raw_params: HashMap::new(),
            prev_custom_gl: None,
            save_due: None,
        };
        st.recompute_layout();
        st
    }

    fn schedule_save(&mut self) {
        self.save_due = Some(Instant::now() + SAVE_DEBOUNCE);
    }

    pub fn save_persisted(&self) {
        if let Some(path) = state_save_path() {
            let payload = sanitize_persisted(PersistedImpulse {
                schema_version: PERSIST_SCHEMA_VERSION,
                events: self.events.clone(),
                tasks: self.tasks.clone(),
                note: self.note_text.clone(),
                custom_pos: self.custom_pos,
            });
            let _ = save_persisted_to(&path, &payload);
        }
    }

    pub fn set_active_field(&mut self, next: TextField) {
        let was_focused = self.active_field != TextField::None;
        let is_focused = next != TextField::None;
        if self.active_field == TextField::Note && next != TextField::Note {
            if self.save_due.take().is_some() {
                self.save_persisted();
            }
        }
        self.active_field = next;
        self.caret_blink = 0.0;
        if is_focused || was_focused != is_focused {
            self.outbox.push_back(
                serde_json::json!({ "t": "textFocus", "v": is_focused }).to_string(),
            );
        }
    }

    pub fn css_w(&self) -> f32 {
        (self.width_px as f32 / self.dpi_scale).max(320.0)
    }

    pub fn css_h(&self) -> f32 {
        (self.height_px as f32 / self.dpi_scale).max(200.0)
    }

    pub fn is_light(&self) -> bool {
        match self.params.color_mode {
            1 => false,
            2 => true,
            _ => self.env_hour >= 7.0 && self.env_hour < 18.5,
        }
    }

    pub fn palette_colors(&self) -> PaletteColors {
        resolve_palette(self.params.palette, self.is_light())
    }

    pub fn is_impulse_theme(&self) -> bool {
        self.theme_id == "material-impulse" || self.theme_id == "material-impulse-gl"
    }

    pub fn is_studio_glass_theme(&self) -> bool {
        self.theme_id == "studio-glass"
    }

    pub fn is_quiet_snow_theme(&self) -> bool {
        self.theme_id == "quietsnow"
    }

    pub fn is_papercut_theme(&self) -> bool {
        self.theme_id == "papercut"
    }

    pub fn is_voxelcraft_theme(&self) -> bool {
        self.theme_id == "voxelcraft"
    }

    pub fn is_desert_theme(&self) -> bool {
        self.theme_id == "desert"
    }

    pub fn is_claymorph_theme(&self) -> bool {
        self.theme_id == "claymorph"
    }

    pub fn is_neobrutalism_theme(&self) -> bool {
        self.theme_id == "neobrutalism"
    }

    pub fn is_liquidglass_theme(&self) -> bool {
        self.theme_id == "liquidglass"
    }

    pub fn is_zen_archipelago_theme(&self) -> bool {
        self.theme_id == "zen-archipelago"
    }

    pub fn is_software_world_theme(&self) -> bool {
        self.theme_id == "software-world"
    }

    pub fn is_meadow_theme(&self) -> bool {
        self.theme_id == "meadow"
    }

    pub fn is_beach_theme(&self) -> bool {
        self.theme_id == "beach"
    }

    pub fn is_aurora_theme(&self) -> bool {
        self.theme_id == "aurora"
    }

    pub fn is_glade_theme(&self) -> bool {
        self.theme_id == "glade"
    }

    pub fn is_rift_theme(&self) -> bool {
        self.theme_id == "rift"
    }

    pub fn is_strike_theme(&self) -> bool {
        self.theme_id == "strike"
    }

    pub fn is_pocket_theme(&self) -> bool {
        self.theme_id == "pocket"
    }

    pub fn is_roach_theme(&self) -> bool {
        self.theme_id == "roach"
    }

    pub fn is_rosebrook_theme(&self) -> bool {
        self.theme_id == "rosebrook"
    }

    pub fn is_polarnight_theme(&self) -> bool {
        self.theme_id == "polarnight"
    }

    pub fn is_winter_theme(&self) -> bool {
        self.theme_id == "winter"
    }

    pub fn is_neumorph_theme(&self) -> bool {
        self.theme_id == "neumorph"
    }

    pub fn is_istanbul_theme(&self) -> bool {
        self.theme_id == "istanbul"
    }

    pub fn is_solar_system_theme(&self) -> bool {
        self.theme_id == "solar-system"
    }

    pub fn is_thinking_orbs_theme(&self) -> bool {
        self.theme_id == "thinking-orbs"
    }

    pub fn is_ai_mascots_theme(&self) -> bool {
        self.theme_id == "ai-mascots"
    }

    pub fn is_cat_shore_theme(&self) -> bool {
        self.theme_id == "cat-shore"
    }

    pub fn is_persephone_theme(&self) -> bool {
        self.theme_id == "persephone"
    }

    pub fn is_eye_within_words_theme(&self) -> bool {
        self.theme_id == "eye-within-words"
    }

    pub fn is_cosmic_eye_theme(&self) -> bool {
        self.theme_id == "cosmic-eye"
    }

    pub fn is_ascii_clownfish_theme(&self) -> bool {
        self.theme_id == "ascii-clownfish"
    }

    pub fn is_ascii_jellyfish_theme(&self) -> bool {
        self.theme_id == "ascii-jellyfish"
    }

    pub fn is_ascii_shark_theme(&self) -> bool {
        self.theme_id == "ascii-shark"
    }

    pub fn is_ascii_lotus_theme(&self) -> bool {
        self.theme_id == "ascii-lotus"
    }

    pub fn is_ascii_cat_knight_theme(&self) -> bool {
        self.theme_id == "ascii-cat-knight"
    }

    pub fn is_turkish_flag_theme(&self) -> bool {
        self.theme_id == "turkish-flag"
    }

    pub fn is_lull_focus_theme(&self) -> bool {
        self.theme_id == "lull-focus"
    }

    pub fn is_lily_theme(&self) -> bool {
        self.theme_id == "lily"
    }

    pub fn is_lavalamp_theme(&self) -> bool {
        self.theme_id == "lavalamp"
    }

    #[allow(dead_code)]
    pub fn is_ascii_lab_theme(&self) -> bool {
        self.is_ascii_clownfish_theme()
            || self.is_ascii_jellyfish_theme()
            || self.is_ascii_shark_theme()
            || self.is_ascii_lotus_theme()
    }

    pub fn is_custom_glsl_theme(&self) -> bool {
        self.custom_gl.is_glsl()
    }

    pub fn is_custom_plugin_theme(&self) -> bool {
        self.custom_gl.is_rust_plugin()
    }

    pub fn set_theme(&mut self, id: &str) {
        let clean = id.trim();
        if clean.is_empty() {
            return;
        }
        let changed = self.theme_id != clean;
        if changed {
            if !self.theme_id.is_empty()
                && self.transition_cfg.kind != TransitionKind::None
            {
                if !self.transition_pending {
                    self.prev_theme_id = self.theme_id.clone();
                    self.prev_raw_params = self.raw_params.clone();
                    self.prev_custom_gl = Some(self.custom_gl.clone());
                }
                self.transition_pending = true;
                self.transition_seq = self.transition_seq.wrapping_add(1);
            } else {
                self.transition_pending = false;
                self.prev_theme_id.clear();
                self.prev_raw_params.clear();
                self.prev_custom_gl = None;
            }
        }
        self.theme_id = clean.to_string();
        if changed {
            self.raw_params.clear();
            // Clear previous custom GL binding when switching themes;
            // custom GL themes immediately follow `theme` with a `customGl` message.
            if !self.custom_gl.engine.is_empty() {
                self.custom_gl.engine.clear();
                self.custom_gl.entry.clear();
                self.custom_gl.vert_entry = None;
                self.custom_gl.textures.clear();
                self.custom_gl.param_order.clear();
                self.custom_gl.color_order.clear();
                self.custom_gl.rev = self.custom_gl.rev.wrapping_add(1);
                self.custom_plugin_inbox.clear();
            }
        }
        self.drag = None;
        self.seeking_media = false;
        self.studio.reset_interaction();
        self.solar_system.reset_host_orbit_sync();
        self.outbox.retain(|m| !m.contains("\"t\":\"moveIcons\""));
        if self.is_papercut_theme() {
            self.papercut.cache_ok = false;
            self.papercut.dirty = true;
        }
        if self.is_voxelcraft_theme() {
            self.voxelcraft.cache_ok = false;
            self.voxelcraft.atlas_biome = -1;
            self.voxelcraft.resize(self.css_w(), self.css_h());
        }
        if self.is_desert_theme() {
            let (dw, dh) = crate::desert::css_dims(self);
            self.desert.resize(dw, dh);
            self.desert.rebake();
        }
        if self.is_claymorph_theme() {
            self.claymorph.resize(self.css_w(), self.css_h());
            self.claymorph.cache_ok = false;
            self.claymorph.dirty = true;
            if !self.effective_icons.is_empty() {
                self.claymorph.sync_incoming_icons(&self.effective_icons);
            }
        }
        if self.is_neobrutalism_theme() {
            self.neobrutalism.resize(self.css_w(), self.css_h());
            self.neobrutalism.cache_ok = false;
            self.neobrutalism.dirty = true;
            if !self.effective_icons.is_empty() {
                self.neobrutalism.sync_incoming_icons(&self.effective_icons);
            }
        }
        if self.is_liquidglass_theme() {
            self.liquidglass.resize(self.css_w(), self.css_h());
            self.liquidglass.cache_ok = false;
            self.liquidglass.dirty = true;
            if !self.effective_icons.is_empty() {
                self.liquidglass.sync_incoming_icons(&self.effective_icons);
            }
        }
        if self.is_zen_archipelago_theme() {
            self.zen_archipelago.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.zen_archipelago.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_software_world_theme() {
            self.software_world.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.software_world.update_icons(&self.effective_icons, true);
            }
        }
        if self.is_meadow_theme() {
            self.meadow.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.meadow.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_beach_theme() {
            self.beach.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.beach.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_aurora_theme() {
            self.aurora.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.aurora.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_glade_theme() {
            self.glade.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.glade.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_rift_theme() {
            self.rift.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.rift.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_strike_theme() {
            self.strike.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.strike.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_pocket_theme() {
            self.pocket.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.pocket.set_icons(&self.effective_icons, &self.effective_icon_names, true);
            }
        }
        if self.is_roach_theme() {
            self.roach.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.roach.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_rosebrook_theme() {
            self.rosebrook.resize(self.css_w() as f64, self.css_h() as f64);
            if !self.effective_icons.is_empty() {
                self.rosebrook.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_polarnight_theme() {
            self.polarnight.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.polarnight.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_winter_theme() {
            self.winter.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.winter.set_icons(&self.effective_icons, &self.effective_icon_names, true);
            }
        }
        if self.is_neumorph_theme() {
            self.neumorph
                .resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.neumorph.sync_incoming_icons(&self.effective_icons);
            }
        }
        if self.is_istanbul_theme() {
            self.istanbul.set_env_hour(self.env_hour);
            self.istanbul.resize(self.css_w(), self.css_h());
            self.istanbul.set_icons(&self.effective_icons, !self.effective_icons.is_empty());
        }
        if self.is_solar_system_theme() {
            self.solar_system.set_low_mode(self.low_mode);
            self.solar_system.resize(self.css_w(), self.css_h());
            if !self.icons.is_empty() {
                self.solar_system.set_icons(&self.icons, &self.icon_names, true);
            }
        }
        if self.is_thinking_orbs_theme() {
            self.thinking_orbs.set_low_mode(self.low_mode);
            self.thinking_orbs.resize(self.css_w(), self.css_h());
            if !self.effective_icons.is_empty() {
                self.thinking_orbs.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_ai_mascots_theme() {
            self.ai_mascots.set_low_mode(self.low_mode);
            self.ai_mascots.resize(self.css_w(), self.css_h());
            self.ai_mascots.set_windows(&self.windows);
            if !self.effective_icons.is_empty() {
                self.ai_mascots.set_icons(&self.effective_icons, &self.effective_icon_names, true);
            }
        }
        if self.is_cat_shore_theme() {
            self.cat_shore.set_low_mode(self.low_mode);
            self.cat_shore.resize(self.css_w(), self.css_h(), self.dpi_scale);
            self.cat_shore.set_windows(&self.windows);
            if !self.effective_icons.is_empty() {
                self.cat_shore.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_persephone_theme() {
            self.persephone.set_low_mode(self.low_mode);
            self.persephone.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if changed {
                self.persephone.restart_animation();
            }
            if !self.effective_icons.is_empty() {
                self.persephone.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_eye_within_words_theme() {
            self.eye_within_words.set_low_mode(self.low_mode);
            self.eye_within_words.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.eye_within_words.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_cosmic_eye_theme() {
            self.cosmic_eye.set_low_mode(self.low_mode);
            self.cosmic_eye.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.cosmic_eye.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_ascii_clownfish_theme() {
            self.ascii_clownfish.set_low_mode(self.low_mode);
            self.ascii_clownfish.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.ascii_clownfish.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_ascii_jellyfish_theme() {
            self.ascii_jellyfish.set_low_mode(self.low_mode);
            self.ascii_jellyfish.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.ascii_jellyfish.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_ascii_shark_theme() {
            self.ascii_shark.set_low_mode(self.low_mode);
            self.ascii_shark.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.ascii_shark.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_ascii_lotus_theme() {
            self.ascii_lotus.set_low_mode(self.low_mode);
            self.ascii_lotus.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.ascii_lotus.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_ascii_cat_knight_theme() {
            self.ascii_cat_knight.set_low_mode(self.low_mode);
            self.ascii_cat_knight.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.ascii_cat_knight.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_turkish_flag_theme() {
            self.turkish_flag.set_low_mode(self.low_mode);
            self.turkish_flag.set_env_hour(self.env_hour);
            self.turkish_flag.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.turkish_flag.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_lull_focus_theme() {
            self.lull_focus.set_low_mode(self.low_mode);
            self.lull_focus.set_env_hour(self.env_hour);
            self.lull_focus.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.lull_focus.set_icons(&self.effective_icons, true);
            }
            self.lull_focus.on_activated();
        }
        if self.is_lily_theme() {
            self.lily.set_low_mode(self.low_mode);
            self.lily.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.lily.set_icons(&self.effective_icons, true);
            }
        }
        if self.is_lavalamp_theme() {
            self.lavalamp.set_low_mode(self.low_mode);
            self.lavalamp.resize(self.css_w(), self.css_h(), self.dpi_scale);
            if !self.effective_icons.is_empty() {
                self.lavalamp.set_icons(&self.effective_icons, true);
            }
        }
        self.set_active_field(TextField::None);
        // Always clear cached uiRects signature because host clears uiRectGroups on every LoadPage/switch!
        self.last_ui_rects_sig.clear();
        self.recompute_layout();
    }

    pub fn param_f32(&self, key: &str, default: f32) -> f32 {
        match self.raw_params.get(key) {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(default as f64) as f32,
            Some(Value::Bool(b)) => if *b { 1.0 } else { 0.0 },
            _ => default,
        }
    }

    pub fn param_bool(&self, key: &str, default: bool) -> bool {
        match self.raw_params.get(key) {
            Some(Value::Bool(b)) => *b,
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
            _ => default,
        }
    }

    pub fn param_str(&self, key: &str) -> Option<&str> {
        self.raw_params.get(key).and_then(|v| v.as_str())
    }

    pub fn widget_visible(&self, w: WidgetId) -> bool {
        if self.params.layout == 3 {
            return matches!(w, WidgetId::Clock | WidgetId::Media | WidgetId::Tools);
        }
        match w {
            WidgetId::Clock => self.params.show_clock,
            WidgetId::Media => self.params.show_media,
            WidgetId::Calendar => self.params.show_calendar,
            WidgetId::Tasks => self.params.show_tasks,
            WidgetId::Tools => self.params.show_tools,
        }
    }

    pub fn widget_index(w: WidgetId) -> usize {
        match w {
            WidgetId::Clock => 0,
            WidgetId::Media => 1,
            WidgetId::Calendar => 2,
            WidgetId::Tasks => 3,
            WidgetId::Tools => 4,
        }
    }

    pub fn recompute_layout(&mut self) {
        let w = self.css_w();
        let h = self.css_h();
        let s = self.params.widget_scale.clamp(0.75, 1.25);
        let margin = (w.min(h) * 0.032).max(20.0).round();
        let gap = (16.0 * s).round();

        let (cw, ch) = if self.params.clock_style == 0 {
            (236.0 * s, 236.0 * s)
        } else {
            (316.0 * s, 194.0 * s)
        };
        let (mw, mh) = (376.0 * s, 114.0 * s);
        let cal_extra = if self.ev_form_open { 36.0 * s } else { 0.0 };
        let (calw, calh) = (316.0 * s, 344.0 * s + cal_extra);
        let (tkw, tkh) = (316.0 * s, 236.0 * s);
        let tools_h = match self.tools_tab {
            0 => if !self.cmd_result.is_empty() { 154.0 * s } else { 126.0 * s },
            1 => 148.0 * s,
            _ => 126.0 * s,
        };
        let (tlw, tlh) = (396.0 * s, tools_h);

        let mut left_icons = 0usize;
        let mut right_icons = 0usize;
        if self.params.adaptive {
            for ic in &self.effective_icons {
                let cx = ic.x + ic.w * 0.5;
                if cx < w * 0.45 { left_icons += 1; }
                if cx > w * 0.55 { right_icons += 1; }
            }
        }
        let prefer_right = left_icons >= right_icons;

        let (d_clock, d_media, d_cal, d_tasks, d_tools) = match self.params.layout {
            1 => {
                let col_x = (w - calw - margin).max(margin);
                let mut cy = margin;
                let r_clk = (col_x + ((calw - cw) * 0.5).max(0.0), cy);
                if self.widget_visible(WidgetId::Clock) { cy += ch + gap; }
                let r_cal = (col_x, cy);
                if self.widget_visible(WidgetId::Calendar) { cy += calh + gap; }
                let r_tk = (col_x, cy);
                let r_med = ((col_x - mw - gap).max(margin), margin);
                let r_tl = ((col_x - tlw - gap).max(margin), (h - tlh - margin - 46.0).max(margin));
                (r_clk, r_med, r_cal, r_tk, r_tl)
            }
            2 => {
                let lw = cw.max(mw).max(tlw);
                let total = lw + gap + calw;
                let sx = ((w - total) * 0.5).max(margin);
                let ty = (h * 0.07).max(margin);
                let r_clk = (sx + (lw - cw) * 0.5, ty);
                let my = ty + if self.widget_visible(WidgetId::Clock) { ch + gap } else { 0.0 };
                let r_med = (sx, my);
                let r_tl = (sx, my + if self.widget_visible(WidgetId::Media) { mh + gap } else { 0.0 });
                let r_cal = (sx + lw + gap, ty);
                let r_tk = (sx + lw + gap, ty + calh + gap);
                (r_clk, r_med, r_cal, r_tk, r_tl)
            }
            3 => {
                let ty = (h * 0.11).max(margin);
                let r_clk = ((w - cw) * 0.5, ty);
                let r_med = ((w - mw) * 0.5, ty + if self.widget_visible(WidgetId::Clock) { ch + gap } else { 0.0 });
                let r_tl = ((w - tlw) * 0.5, (h - tlh - margin - 48.0).max(margin));
                let r_cal = (w - calw - margin, margin);
                let r_tk = (w - tkw - margin, margin + calh + gap);
                (r_clk, r_med, r_cal, r_tk, r_tl)
            }
            _ => {
                let clock_x = if prefer_right {
                    (margin + if left_icons > 0 { 118.0 } else { 0.0 }).max(w * 0.14)
                } else {
                    (w - cw.max(mw) - margin - if right_icons > 0 { 118.0 } else { 0.0 }).max(margin)
                };
                let stack_x = if prefer_right {
                    (w - calw - margin).max(margin)
                } else {
                    margin
                };
                let ty = (h * 0.07).max(margin);
                let r_clk = (clock_x, ty);
                let r_med = (clock_x, ty + if self.widget_visible(WidgetId::Clock) { ch + gap } else { 0.0 });
                let r_cal = (stack_x, margin);
                let r_tk = (stack_x, margin + if self.widget_visible(WidgetId::Calendar) { calh + gap } else { 0.0 });
                let r_tl = (clock_x.min(w - tlw - margin).max(margin), (h - tlh - margin - 48.0).max(margin));
                (r_clk, r_med, r_cal, r_tk, r_tl)
            }
        };

        let place = |idx: usize, def: (f32, f32), rw: f32, rh: f32| -> Rect {
            let (px, py) = if let Some((rx, ry)) = self.custom_pos[idx] {
                (rx * w, ry * h)
            } else {
                def
            };
            Rect {
                x: px.clamp(8.0, (w - rw - 8.0).max(8.0)).round(),
                y: py.clamp(8.0, (h - rh - 8.0).max(8.0)).round(),
                w: rw.round(),
                h: rh.round(),
            }
        };

        self.rect_clock = place(0, d_clock, cw, ch);
        self.rect_media = place(1, d_media, mw, mh);
        self.rect_cal = place(2, d_cal, calw, calh);
        self.rect_tasks = place(3, d_tasks, tkw, tkh);
        self.rect_tools = place(4, d_tools, tlw, tlh);

        if self.is_studio_glass_theme() {
            self.studio.recompute_hud(w, h);
        }
        if self.is_quiet_snow_theme() {
            self.quiet_snow.resize(w, h);
        }
        if self.is_papercut_theme() {
            self.papercut.resize(w, h);
        }
        if self.is_voxelcraft_theme() {
            self.voxelcraft.resize(w, h);
        }
        if self.is_desert_theme() {
            let (dw, dh) = crate::desert::css_dims(self);
            self.desert.resize(dw, dh);
        }
        if self.is_claymorph_theme() {
            self.claymorph.resize(w, h);
        }
        if self.is_neobrutalism_theme() {
            self.neobrutalism.resize(w, h);
        }
        if self.is_liquidglass_theme() {
            self.liquidglass.resize(w, h);
        }
        if self.is_zen_archipelago_theme() {
            self.zen_archipelago.resize(w, h);
        }
        if self.is_software_world_theme() {
            self.software_world.resize(w, h);
        }
        if self.is_meadow_theme() {
            self.meadow.resize(w, h);
        }
        if self.is_beach_theme() {
            self.beach.resize(w, h);
        }
        if self.is_aurora_theme() {
            self.aurora.resize(w, h);
        }
        if self.is_glade_theme() {
            self.glade.resize(w, h);
        }
        if self.is_rift_theme() {
            self.rift.resize(w, h);
        }
        if self.is_strike_theme() {
            self.strike.resize(w, h);
        }
        if self.is_pocket_theme() {
            self.pocket.resize(w, h);
        }
        if self.is_roach_theme() {
            self.roach.resize(w, h);
        }
        if self.is_rosebrook_theme() {
            self.rosebrook.resize(w as f64, h as f64);
        }
        if self.is_polarnight_theme() {
            self.polarnight.resize(w, h);
        }
        if self.is_winter_theme() {
            self.winter.resize(self.css_w(), self.css_h());
        }
        if self.is_neumorph_theme() {
            self.neumorph
                .resize(self.css_w(), self.css_h(), self.dpi_scale);
        }
        if self.is_istanbul_theme() {
            self.istanbul.resize(w, h);
        }
        if self.is_solar_system_theme() {
            self.solar_system.resize(w, h);
        }
        if self.is_thinking_orbs_theme() {
            self.thinking_orbs.resize(w, h);
        }
        if self.is_ai_mascots_theme() {
            self.ai_mascots.resize(w, h);
        }
        if self.is_cat_shore_theme() {
            self.cat_shore.resize(w, h, self.dpi_scale);
        }
        if self.is_persephone_theme() {
            self.persephone.resize(w, h, self.dpi_scale);
        }
        if self.is_lull_focus_theme() {
            self.lull_focus.resize(w, h, self.dpi_scale);
        }
        if self.is_lavalamp_theme() {
            self.lavalamp.resize(w, h, self.dpi_scale);
        }

        self.emit_ui_rects();
    }

    pub fn emit_ui_rects(&mut self) {
        let mut rects: Vec<[i32; 4]> = Vec::new();
        if self.is_impulse_theme() {
            for (wid, r) in [
                (WidgetId::Clock, self.rect_clock),
                (WidgetId::Media, self.rect_media),
                (WidgetId::Calendar, self.rect_cal),
                (WidgetId::Tasks, self.rect_tasks),
                (WidgetId::Tools, self.rect_tools),
            ] {
                if self.widget_visible(wid) && r.w > 4.0 && r.h > 4.0 {
                    rects.push([
                        r.x.floor() as i32,
                        r.y.floor() as i32,
                        r.w.ceil() as i32,
                        r.h.ceil() as i32,
                    ]);
                }
            }
        } else if self.is_studio_glass_theme() {
            rects.extend(self.studio.ui_rects());
        } else if self.is_cat_shore_theme() {
            let r = self.cat_shore.active_notch_rect();
            if r.w > 4.0 && r.h > 4.0 {
                rects.push([
                    r.x.floor() as i32,
                    r.y.floor() as i32,
                    r.w.ceil() as i32,
                    r.h.ceil() as i32,
                ]);
            }
        } else if self.is_lull_focus_theme() {
            rects.extend(self.lull_focus.ui_rects());
        } else if self.is_solar_system_theme() {
            if let Some(r) = self.solar_system.orbit_pause_button_rect() {
                rects.push([
                    r.x.floor() as i32,
                    r.y.floor() as i32,
                    r.w.ceil() as i32,
                    r.h.ceil() as i32,
                ]);
            }
        }
        let json = serde_json::json!({
            "t": "uiRects",
            "src": "gl-widgets",
            "r": rects,
        })
        .to_string();
        if json != self.last_ui_rects_sig {
            self.last_ui_rects_sig = json.clone();
            self.outbox.push_back(json);
        }
    }

    pub fn handle_json(&mut self, text: &str) {
        let Ok(v) = serde_json::from_str::<Value>(text) else { return };
        let Some(t) = v.get("t").and_then(|x| x.as_str()) else { return };

        match t {
            "transition" => {
                self.apply_transition_json(&v);
            }
            "hostCaps" => {
                let orbit_ui = v.get("orbitUi").and_then(|x| x.as_bool()).unwrap_or(false);
                let lang = v.get("lang").and_then(|x| x.as_str()).unwrap_or("en");
                let dpr = (self.dpi_scale as f64).max(0.5);
                let mut insets = [0.0f64; 4];
                if let Some(arr) = v.get("workInsets").and_then(|x| x.as_array()) {
                    for i in 0..4.min(arr.len()) {
                        insets[i] = arr[i].as_f64().unwrap_or(0.0) / dpr;
                    }
                }
                self.solar_system.set_host_caps(orbit_ui, lang, insets);
                self.emit_ui_rects();
            }
            "theme" => {
                if let Some(tr) = v.get("transition").and_then(|x| x.as_object()) {
                    let tr_val = Value::Object(tr.clone());
                    self.apply_transition_json(&tr_val);
                }
                if let Some(id) = v.get("id").or_else(|| v.get("v")).and_then(|x| x.as_str()) {
                    self.set_theme(id);
                }
            }
            "customGl" => {
                let engine = v.get("engine").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                let dir = v.get("dir").and_then(|x| x.as_str()).unwrap_or("").trim();
                let entry = v.get("entry").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                let vert = v
                    .get("vert")
                    .and_then(|x| x.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let textures = v
                    .get("textures")
                    .and_then(|x| x.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                            .filter(|s| !s.is_empty())
                            .take(4)
                            .collect()
                    })
                    .unwrap_or_default();
                let param_order = v
                    .get("paramOrder")
                    .and_then(|x| x.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                            .filter(|s| !s.is_empty())
                            .take(16)
                            .collect()
                    })
                    .unwrap_or_default();
                let color_order = v
                    .get("colorOrder")
                    .and_then(|x| x.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                            .filter(|s| !s.is_empty())
                            .take(8)
                            .collect()
                    })
                    .unwrap_or_default();
                let next_rev = self.custom_gl.rev.wrapping_add(1).max(1);
                self.custom_gl = CustomGlSpec {
                    engine,
                    theme_dir: PathBuf::from(dir),
                    entry,
                    vert_entry: vert,
                    textures,
                    param_order,
                    color_order,
                    rev: next_rev,
                };
                self.custom_plugin_inbox.clear();
            }
            "blurInput" => {
                self.set_active_field(TextField::None);
            }
            "pause" => {
                if let Some(b) = v.get("v").and_then(|x| x.as_bool()) {
                    self.paused = b;
                    if b {
                        self.audio.reset();
                    }
                }
            }
            "lowMode" => {
                if let Some(b) = v.get("v").and_then(|x| x.as_bool()) {
                    self.low_mode = b;
                    self.quiet_snow.set_low_mode(b);
                    self.solar_system.set_low_mode(b);
                    self.thinking_orbs.set_low_mode(b);
                    self.ai_mascots.set_low_mode(b);
                    self.cat_shore.set_low_mode(b);
                    self.persephone.set_low_mode(b);
                    self.eye_within_words.set_low_mode(b);
                    self.cosmic_eye.set_low_mode(b);
                    self.ascii_clownfish.set_low_mode(b);
                    self.ascii_jellyfish.set_low_mode(b);
                    self.ascii_shark.set_low_mode(b);
                    self.ascii_lotus.set_low_mode(b);
                    self.ascii_cat_knight.set_low_mode(b);
                    self.turkish_flag.set_low_mode(b);
                    self.lull_focus.set_low_mode(b);
                    self.lily.set_low_mode(b);
                    self.lavalamp.set_low_mode(b);
                }
            }
            "settings" => {
                if let Some(obj) = v.get("v").or_else(|| v.get("params")).and_then(|x| x.as_object()) {
                    self.apply_params(obj);
                }
            }
            "reset" => {
                self.params = ThemeParams::default();
                self.raw_params.clear();
                self.custom_pos = [None; 5];
                if self.is_quiet_snow_theme() {
                    self.quiet_snow.sync_params(QuietSnowParams::default());
                }
                if self.is_papercut_theme() {
                    self.papercut.sync_params(PapercutParams::default());
                }
                if self.is_voxelcraft_theme() {
                    self.voxelcraft.sync_params(VoxelcraftParams::default());
                }
                if self.is_desert_theme() {
                    self.desert.sync_params(DesertParams::default());
                }
                if self.is_claymorph_theme() {
                    self.claymorph.sync_params(ClaymorphParams::default());
                }
                if self.is_neobrutalism_theme() {
                    self.neobrutalism.sync_params(NbParams::default());
                }
                if self.is_liquidglass_theme() {
                    self.liquidglass.sync_params(LgParams::default());
                }
                if self.is_zen_archipelago_theme() {
                    self.zen_archipelago.sync_params(ZenArchipelagoParams::default());
                }
                if self.is_software_world_theme() {
                    self.software_world.sync_params(SoftwareWorldParams::default());
                }
                if self.is_meadow_theme() {
                    self.meadow.sync_params(MeadowParams::default());
                }
                if self.is_beach_theme() {
                    self.beach.sync_params(BeachParams::default());
                }
                if self.is_aurora_theme() {
                    self.aurora.sync_params(AuroraParams::default());
                }
                if self.is_glade_theme() {
                    self.glade.sync_params(GladeParams::default());
                }
                if self.is_rift_theme() {
                    self.rift.sync_params(RiftParams::default());
                }
                if self.is_strike_theme() {
                    self.strike.sync_params(StrikeParams::default());
                }
                if self.is_pocket_theme() {
                    self.pocket.sync_params(PocketParams::default());
                }
                if self.is_roach_theme() {
                    self.roach.sync_params(RoachParams::default());
                }
                if self.is_rosebrook_theme() {
                    self.rosebrook.sync_params(RosebrookParams::default());
                }
                if self.is_polarnight_theme() {
                    self.polarnight.sync_params(PolarNightParams::default());
                }
                if self.is_winter_theme() {
                    self.winter.sync_params(WinterParams::default());
                }
                if self.is_neumorph_theme() {
                    self.neumorph.sync_params(NeumorphParams::default());
                }
                if self.is_istanbul_theme() {
                    self.istanbul.set_env_hour(self.env_hour);
                    self.istanbul.sync_params(IstanbulParams::default());
                }
                if self.is_solar_system_theme() {
                    self.solar_system.sync_params(SolarSystemParams::default());
                }
                if self.is_thinking_orbs_theme() {
                    self.thinking_orbs.sync_params(ThinkingOrbsParams::default());
                }
                if self.is_ai_mascots_theme() {
                    self.ai_mascots.sync_params(AiMascotsParams::default());
                }
                if self.is_cat_shore_theme() {
                    self.cat_shore.sync_params(CatShoreParams::default());
                }
                if self.is_persephone_theme() {
                    self.persephone.sync_params(PersephoneParams::default());
                }
                if self.is_eye_within_words_theme() {
                    self.eye_within_words.sync_params(EyeWithinWordsParams::default());
                }
                if self.is_cosmic_eye_theme() {
                    self.cosmic_eye.sync_params(CosmicEyeParams::default());
                }
                if self.is_ascii_clownfish_theme() {
                    self.ascii_clownfish.sync_params(AsciiLabParams::default());
                }
                if self.is_ascii_jellyfish_theme() {
                    self.ascii_jellyfish.sync_params(AsciiLabParams::default());
                }
                if self.is_ascii_shark_theme() {
                    self.ascii_shark.sync_params(AsciiLabParams::default());
                }
                if self.is_ascii_lotus_theme() {
                    self.ascii_lotus.sync_params(AsciiLabParams::default());
                }
                if self.is_ascii_cat_knight_theme() {
                    self.ascii_cat_knight.sync_params(AsciiCatKnightParams::default());
                }
                if self.is_turkish_flag_theme() {
                    self.turkish_flag.sync_params(TurkishFlagParams::default());
                }
                if self.is_lull_focus_theme() {
                    self.lull_focus.sync_params(LullFocusParams::default());
                }
                if self.is_lily_theme() {
                    self.lily.sync_params(LilyParams::default());
                }
                if self.is_lavalamp_theme() {
                    self.lavalamp.sync_params(LavaLampParams::default());
                }
                if let Some(obj) = v.get("v").and_then(|x| x.as_object()) {
                    self.apply_params(obj);
                }
                self.save_persisted();
                self.recompute_layout();
            }
            "icons" => {
                let vis = v.get("vis").and_then(|x| x.as_bool()).unwrap_or(false);
                self.icons_vis = vis;
                self.icons.clear();
                self.icon_names.clear();
                if vis {
                    let names_arr = v.get("n").and_then(|x| x.as_array());
                    if let Some(arr) = v.get("r").and_then(|x| x.as_array()) {
                        let k = self.dpi_scale.max(0.5);
                        for (idx, item) in arr.iter().enumerate() {
                            if let Some(r) = item.as_array() {
                                if r.len() >= 4 {
                                    let l = r[0].as_f64().unwrap_or(0.0) as f32 / k;
                                    let top = r[1].as_f64().unwrap_or(0.0) as f32 / k;
                                    let ri = r[2].as_f64().unwrap_or(0.0) as f32 / k;
                                    let b = r[3].as_f64().unwrap_or(0.0) as f32 / k;
                                    self.icons.push(Rect { x: l, y: top, w: (ri - l).max(1.0), h: (b - top).max(1.0) });
                                    let nm = names_arr
                                        .and_then(|na| na.get(idx))
                                        .and_then(|nv| nv.as_str())
                                        .unwrap_or("");
                                    self.icon_names.push(nm.to_string());
                                }
                            }
                        }
                    }
                }
                self.push_icons_to_all_themes(vis);
                self.recompute_layout();
            }
            "iconIslands" => {
                let enabled = v.get("v").and_then(|x| x.as_bool())
                    .or_else(|| v.get("v").and_then(|x| x.as_f64()).map(|n| n != 0.0));
                if let Some(b) = enabled {
                    self.icon_islands = b;
                }
                if let Some(g) = v.get("gap").and_then(|x| x.as_f64()) {
                    if g.is_finite() {
                        self.icon_islands_gap = (g as f32).clamp(8.0, 120.0);
                    }
                }
                self.push_icons_to_all_themes(self.icons_vis);
                self.recompute_layout();
            }
            "audioLevel" => {
                if let Some(pk) = v.get("peak").and_then(|x| x.as_f64()) {
                    self.audio.push_peak(pk as f32);
                }
            }
            "windows" => {
                self.windows.clear();
                if let Some(arr) = v.get("r").and_then(|x| x.as_array()) {
                    let k = self.dpi_scale.max(0.5);
                    for item in arr {
                        if let Some(r) = item.as_array() {
                            if r.len() >= 5 {
                                let id = r[0].as_i64().unwrap_or(0);
                                let l = r[1].as_f64().unwrap_or(0.0) as f32 / k;
                                let top = r[2].as_f64().unwrap_or(0.0) as f32 / k;
                                let ri = r[3].as_f64().unwrap_or(0.0) as f32 / k;
                                let b = r[4].as_f64().unwrap_or(0.0) as f32 / k;
                                self.windows.push(WindowInput {
                                    id,
                                    x: l,
                                    y: top,
                                    w: (ri - l).max(1.0),
                                    h: (b - top).max(1.0),
                                });
                            }
                        }
                    }
                }
                self.quiet_snow.set_windows(&self.windows);
                self.ai_mascots.set_windows(&self.windows);
                self.cat_shore.set_windows(&self.windows);
            }
            "environment" => {
                if let Some(hr) = v.get("hour").and_then(|x| x.as_f64()) {
                    self.env_hour = hr as f32;
                    self.istanbul.set_env_hour(self.env_hour);
                }
                let solar = v.get("solarSync").and_then(|x| x.as_bool()).unwrap_or(self.env_solar_sync);
                self.env_solar_sync = solar;
                let season_mode = match v.get("season").and_then(|x| x.as_str()) {
                    Some("winter") => Some(0i32),
                    Some("summer") => Some(1i32),
                    Some("autumn") => Some(2i32),
                    Some("spring") => Some(3i32),
                    _ => v.get("month").and_then(|x| x.as_u64()).map(|m| match m {
                        3..=5 => 3,
                        6..=8 => 1,
                        9..=11 => 2,
                        _ => 0,
                    }),
                };
                if let Some(sm) = season_mode {
                    self.env_season = Some(sm as u8);
                }
                if solar {
                    self.quiet_snow.set_seasonal_override(season_mode.or(self.env_season.map(|s| s as i32)));
                } else {
                    self.quiet_snow.set_seasonal_override(None);
                }
            }
            "catShoreAction" => {
                self.cat_shore.apply_action(&v);
            }
            "systemStats" => {
                if let Some(c) = v.get("cpu").and_then(|x| x.as_f64()) { self.cpu = c as f32; }
                if let Some(m) = v.get("mem").and_then(|x| x.as_f64()) { self.mem = m as f32; }
                if let Some(b) = v.get("battery").and_then(|x| x.as_f64()) { self.battery = b as f32; }
                if let Some(pk) = v.get("audioPeak").and_then(|x| x.as_f64()) { self.audio.push_peak(pk as f32); }
            }
            "mediaState" => {
                self.media.active = v.get("active").and_then(|x| x.as_bool()).unwrap_or(false);
                self.media.playing = v.get("playing").and_then(|x| x.as_bool()).unwrap_or(false);
                let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").trim();
                let artist = v.get("artist").and_then(|x| x.as_str()).unwrap_or("").trim();
                let album = v.get("album").and_then(|x| x.as_str()).unwrap_or("").trim();
                self.media.title = if title.is_empty() { "Medya bekleniyor...".into() } else { title.into() };
                self.media.artist = if !artist.is_empty() {
                    artist.into()
                } else if !album.is_empty() {
                    album.into()
                } else {
                    "Spotify / YouTube oynatın".into()
                };
                self.media.pos = v.get("pos").and_then(|x| x.as_f64()).unwrap_or(0.0);
                self.media.dur = v.get("dur").and_then(|x| x.as_f64()).unwrap_or(0.0);
                self.media.sync_at = Instant::now();

                let art = v.get("art").and_then(|x| x.as_str()).unwrap_or("");
                if art.is_empty() {
                    self.media.last_art_hash = 0;
                    self.media.has_art_tex = false;
                } else {
                    let h = simple_hash(art.as_bytes());
                    if h != self.media.last_art_hash {
                        self.media.last_art_hash = h;
                        if let Some(decoded) = decode_data_url_image(art) {
                            self.media.pending_art = Some(decoded);
                        }
                    }
                }
            }
            _ => {}
        }
        if self.is_custom_plugin_theme() && t != "customGl" && t != "theme" {
            if self.custom_plugin_inbox.len() >= 128 {
                self.custom_plugin_inbox.pop_front();
            }
            self.custom_plugin_inbox.push_back(text.to_string());
        }
    }

    fn apply_transition_json(&mut self, v: &Value) {
        if let Some(k) = v.get("kind").and_then(|x| x.as_str()) {
            self.transition_cfg.kind = TransitionKind::from_str(k);
        }
        if let Some(d) = v.get("duration").and_then(|x| x.as_f64()) {
            self.transition_cfg.duration = (d as f32).clamp(0.15, 2.5);
        }
        if let Some(a) = v.get("angle").and_then(|x| x.as_f64()) {
            self.transition_cfg.angle_deg = a as f32;
        }
        if let Some(dir) = v.get("dir").and_then(|x| x.as_i64()) {
            self.transition_cfg.dir = (dir as i32).clamp(-1, 1);
        }
        if let Some(arr) = v.get("origin").and_then(|x| x.as_array()) {
            if arr.len() >= 2 {
                if let (Some(ox), Some(oy)) = (arr[0].as_f64(), arr[1].as_f64()) {
                    self.transition_cfg.origin = [
                        (ox as f32).clamp(0.0, 1.0),
                        (oy as f32).clamp(0.0, 1.0),
                    ];
                }
            }
        }
    }

    fn apply_params(&mut self, obj: &serde_json::Map<String, Value>) {
        for (k, val) in obj {
            self.raw_params.insert(k.clone(), val.clone());
        }
        let num = |k: &str| obj.get(k).and_then(|x| x.as_f64());
        if let Some(v) = num("adaptive") { self.params.adaptive = v != 0.0; }
        if let Some(v) = num("palette") { self.params.palette = (v as usize).min(4); }
        if let Some(v) = num("colorMode") { self.params.color_mode = (v as usize).min(2); }
        if let Some(v) = num("backdrop") { self.params.backdrop = (v as usize).min(2); }
        if let Some(v) = num("layout") { self.params.layout = (v as usize).min(3); }
        if let Some(v) = num("showClock") { self.params.show_clock = v != 0.0; }
        if let Some(v) = num("clockStyle") { self.params.clock_style = (v as usize).min(1); }
        if let Some(v) = num("showMedia") { self.params.show_media = v != 0.0; }
        if let Some(v) = num("showCalendar") { self.params.show_calendar = v != 0.0; }
        if let Some(v) = num("showTasks") { self.params.show_tasks = v != 0.0; }
        if let Some(v) = num("showTools") { self.params.show_tools = v != 0.0; }
        if let Some(v) = num("clock24") { self.params.clock_24 = v != 0.0; }
        if let Some(v) = num("widgetScale") { self.params.widget_scale = (v as f32).clamp(0.75, 1.25); }
        if let Some(v) = num("cardOpacity") { self.params.card_opacity = (v as f32).clamp(0.35, 0.96); }
        if let Some(v) = num("glassBlur") { self.params.glass_blur = (v as f32).clamp(0.0, 32.0); }
        if let Some(v) = num("cornerRadius") { self.params.corner_radius = (v as f32).clamp(12.0, 36.0); }
        if let Some(v) = num("iconStyle") { self.params.icon_style = (v as usize).min(3); }
        if let Some(v) = num("motion") { self.params.motion = (v as f32).clamp(0.0, 2.0); }
        if let Some(v) = num("quality") { self.params.quality = (v as usize).min(2); }
        if let Some(v) = num("seed") { self.params.seed = v as u32; }
        let islands_opt = obj
            .get("iconIslands")
            .and_then(|x| x.as_bool().or_else(|| x.as_f64().map(|n| n != 0.0)));
        if let Some(b) = islands_opt {
            if self.icon_islands != b {
                self.icon_islands = b;
                self.push_icons_to_all_themes(self.icons_vis);
            }
        }

        if self.is_studio_glass_theme() {
            let st_preset = self.param_f32("preset", 1.0).round() as i32;
            let blinds = self.param_f32("blinds", 0.70);
            let shafts = self.param_f32("shafts", 0.80);
            let weather = self.param_f32("weather", 0.78);
            let mon_ang = self.param_f32("monitorAngle", -10.0);
            let lamp = self.param_f32("deskLamp", 0.70);
            let par = self.param_f32("parallax", 0.55);
            let refr = self.param_f32("refraction", 0.85);
            let frost = self.param_f32("frost", 0.50);
            let ic_glass = self.param_f32("iconGlass", 0.0).round() as i32;
            let show_hud = self.param_bool("showHud", true);
            self.studio.sync_from_raw_params(st_preset, blinds, shafts, weather, mon_ang, lamp, par, refr, frost, ic_glass, show_hud);
        }
        if self.is_quiet_snow_theme() {
            let qsp = QuietSnowParams {
                adaptive: if self.param_bool("adaptive", true) { 1 } else { 0 },
                mode: (self.param_f32("mode", 0.0).round() as i32).clamp(0, 3),
                intensity: self.param_f32("intensity", 0.85).clamp(0.1, 1.6),
                wind: self.param_f32("wind", 0.22).clamp(-1.5, 1.5),
                gusts: self.param_f32("gusts", 0.45).clamp(0.0, 1.0),
                accumulate: (self.param_f32("accumulate", 2.0).round() as i32).clamp(0, 2),
                windows: if self.param_bool("windows", true) { 1 } else { 0 },
                melt: self.param_f32("melt", 0.35).clamp(0.0, 1.0),
                cursor: (self.param_f32("cursor", 2.0).round() as i32).clamp(0, 2),
                depth: self.param_f32("depth", 0.85).clamp(0.3, 1.4),
                atmosphere: (self.param_f32("atmosphere", 0.0).round() as i32).clamp(0, 3),
                sparkle: self.param_f32("sparkle", 0.55).clamp(0.0, 1.0),
                backdrop: self.param_f32("backdrop", 0.75).clamp(0.0, 1.0),
                quality: (self.param_f32("quality", 1.0).round() as i32).clamp(0, 2),
            };
            self.quiet_snow.sync_params(qsp);
        }
        if self.is_winter_theme() {
            let q = match self.param_str("quality") {
                Some("Low") => 0,
                Some("Medium") => 1,
                Some("High") => 2,
                _ => (self.param_f32("quality", 2.0).round() as i32).clamp(0, 2),
            };
            let seed = self
                .raw_params
                .get("seed")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32)
                .unwrap_or(20261117);
            let wp = WinterParams {
                adaptive: if self.param_bool("adaptive", true) { 1 } else { 0 },
                snow_intensity: self.param_f32("snowIntensity", 0.75).clamp(0.0, 1.5),
                snow_speed: self.param_f32("snowSpeed", 0.85).clamp(0.2, 2.0),
                wind_strength: self.param_f32("windStrength", 0.18).clamp(-1.0, 1.0),
                smoke_amount: self.param_f32("smokeAmount", 0.85).clamp(0.0, 1.5),
                atmosphere_density: self.param_f32("atmosphereDensity", 0.75).clamp(0.0, 1.5),
                tree_density: self.param_f32("treeDensity", 0.80).clamp(0.0, 1.5),
                mountain_visibility: self.param_f32("mountainVisibility", 0.85).clamp(0.0, 1.0),
                icon_snow_amount: self.param_f32("iconSnowAmount", 0.90).clamp(0.0, 1.5),
                anim_speed: self.param_f32("animSpeed", 1.0).clamp(0.2, 2.0),
                quality: q,
                seed,
            };
            self.winter.sync_params(wp);
        }
        if self.is_neumorph_theme() {
            let palette = match self.param_str("palette") {
                Some("sand") => 1,
                Some("slate") => 2,
                Some("sage") => 3,
                _ => 0,
            };
            let accent = match self.param_str("accentColor") {
                Some("coral") => 1,
                Some("emerald") => 2,
                Some("amber") => 3,
                _ => 0,
            };
            let icon_style = match self.param_str("iconStyle") {
                Some("well") => 1,
                Some("minimal") => 2,
                _ => 0,
            };
            let quality = match self.param_str("quality") {
                Some("Low") => 0,
                Some("Medium") => 1,
                Some("High") => 2,
                _ => (self.param_f32("quality", 2.0).round() as i32).clamp(0, 2),
            };
            let seed = self
                .raw_params
                .get("seed")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32)
                .unwrap_or(20261118);
            let np = NeumorphParams {
                palette,
                accent,
                relief_depth: self.param_f32("reliefDepth", 1.0).clamp(0.3, 1.6),
                light_follow_cursor: self.param_bool("lightFollowCursor", false),
                wave_speed: self.param_f32("waveSpeed", 0.75).clamp(0.0, 2.5),
                tile_density: self.param_f32("tileDensity", 1.0).clamp(0.5, 1.6),
                ripple_strength: self.param_f32("rippleStrength", 1.0).clamp(0.0, 2.2),
                icon_style,
                quality,
                adaptive: if self.param_bool("adaptive", true) { 1 } else { 0 },
                seed,
            };
            self.neumorph.sync_params(np);
        }
        if self.is_papercut_theme() {
            let pcp = PapercutParams {
                adaptive: if self.param_bool("adaptive", true) { 1 } else { 0 },
                time: (self.param_f32("time", 0.0).round() as i32).clamp(0, 4),
                light: self.param_f32("light", 225.0).clamp(0.0, 360.0),
                shadow: self.param_f32("shadow", 1.0).clamp(0.0, 2.0),
                palette: (self.param_f32("palette", 0.0).round() as usize).min(3),
                grain: self.param_f32("grain", 0.50).clamp(0.0, 1.0),
                gap: self.param_f32("gap", 1.0).clamp(0.4, 2.0),
                flowers: self.param_f32("flowers", 0.60).clamp(0.0, 1.5),
                trees: if self.param_bool("trees", true) { 1 } else { 0 },
                critters: (self.param_f32("critters", 1.0).round() as usize).min(2),
                skyline: if self.param_bool("skyline", true) { 1 } else { 0 },
                frame: if self.param_bool("frame", true) { 1 } else { 0 },
                sway: self.param_f32("sway", 1.0).clamp(0.0, 2.0),
                fw: self.param_f32("fw", 16.0).clamp(6.0, 40.0),
                fstyle: (self.param_f32("fstyle", 0.0).round() as i32).clamp(0, 1),
                quality: (self.param_f32("quality", 1.0).round() as usize).min(2),
            };
            self.papercut.sync_params(pcp);
        }
        if self.is_voxelcraft_theme() {
            let vp = VoxelcraftParams {
                adaptive: if self.param_bool("adaptive", true) { 1 } else { 0 },
                biome: str_index(self, "biome", &["overworld", "cherry", "snowy", "nether"], 0) as usize,
                time_of_day: str_index(self, "timeOfDay", &["auto", "day", "sunset", "night"], 0) as usize,
                icon_style: str_index(self, "iconBlockStyle", &["island", "planks", "frame"], 0) as usize,
                block_size: self.param_f32("blockSize", 1.0).clamp(0.7, 1.5),
                cloud_density: self.param_f32("cloudDensity", 1.0).clamp(0.0, 1.6),
                weather_amount: self.param_f32("weatherAmount", 1.0).clamp(0.0, 1.8),
                critter_amount: self.param_f32("critterAmount", 1.0).clamp(0.0, 1.8),
                torch_glow: self.param_f32("torchGlow", 1.0).clamp(0.0, 1.8),
                anim_speed: self.param_f32("animSpeed", 1.0).clamp(0.2, 2.5),
                quality: str_index(self, "quality", &["Low", "Medium", "High"], 2) as usize,
                seed: self.param_f32("seed", 0.0).max(0.0) as u32,
            };
            self.voxelcraft.sync_params(vp);
        }
        if self.is_desert_theme() {
            let dp = DesertParams {
                sigma: self.param_f32("sigma", 88.0).clamp(40.0, 200.0),
                warp: self.param_f32("warp", 36.0).clamp(0.0, 80.0),
                oases: (self.param_f32("oases", 2.0).round() as i32).clamp(0, 4) as usize,
                warmth: self.param_f32("warmth", 0.78).clamp(0.0, 1.0),
                wind: self.param_f32("wind", 1.0).clamp(0.0, 2.5),
                camels: (self.param_f32("camels", 6.0).round() as i32).clamp(0, 12) as usize,
                travelers: self.param_bool("travelers", true),
                palms: (self.param_f32("palms", 10.0).round() as i32).clamp(0, 18) as usize,
                adaptive: self.param_bool("adaptive", true),
                debug: self.param_bool("debug", false),
                seed: self.param_f32("seed", 73194.0).max(0.0) as u32,
                quality: str_index(self, "quality", &["Low", "Medium", "High"], 2) as usize,
            };
            self.desert.sync_params(dp);
        }
        if self.is_claymorph_theme() {
            let pal_idx = match self.param_str("palette") {
                Some("candy") => 1,
                Some("matcha") => 2,
                Some("dusk") => 3,
                _ => 0,
            };
            let cradle_idx = match self.param_str("iconCradle") {
                Some("cloud") => 1,
                Some("ring") => 2,
                _ => 0,
            };
            let quality = match self.param_str("quality") {
                Some("Low") => 0,
                Some("Medium") => 1,
                _ => 2,
            };
            let cmp = ClaymorphParams {
                palette: pal_idx,
                puffiness: self.param_f32("puffiness", 1.0).clamp(0.4, 1.6),
                squish_strength: self.param_f32("squishStrength", 1.0).clamp(0.0, 1.8),
                blob_count: self.param_f32("blobCount", 1.0).clamp(0.0, 1.8),
                float_speed: self.param_f32("floatSpeed", 0.80).clamp(0.0, 2.0),
                cursor_repel: self.param_f32("cursorRepel", 1.0).clamp(0.0, 1.8),
                icon_cradle: cradle_idx,
                quality,
                adaptive: if self.param_bool("adaptive", true) { 1 } else { 0 },
                seed: self.param_f32("seed", 20261118.0).round() as u32,
            };
            self.claymorph.sync_params(cmp);
        }
        if self.is_neobrutalism_theme() {
            let pal_idx = match self.param_str("palette") {
                Some("acid") => 1,
                Some("zine") => 2,
                Some("dark") => 3,
                _ => 0,
            };
            let frame_idx = match self.param_str("iconFrame") {
                Some("sticker") => 1,
                Some("blueprint") => 2,
                _ => 0,
            };
            let quality = match self.param_str("quality") {
                Some("Low") => 0,
                Some("Medium") => 1,
                _ => 2,
            };
            let nbp = NbParams {
                palette: pal_idx,
                border_weight: self.param_f32("borderWeight", 3.0).clamp(1.5, 5.5),
                shadow_depth: self.param_f32("shadowDepth", 7.0).clamp(2.0, 14.0),
                shape_count: self.param_f32("shapeCount", 1.0).clamp(0.0, 1.8),
                motion_speed: self.param_f32("motionSpeed", 0.85).clamp(0.0, 2.0),
                cursor_push: self.param_f32("cursorPush", 1.0).clamp(0.0, 1.8),
                halftone: self.param_bool("halftonePattern", true),
                icon_frame: frame_idx,
                quality,
                adaptive: if self.param_bool("adaptive", true) { 1 } else { 0 },
                seed: self.param_f32("seed", 0.0).round() as u32,
            };
            self.neobrutalism.sync_params(nbp);
        }
        if self.is_liquidglass_theme() {
            let pal_idx = match self.param_str("palette") {
                Some("aurora") => 1,
                Some("prism") => 2,
                Some("obsidian") => 3,
                Some("classic") => 4,
                _ => 0,
            };
            let style_idx = match self.param_str("iconGlassStyle") {
                Some("droplet") => 1,
                Some("prism") => 2,
                _ => 0,
            };
            let quality = match self.param_str("quality") {
                Some("Low") => 0,
                Some("Medium") => 1,
                _ => 2,
            };
            let lgp = LgParams {
                palette: pal_idx,
                refraction: self.param_f32("refraction", 1.0).clamp(0.15, 1.6),
                frost_amount: self.param_f32("frostAmount", 0.65).clamp(0.0, 1.5),
                dispersion: self.param_f32("dispersion", 0.95).clamp(0.0, 1.6),
                merge_rate: self.param_f32("mergeRate", 0.55).clamp(0.0, 1.5),
                droplet_count: self.param_f32("dropletCount", 1.0).clamp(0.0, 2.0),
                flow_speed: self.param_f32("flowSpeed", 0.85).clamp(0.0, 2.0),
                cursor_lens: self.param_bool("cursorLens", true),
                icon_style: style_idx,
                quality,
                adaptive: if self.param_bool("adaptive", true) { 1 } else { 0 },
                seed: self.param_f32("seed", 0.0).round() as u32,
            };
            self.liquidglass.sync_params(lgp);
        }
        if self.is_zen_archipelago_theme() {
            // TIME_MODES = ["night", "sunset", "day"] -> 0 = night (default), 1 = sunset, 2 = day
            let tod = match self.param_str("timeOfDay") {
                Some("night") => 0,
                Some("sunset") => 1,
                Some("day") => 2,
                _ => (self.param_f32("timeOfDay", 0.0).round() as i32).clamp(0, 2) as usize,
            };
            let zap = ZenArchipelagoParams {
                adaptive: self.param_bool("adaptive", true),
                time_of_day: tod,
                koi_count: (self.param_f32("koiCount", 14.0).round() as i32).clamp(4, 30) as usize,
                lantern_count: (self.param_f32("lanternCount", 10.0).round() as i32).clamp(0, 25) as usize,
                island_margin: (self.param_f32("islandMargin", 44.0) as f64).clamp(18.0, 72.0),
                bridge_distance: (self.param_f32("bridgeDistance", 230.0) as f64).clamp(100.0, 500.0),
                wave_intensity: (self.param_f32("waveIntensity", 1.0) as f64).clamp(0.2, 2.0),
                sakura_density: (self.param_f32("sakuraDensity", 1.0) as f64).clamp(0.0, 2.0),
                fireflies: (self.param_f32("fireflies", 45.0).round() as i32).clamp(0, 100) as usize,
            };
            self.zen_archipelago.sync_params(zap);
        }
        if self.is_software_world_theme() {
            let swp = SoftwareWorldParams {
                adaptive: if self.param_bool("adaptive", true) { 1 } else { 0 },
                anim_speed: self.param_f32("animSpeed", 1.0).clamp(0.25, 2.5),
                network_activity: self.param_f32("networkActivity", 0.65).clamp(0.0, 1.0),
                connection_intensity: self.param_f32("connectionIntensity", 0.55).clamp(0.0, 1.0),
                particle_density: self.param_f32("particleDensity", 0.55).clamp(0.0, 1.0),
                code_particle_density: self.param_f32("codeParticleDensity", 0.45).clamp(0.0, 1.0),
                env_detail: self.param_f32("envDetail", 0.70).clamp(0.0, 1.0),
                quality: (self.param_f32("quality", 1.0).round() as usize).min(2),
                seed: self.param_f32("seed", 42.0).round() as i32,
            };
            self.software_world.sync_params(swp);
            if swp.adaptive != 0 && self.software_world.nodes.is_empty() && !self.icons.is_empty() {
                self.software_world.update_icons(&self.icons, true);
            }
        }
        if self.is_meadow_theme() {
            let mp = MeadowParams {
                sigma: (self.param_f32("sigma", 72.0) as f64).clamp(40.0, 200.0),
                warp: 40.0,
                edge: 10.0,
                cover: (self.param_f32("cover", 0.3) as f64).clamp(0.0, 1.0),
                flow: (self.param_f32("flow", 1.0) as f64).clamp(0.0, 3.0),
                show_boy: self.param_bool("showBoy", true),
                show_cat: self.param_bool("showCat", true),
                adaptive: self.param_bool("adaptive", true),
                seed: self.param_f32("seed", 42.0).round() as i32,
                debug: self.param_bool("debug", false),
            };
            self.meadow.sync_params(mp);
        }
        if self.is_beach_theme() {
            let bp = BeachParams {
                sigma: (self.param_f32("sigma", 85.0) as f64).clamp(40.0, 200.0),
                warp: (self.param_f32("warp", 34.0) as f64).clamp(0.0, 80.0),
                shallow: (self.param_f32("shallow", 260.0) as f64).clamp(120.0, 700.0),
                shoal: (self.param_f32("shoal", 110.0) as f64).clamp(0.0, 300.0),
                speed: 22.0,
                runup: 120.0,
                wave: 1.6,
                spacing: 70.0,
                waves: 1.0,
                grain: 1.0,
                kayaks: (self.param_f32("kayaks", 2.0).round() as i32).clamp(0, 4) as usize,
                birds: (self.param_f32("birds", 3.0).round() as i32).clamp(0, 8) as usize,
                palms: (self.param_f32("palms", 4.0).round() as i32).clamp(0, 10) as usize,
                seed: self.param_f32("seed", 42.0).round() as i32,
                debug: self.param_bool("debug", false),
            };
            self.beach.sync_params(bp);
        }
        if self.is_aurora_theme() {
            let ap = AuroraParams {
                sigma: (self.param_f32("sigma", 82.0) as f64).clamp(40.0, 200.0),
                warp: (self.param_f32("warp", 32.0) as f64).clamp(0.0, 80.0),
                shoal: (self.param_f32("shoal", 90.0) as f64).clamp(0.0, 240.0),
                aurora: (self.param_f32("aurora", 0.78) as f64).clamp(0.0, 1.0),
                flow: (self.param_f32("flow", 1.0) as f64).clamp(0.0, 3.0),
                snow: (self.param_f32("snow", 0.45) as f64).clamp(0.0, 1.0),
                pines: (self.param_f32("pines", 6.0).round() as i32).clamp(0, 12) as usize,
                lanterns: (self.param_f32("lanterns", 2.0).round() as i32).clamp(0, 6) as usize,
                adaptive: self.param_bool("adaptive", true),
                seed: self.param_f32("seed", 42.0).round() as i32,
                debug: self.param_bool("debug", false),
            };
            self.aurora.sync_params(ap);
        }
        if self.is_glade_theme() {
            let gp = GladeParams {
                sigma: (self.param_f32("sigma", 78.0) as f64).clamp(40.0, 200.0),
                warp: (self.param_f32("warp", 28.0) as f64).clamp(0.0, 80.0),
                density: (self.param_f32("density", 1.0) as f64).clamp(0.2, 1.5),
                wind: (self.param_f32("wind", 1.0) as f64).clamp(0.0, 3.0),
                birds: (self.param_f32("birds", 4.0).round() as i32).clamp(0, 10) as usize,
                adaptive: self.param_bool("adaptive", true),
                seed: self.param_f32("seed", 42.0).round() as i32,
                debug: self.param_bool("debug", false),
            };
            self.glade.sync_params(gp);
        }
        if self.is_rift_theme() {
            let rp = RiftParams {
                sigma: (self.param_f32("sigma", 82.0) as f64).clamp(40.0, 200.0),
                warp: (self.param_f32("warp", 24.0) as f64).clamp(0.0, 80.0),
                glow: (self.param_f32("glow", 0.78) as f64).clamp(0.0, 1.0),
                wind: (self.param_f32("wind", 1.0) as f64).clamp(0.0, 3.0),
                heroes: (self.param_f32("heroes", 5.0).round() as i32).clamp(0, 5) as usize,
                turrets: (self.param_f32("turrets", 4.0).round() as i32).clamp(0, 6) as usize,
                wards: (self.param_f32("wards", 4.0).round() as i32).clamp(0, 8) as usize,
                wisps: (self.param_f32("wisps", 8.0).round() as i32).clamp(0, 16) as usize,
                adaptive: self.param_bool("adaptive", true),
                seed: self.param_f32("seed", 42.0).round() as i32,
                debug: self.param_bool("debug", false),
            };
            self.rift.sync_params(rp);
        }
        if self.is_strike_theme() {
            let sp = StrikeParams {
                sigma: (self.param_f32("sigma", 82.0) as f64).clamp(40.0, 200.0),
                warp: (self.param_f32("warp", 20.0) as f64).clamp(0.0, 80.0),
                holes: (self.param_f32("holes", 1.0) as f64).clamp(0.0, 2.0),
                smoke: (self.param_f32("smoke", 0.45) as f64).clamp(0.0, 1.0),
                wind: (self.param_f32("wind", 1.0) as f64).clamp(0.0, 3.0),
                ball: (self.param_f32("ball", 1.0).round() as i32).clamp(0, 3) as usize,
                chickens: (self.param_f32("chickens", 4.0).round() as i32).clamp(0, 10) as usize,
                crates: (self.param_f32("crates", 1.0) as f64).clamp(0.2, 1.5),
                adaptive: self.param_bool("adaptive", true),
                seed: self.param_f32("seed", 42.0).round() as i32,
                debug: self.param_bool("debug", false),
            };
            self.strike.sync_params(sp);
        }
        if self.is_pocket_theme() {
            let pp = PocketParams {
                sigma: (self.param_f32("sigma", 78.0) as f64).clamp(40.0, 200.0),
                warp: (self.param_f32("warp", 22.0) as f64).clamp(0.0, 80.0),
                arrows: (self.param_f32("arrows", 0.78) as f64).clamp(0.0, 1.0),
                divisions: (self.param_f32("divisions", 12.0).round() as i32).clamp(0, 24) as usize,
                faction: (self.param_f32("faction", 0.0).round() as i32).clamp(0, 3),
                pace: (self.param_f32("pace", 1.0) as f64).clamp(0.0, 3.0),
                skirmish: (self.param_f32("skirmish", 0.65) as f64).clamp(0.0, 1.0),
                supply: (self.param_f32("supply", 0.55) as f64).clamp(0.0, 1.0),
                adaptive: self.param_bool("adaptive", true),
                seed: self.param_f32("seed", 42.0).round() as i32,
                debug: self.param_bool("debug", false),
            };
            self.pocket.sync_params(pp);
        }
        if self.is_roach_theme() {
            let rp = RoachParams {
                sigma: (self.param_f32("sigma", 78.0) as f64).clamp(40.0, 200.0),
                warp: (self.param_f32("warp", 24.0) as f64).clamp(0.0, 80.0),
                glow: (self.param_f32("glow", 0.78) as f64).clamp(0.0, 1.0),
                crowd: (self.param_f32("crowd", 12.0).round() as i32).clamp(0, 22) as usize,
                speed: (self.param_f32("speed", 1.0) as f64).clamp(0.2, 2.2),
                props: (self.param_f32("props", 0.9) as f64).clamp(0.0, 1.0),
                vibe: (self.param_f32("vibe", 0.0) as f64).clamp(0.0, 1.0),
                adaptive: self.param_bool("adaptive", true),
                seed: self.param_f32("seed", 41297.0).round() as i32,
                debug: self.param_bool("debug", false),
            };
            self.roach.sync_params(rp);
        }
        if self.is_rosebrook_theme() {
            let rp = RosebrookParams {
                sigma: (self.param_f32("sigma", 72.0) as f64).clamp(40.0, 180.0),
                stream: (self.param_f32("stream", 1.0) as f64).clamp(0.25, 1.5),
                flow: (self.param_f32("flow", 1.0) as f64).clamp(0.2, 2.2),
                sunlight: (self.param_f32("sunlight", 0.78) as f64).clamp(0.0, 1.0),
                roses: (self.param_f32("roses", 0.85) as f64).clamp(0.0, 1.0),
                petals: (self.param_f32("petals", 12.0).round() as i32).clamp(0, 24) as usize,
                breeze: (self.param_f32("breeze", 1.0) as f64).clamp(0.2, 2.0),
                adaptive: self.param_bool("adaptive", true),
                seed: self.param_f32("seed", 42.0).round() as i32,
                debug: self.param_bool("debug", false),
            };
            self.rosebrook.sync_params(rp);
        }
        if self.is_polarnight_theme() {
            let pnp = PolarNightParams {
                sigma: (self.param_f32("sigma", 90.0) as f64).clamp(40.0, 200.0),
                density: (self.param_f32("density", 0.6) as f64).clamp(0.1, 1.0),
                glow: (self.param_f32("glow", 0.75) as f64).clamp(0.1, 1.0),
                flow: (self.param_f32("flow", 1.0) as f64).clamp(0.2, 2.5),
                palette: (self.param_f32("palette", 0.0).round() as i32).clamp(0, 2) as usize,
                snow: (self.param_f32("snow", 110.0).round() as i32).clamp(0, 250) as usize,
                meteor: self.param_bool("meteor", true),
                cabin: self.param_bool("cabin", true),
                seed: self.param_f32("seed", 424242.0).round() as i32,
            };
            self.polarnight.sync_params(pnp);
        }
        if self.is_istanbul_theme() {
            self.istanbul.set_env_hour(self.env_hour);
            self.istanbul.sync_params(IstanbulParams::from_raw_params(&self.raw_params));
        }
        if self.is_solar_system_theme() {
            self.solar_system.sync_params(SolarSystemParams::from_raw_params(&self.raw_params));
        }
        if self.is_thinking_orbs_theme() {
            self.thinking_orbs.sync_params(ThinkingOrbsParams::from_raw_params(&self.raw_params));
        }
        if self.is_ai_mascots_theme() {
            self.ai_mascots.sync_params(AiMascotsParams::from_raw_params(&self.raw_params));
        }
        if self.is_cat_shore_theme() {
            self.cat_shore.sync_params(CatShoreParams::from_raw_params(&self.raw_params));
        }
        if self.is_persephone_theme() {
            self.persephone.sync_params(PersephoneParams::from_raw_params(&self.raw_params));
        }
        if self.is_eye_within_words_theme() {
            self.eye_within_words
                .sync_params(EyeWithinWordsParams::from_raw_params(&self.raw_params));
        }
        if self.is_cosmic_eye_theme() {
            self.cosmic_eye
                .sync_params(CosmicEyeParams::from_raw_params(&self.raw_params));
        }
        if self.is_ascii_clownfish_theme() {
            self.ascii_clownfish
                .sync_params(AsciiLabParams::from_raw_params(&self.raw_params));
        }
        if self.is_ascii_jellyfish_theme() {
            self.ascii_jellyfish
                .sync_params(AsciiLabParams::from_raw_params(&self.raw_params));
        }
        if self.is_ascii_shark_theme() {
            self.ascii_shark
                .sync_params(AsciiLabParams::from_raw_params(&self.raw_params));
        }
        if self.is_ascii_lotus_theme() {
            self.ascii_lotus
                .sync_params(AsciiLabParams::from_raw_params(&self.raw_params));
        }
        if self.is_ascii_cat_knight_theme() {
            self.ascii_cat_knight
                .sync_params(AsciiCatKnightParams::from_raw_params(&self.raw_params));
        }
        if self.is_turkish_flag_theme() {
            self.turkish_flag
                .sync_params(TurkishFlagParams::from_raw_params(&self.raw_params));
        }
        if self.is_lull_focus_theme() {
            self.lull_focus
                .sync_params(LullFocusParams::from_raw_params(&self.raw_params));
        }
        if self.is_lily_theme() {
            self.lily
                .sync_params(LilyParams::from_raw_params(&self.raw_params));
        }
        if self.is_lavalamp_theme() {
            self.lavalamp
                .sync_params(LavaLampParams::from_raw_params(&self.raw_params));
        }
        self.recompute_layout();
        if self.is_solar_system_theme() {
            self.emit_ui_rects();
        }
    }

    fn rebuild_effective_icons(&mut self) {
        if self.icon_islands {
            let (rects, names) = crate::icon_islands::cluster_icons_with_names(
                &self.icons,
                &self.icon_names,
                self.icon_islands_gap,
            );
            self.effective_icons = rects;
            self.effective_icon_names = names;
        } else {
            self.effective_icons = self.icons.clone();
            self.effective_icon_names = self.icon_names.clone();
        }
    }

    fn push_icons_to_all_themes(&mut self, vis: bool) {
        self.rebuild_effective_icons();
        self.quiet_snow.set_icons(&self.effective_icons);
        self.desert.set_icons(&self.effective_icons, vis);
        self.software_world.update_icons(&self.effective_icons, vis);
        self.meadow.set_icons(&self.effective_icons, vis);
        self.beach.set_icons(&self.effective_icons, vis);
        self.aurora.set_icons(&self.effective_icons, vis);
        self.glade.set_icons(&self.effective_icons, vis);
        self.rift.set_icons(&self.effective_icons, vis);
        self.strike.set_icons(&self.effective_icons, vis);
        self.pocket.set_icons(&self.effective_icons, &self.effective_icon_names, vis);
        self.roach.set_icons(&self.effective_icons, vis);
        self.rosebrook.set_icons(&self.effective_icons, vis);
        self.polarnight.set_icons(&self.effective_icons, vis);
        self.winter.set_icons(&self.effective_icons, &self.effective_icon_names, vis);
        if self.is_neumorph_theme() {
            let rects: Vec<Rect> = if vis {
                self.effective_icons.clone()
            } else {
                Vec::new()
            };
            self.neumorph.sync_incoming_icons(&rects);
        }
        self.claymorph.sync_incoming_icons(&self.effective_icons);
        self.neobrutalism.sync_incoming_icons(&self.effective_icons);
        self.liquidglass.sync_incoming_icons(&self.effective_icons);
        self.zen_archipelago.set_icons(&self.effective_icons, vis);
        self.istanbul.set_icons(&self.effective_icons, vis);
        self.solar_system.set_icons(&self.icons, &self.icon_names, vis);
        self.thinking_orbs.set_icons(&self.effective_icons, vis);
        self.ai_mascots.set_icons(&self.effective_icons, &self.effective_icon_names, vis);
        self.cat_shore.set_icons(&self.effective_icons, vis);
        self.persephone.set_icons(&self.effective_icons, vis);
        self.eye_within_words.set_icons(&self.effective_icons, vis);
        self.cosmic_eye.set_icons(&self.effective_icons, vis);
        self.ascii_clownfish.set_icons(&self.effective_icons, vis);
        self.ascii_jellyfish.set_icons(&self.effective_icons, vis);
        self.ascii_shark.set_icons(&self.effective_icons, vis);
        self.ascii_lotus.set_icons(&self.effective_icons, vis);
        self.ascii_cat_knight.set_icons(&self.effective_icons, vis);
        self.turkish_flag.set_icons(&self.effective_icons, vis);
        self.lull_focus.set_icons(&self.effective_icons, vis);
        self.lily.set_icons(&self.effective_icons, vis);
        self.lavalamp.set_icons(&self.effective_icons, vis);
        if self.is_lull_focus_theme() || self.is_solar_system_theme() {
            self.emit_ui_rects();
        }
    }

    pub fn step(&mut self, dt: f32) {
        if let Some(due) = self.save_due {
            if Instant::now() >= due {
                self.save_due = None;
                self.save_persisted();
            }
        }
        self.last_dt = dt.clamp(0.0, 0.08);
        self.sim_time += dt * self.params.motion;
        self.caret_blink = (self.caret_blink + dt) % 1.06;
        if dt > 0.001 {
            let inst_fps = (1.0 / dt).clamp(1.0, 240.0);
            self.fps_smooth = self.fps_smooth * 0.9 + inst_fps * 0.1;
        }
        self.audio.step(dt);
        let playing = self.media.active && self.media.playing;
        let audio_boost = if self.audio.is_active() {
            self.audio.level() * 3.8 + self.audio.beat() * 2.2
        } else {
            0.0
        };
        let target_amp = (if playing { 3.2 } else { 0.0 }) + audio_boost;
        self.media.wave_amp += (target_amp - self.media.wave_amp) * (dt * 8.0).min(1.0);
        let target_morph = if playing { 1.0 } else { 0.0 };
        self.media.play_morph += (target_morph - self.media.play_morph) * (dt * 11.0).min(1.0);
        if playing || self.audio.is_active() {
            self.media.wave_phase += dt * (4.2 + self.audio.beat() * 2.5);
            if playing && !self.media.has_art_tex {
                self.media.art_angle += dt * 0.35;
            }
        }
        let clock_hov = self.pointer_active && self.rect_clock.contains(self.pointer_x, self.pointer_y);
        let target_ch = if clock_hov { 1.0 } else { 0.0 };
        self.clock_hover_alpha += (target_ch - self.clock_hover_alpha) * (dt * 10.0).min(1.0);

        if self.pomo_running && self.pomo_left_sec > 0.0 {
            self.pomo_left_sec -= dt;
            if self.pomo_left_sec <= 0.0 {
                self.pomo_running = false;
                self.pomo_break = !self.pomo_break;
                self.pomo_left_sec = if self.pomo_break { 5.0 * 60.0 } else { 25.0 * 60.0 };
            }
        }

        if self.is_studio_glass_theme() {
            let cw = self.css_w();
            let ch = self.css_h();
            let px = self.pointer_x;
            let py = self.pointer_y;
            let pa = self.pointer_active;
            self.studio.step(dt, px, py, pa, cw, ch);
        }
        if self.is_quiet_snow_theme() {
            self.quiet_snow.set_low_mode(self.low_mode);
            self.quiet_snow.step(dt);
        }
        if self.is_papercut_theme() {
            self.papercut.step(dt, &self.effective_icons);
        }
        if self.is_voxelcraft_theme() {
            let px = self.pointer_x;
            let py = self.pointer_y;
            let pa = self.pointer_active;
            let icons = &self.effective_icons;
            self.voxelcraft.set_icons(icons, true);
            self.voxelcraft.step(dt, (px, py, pa));
        }
        if self.is_desert_theme() {
            self.desert.step(dt);
        }
        if self.is_claymorph_theme() {
            let px = self.pointer_x;
            let py = self.pointer_y;
            let pa = self.pointer_active;
            let pd = self.claymorph.pointer_down;
            self.claymorph.step(dt, &self.effective_icons, (px, py, pa, pd));
        }
        if self.is_neobrutalism_theme() {
            let px = self.pointer_x;
            let py = self.pointer_y;
            let pa = self.pointer_active;
            let pd = self.neobrutalism.pointer_down;
            self.neobrutalism.step(dt, &self.effective_icons, (px, py, pa, pd));
        }
        if self.is_liquidglass_theme() {
            self.liquidglass.step(dt, &self.effective_icons);
        }
        if self.is_zen_archipelago_theme() {
            self.zen_archipelago.step(dt);
        }
        if self.is_software_world_theme() {
            self.software_world.step(dt);
        }
        if self.is_meadow_theme() {
            self.meadow.step(dt);
        }
        if self.is_beach_theme() {
            self.beach.step(dt);
        }
        if self.is_aurora_theme() {
            self.aurora.step(dt);
        }
        if self.is_glade_theme() {
            self.glade.step(dt);
        }
        if self.is_rift_theme() {
            self.rift.step(dt);
        }
        if self.is_strike_theme() {
            self.strike.step(dt);
        }
        if self.is_pocket_theme() {
            self.pocket.step(dt);
        }
        if self.is_roach_theme() {
            self.roach.step(dt);
        }
        if self.is_rosebrook_theme() {
            self.rosebrook.step(dt as f64);
        }
        if self.is_polarnight_theme() {
            self.polarnight.step(dt);
        }
        if self.is_winter_theme() {
            self.winter.set_low_mode(self.low_mode);
            self.winter.step(dt);
        }
        if self.is_neumorph_theme() {
            self.neumorph.set_low_mode(self.low_mode);
            self.neumorph.step(dt);
        }
        if self.is_istanbul_theme() {
            self.istanbul.step(dt);
        }
        if self.is_solar_system_theme() {
            self.solar_system.set_low_mode(self.low_mode);
            self.solar_system.step(dt);
            if let Some(ev) = self.solar_system.poll_move_icons_json(dt, self.dpi_scale) {
                self.outbox.retain(|m| !m.contains("\"t\":\"moveIcons\""));
                self.outbox.push_back(ev);
            }
        }
        if self.is_thinking_orbs_theme() {
            self.thinking_orbs.set_low_mode(self.low_mode);
            self.thinking_orbs.step(dt);
        }
        if self.is_ai_mascots_theme() {
            self.ai_mascots.set_low_mode(self.low_mode);
            self.ai_mascots.step(dt);
        }
        if self.is_cat_shore_theme() {
            let was_open = self.cat_shore.is_notch_expanded();
            self.cat_shore.set_low_mode(self.low_mode);
            self.cat_shore.step(dt);
            for ev in self.cat_shore.drain_events() {
                self.outbox.push_back(ev);
            }
            if self.cat_shore.is_notch_expanded() != was_open {
                self.emit_ui_rects();
            }
        }
        if self.is_persephone_theme() {
            self.persephone.set_low_mode(self.low_mode);
            self.persephone.step(dt);
        }
        if self.is_eye_within_words_theme() {
            self.eye_within_words.set_low_mode(self.low_mode);
            self.eye_within_words.step(dt);
        }
        if self.is_cosmic_eye_theme() {
            self.cosmic_eye.set_low_mode(self.low_mode);
            self.cosmic_eye.step(dt);
        }
        if self.is_ascii_clownfish_theme() {
            self.ascii_clownfish.set_low_mode(self.low_mode);
            self.ascii_clownfish.step(dt);
        }
        if self.is_ascii_jellyfish_theme() {
            self.ascii_jellyfish.set_low_mode(self.low_mode);
            self.ascii_jellyfish.step(dt);
        }
        if self.is_ascii_shark_theme() {
            self.ascii_shark.set_low_mode(self.low_mode);
            self.ascii_shark.step(dt);
        }
        if self.is_ascii_lotus_theme() {
            self.ascii_lotus.set_low_mode(self.low_mode);
            self.ascii_lotus.step(dt);
        }
        if self.is_ascii_cat_knight_theme() {
            self.ascii_cat_knight.set_low_mode(self.low_mode);
            self.ascii_cat_knight.step(dt);
        }
        if self.is_turkish_flag_theme() {
            self.turkish_flag.set_low_mode(self.low_mode);
            self.turkish_flag.set_env_hour(self.env_hour);
            self.turkish_flag.step(dt);
        }
        if self.is_lull_focus_theme() {
            self.lull_focus.set_low_mode(self.low_mode);
            self.lull_focus.set_env_hour(self.env_hour);
            let a_lvl = if self.audio.is_active() { self.audio.level() } else { 0.0 };
            self.lull_focus.step(dt, a_lvl, playing, self.media.active);
            for ev in self.lull_focus.drain_events() {
                self.outbox.push_back(ev);
            }
        }
        if self.is_lily_theme() {
            self.lily.set_low_mode(self.low_mode);
            self.lily.step(dt);
        }
        if self.is_lavalamp_theme() {
            self.lavalamp.set_low_mode(self.low_mode);
            self.lavalamp.step(dt);
        }
    }
}
