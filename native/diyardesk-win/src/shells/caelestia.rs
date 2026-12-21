//! Pure Rust Caelestia Material You Desktop Shell (`--ui-shell caelestia`):
//! 52px Left Material 3 Rail + 14px Concave Inner Screen Corner Fillets +
//! 4-point Star OS Logo, Elongating Workspaces Capsule, Center Running-Windows Capsule,
//! Stacked HH/MM Clock Capsule, Vector Status Icons Capsule (Volume/Wi-Fi/CPU),
//! and Slide-Out Material 3 Drawers (Dashboard with exact Bezier BongoCat & 3 Circular Arc Gauges,
//! Launcher, Utilities with 8 M3 tonal schemes & HyprGaps, Session).

use crate::bridges::{MediaBridge, SystemBridge};
use crate::i18n::I18n;
use crate::ipc::send_ipc_request;
use crate::memory::{trim_working_set, IdleReclaim, ReclaimStep};
use crate::profile::InstallProfile;
use crate::settings::Settings;
use crate::shells::app_dock::{AppDock, DockAction, DockConfig, DockStyle};
use crate::shells::icons::{self, BongoCatVisual};
use crate::shells::launcher::{
    activate_shell_window, capture_other_foreground, consume_quick_fkey, eval_math,
    is_foreground_fullscreen, restore_foreground_window, shell_execute_open, AppIconCache,
    LauncherKeyMode, SuperKeyHook, LAUNCHER_KEY_PRESETS,
};
use crate::shells::palettes::{CaelestiaPalette, CAELESTIA_SCHEMES};
use crate::shells::panel::{self, PanelTheme, RofiLead};
use crate::shells::radios::{QuickFlyout, RadioKind};
use crate::shells::sys::{
    focus_window, list_running_windows, primary_monitor, run_power_action, system_drive_usage_pct,
    AppBarEdge, AppIndexer, HyprGapsManager, RegionPart, RunningWindow, ShellAudioController,
    ShellDock, ShellTaskbarController,
};
use crate::shells::workspace::{
    pointer_over_rect, WorkspaceController, WS_HOTKEY_PRESETS, WS_TRANSITION_STYLES,
};
use crate::themes;
use crate::ui_settings::{decode_thumb_image, install_system_fonts};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, Pos2, Rect,
    RichText, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use jiff::Zoned;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const RAIL_WIDTH: f32 = 52.0;
const FILLET_RAD: f32 = 16.0;
const EXPANDED_VP_W: f32 = 496.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaelestiaDrawer {
    None,
    Dashboard,
    Launcher,
    Utilities,
    Session,
}

/// Interactive & audio-reactive exact Bezier BongoCat state (ported from `CaelestiaBongoCat.cs`).
struct BongoCatState {
    left_paw_down: bool,
    right_paw_down: bool,
    last_paw_left: bool,
    release_at: Option<Instant>,
    last_beat: Instant,
    last_frame: Instant,
    start: Instant,
    tap_count: u64,
    smooth_peak: f32,
    bounce: f32,
    tilt_deg: f32,
    burst_left: f32,
    burst_right: f32,
    note_progress: f32,
}

impl BongoCatState {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            left_paw_down: false,
            right_paw_down: false,
            last_paw_left: false,
            release_at: None,
            last_beat: now,
            last_frame: now,
            start: now,
            tap_count: 0,
            smooth_peak: 0.0,
            bounce: 0.0,
            tilt_deg: 0.0,
            burst_left: 0.0,
            burst_right: 0.0,
            note_progress: -1.0,
        }
    }

    fn trigger_tap(&mut self, both: bool) {
        self.tap_count += 1;
        if both {
            self.left_paw_down = true;
            self.right_paw_down = true;
            self.burst_left = 1.0;
            self.burst_right = 1.0;
            self.bounce = 1.0;
            self.tilt_deg = 0.0;
        } else if self.last_paw_left {
            self.left_paw_down = false;
            self.right_paw_down = true;
            self.last_paw_left = false;
            self.burst_right = 1.0;
            self.bounce = 0.72;
            self.tilt_deg = 4.2;
        } else {
            self.left_paw_down = true;
            self.right_paw_down = false;
            self.last_paw_left = true;
            self.burst_left = 1.0;
            self.bounce = 0.72;
            self.tilt_deg = -4.2;
        }
        self.note_progress = 0.0;
        self.release_at = Some(Instant::now() + Duration::from_millis(125));
    }

    fn feed_audio(&mut self, peak: f32) {
        let dt = self.last_frame.elapsed().as_secs_f32().clamp(0.004, 0.12);
        self.last_frame = Instant::now();

        self.smooth_peak = self.smooth_peak * 0.72 + peak * 0.28;
        if peak > 0.14 && self.last_beat.elapsed() >= Duration::from_millis(155) {
            self.last_beat = Instant::now();
            self.trigger_tap(peak > 0.65);
        }
        if let Some(rel) = self.release_at {
            if Instant::now() >= rel {
                self.left_paw_down = false;
                self.right_paw_down = false;
                self.release_at = None;
            }
        }
        // Smooth spring decay for bounce, tilt, slap impact bursts, and floating ♪ note
        let decay = (-dt * 11.0).exp();
        self.bounce *= decay;
        self.tilt_deg *= (-dt * 9.0).exp();
        self.burst_left = (self.burst_left - dt * 4.5).max(0.0);
        self.burst_right = (self.burst_right - dt * 4.5).max(0.0);
        if self.note_progress >= 0.0 {
            self.note_progress += dt * 1.15;
            if self.note_progress >= 1.0 {
                self.note_progress = -1.0;
            }
        }
    }

    fn blink_amount(&self) -> f32 {
        let t = self.start.elapsed().as_secs_f32() % 3.6;
        if (3.42..=3.58).contains(&t) {
            let u = (t - 3.42) / 0.16;
            (u * std::f32::consts::PI).sin()
        } else {
            0.0
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui, pal: &CaelestiaPalette, size: Vec2) {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if resp.clicked() {
            self.trigger_tap(false);
        }
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(16), pal.surface_low);
        p.rect_stroke(
            rect,
            CornerRadius::same(16),
            Stroke::new(1.0_f32, pal.outline_variant.gamma_multiply(0.75)),
            StrokeKind::Inside,
        );
        let vis = BongoCatVisual {
            left_paw_down: self.left_paw_down,
            right_paw_down: self.right_paw_down,
            bounce: (self.bounce + self.smooth_peak * 0.45).clamp(0.0, 1.0),
            tilt_deg: self.tilt_deg,
            blink: self.blink_amount(),
            burst_left_alpha: self.burst_left,
            burst_right_alpha: self.burst_right,
            note_progress: self.note_progress,
        };
        icons::draw_bongo_cat(p, rect.shrink(6.0), pal, &vis);
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Click to tap BongoCat!");
    }
}

struct CaelestiaShellApp {
    resources_dir: PathBuf,
    profile: InstallProfile,
    pipe_name: String,
    settings: Settings,
    i18n: I18n,
    pal: CaelestiaPalette,
    scheme_id: String,
    hypr_gaps_on: bool,
    hypr_auto_tile: bool,
    outer_gap_px: i32,
    inner_gap_px: i32,

    active_drawer: CaelestiaDrawer,
    ws: WorkspaceController,
    super_key: SuperKeyHook,
    launcher_query: String,
    launcher_selected: usize,
    all_themes: Vec<Value>,
    thumbs: HashMap<String, Option<TextureHandle>>,
    app_icons: AppIconCache,
    /// Drops `thumbs` / `app_icons` once every panel has been closed a while.
    reclaim: IdleReclaim,
    bongo: BongoCatState,

    audio: ShellAudioController,
    taskbar: ShellTaskbarController,
    dock: ShellDock,
    hypr_gaps: HyprGapsManager,
    sys_bridge: SystemBridge,
    media_bridge: MediaBridge,
    apps: AppIndexer,

    vol_scalar: f32,
    vol_muted: bool,
    cpu_pct: f32,
    ram_pct: f32,
    disk_pct: f32,
    media_title: String,
    media_artist: String,
    media_source: String,
    media_playing: bool,
    media_art_key: String,
    media_art_tex: Option<TextureHandle>,
    running_wins: Vec<RunningWindow>,
    app_dock: AppDock,
    /// Windows Wi-Fi quick settings flyout opened from the rail's Wi-Fi icon.
    quick_flyout: QuickFlyout,
    last_telem: Instant,
    last_gaps: Instant,
    last_vp_size: Vec2,
    current_theme: String,
    focus_search: bool,
    need_activate: bool,
    prev_fg_hwnd: Option<isize>,
    last_fs_check: Instant,
    panel_opened_at: Instant,
    was_focused_open: bool,
}

impl CaelestiaShellApp {
    fn new(cc: &eframe::CreationContext<'_>, resources_dir: PathBuf) -> Self {
        install_system_fonts(&cc.egui_ctx);
        let profile = InstallProfile::current().clone();
        let pipe_name = profile.ipc_pipe_name();
        let settings = Settings::load_from(&profile.settings_file());
        let current_theme = settings.theme.clone();
        let i18n = I18n::load(&resources_dir, &settings.lang);

        let scheme_id = extra_str(&settings, "caelestiaScheme", "caelestia");
        let hypr_gaps_on = extra_bool(&settings, "caelestiaHyprGaps", false);
        let hypr_auto_tile = extra_bool(&settings, "caelestiaHyprAutoTile", false);
        let outer_gap_px = extra_i32(&settings, "caelestiaHyprOuterGap", 14).clamp(0, 48);
        let inner_gap_px = extra_i32(&settings, "caelestiaHyprInnerGap", 10).clamp(0, 32);
        let hide_tb = extra_bool(&settings, "caelestiaHideTaskbar", false);
        // Off by default: Caelestia lists open apps on its rail; the dock is optional.
        let app_dock = AppDock::new(
            DockConfig {
                show: extra_bool(&settings, "caelestiaShowDock", false),
                autohide: extra_bool(&settings, "caelestiaDockAutohide", false),
                smart_hide: extra_bool(&settings, "caelestiaDockSmartHide", true),
            },
            &extra_str(&settings, "caelestiaPinnedApps", ""),
        );
        let ws_hotkey = extra_str(&settings, "caelestiaWsHotkey", "alt");
        let ws_transition = extra_str(
            &settings,
            "caelestiaWsTransition",
            &extra_str(&settings, "ml4wWsTransition", "slide"),
        );
        let ws = WorkspaceController::new(&ws_hotkey, &ws_transition, Some(cc.egui_ctx.clone()));
        let launcher_mode =
            LauncherKeyMode::parse(&extra_str(&settings, "caelestiaLauncherKey", "alt"));
        let super_key = SuperKeyHook::start(launcher_mode, Some(cc.egui_ctx.clone()));

        let pal = CaelestiaPalette::get_by_id(&scheme_id, Color32::from_rgb(255, 176, 202));
        let mut taskbar = ShellTaskbarController::new();
        taskbar.set_hidden(hide_tb);

        let all_themes = themes::load_all_themes(&resources_dir, &profile.themes_dir());
        let mon = primary_monitor();
        let scale = mon.dpi_scale.max(0.5);
        let tb_h = if hide_tb { 0.0 } else { 48.0 };
        let initial_vp = Vec2::new(
            ((mon.width() as f32) / scale - 1.0).max(EXPANDED_VP_W),
            ((mon.height() as f32) / scale - tb_h).max(400.0),
        );
        Self {
            resources_dir,
            profile,
            pipe_name,
            settings,
            i18n,
            pal,
            scheme_id,
            hypr_gaps_on,
            hypr_auto_tile,
            outer_gap_px,
            inner_gap_px,
            active_drawer: CaelestiaDrawer::None,
            ws,
            super_key,
            launcher_query: String::new(),
            launcher_selected: 0,
            all_themes,
            thumbs: HashMap::new(),
            app_icons: AppIconCache::new(),
            reclaim: IdleReclaim::default(),
            bongo: BongoCatState::new(),
            audio: ShellAudioController::new(),
            taskbar,
            dock: ShellDock::new(),
            hypr_gaps: HyprGapsManager::new(),
            sys_bridge: SystemBridge::new(),
            media_bridge: MediaBridge::new(),
            apps: AppIndexer::scan(),
            vol_scalar: 0.5,
            vol_muted: false,
            cpu_pct: 0.0,
            ram_pct: 0.0,
            disk_pct: system_drive_usage_pct(),
            media_title: String::new(),
            media_artist: String::new(),
            media_source: String::new(),
            media_playing: false,
            media_art_key: String::new(),
            media_art_tex: None,
            running_wins: Vec::new(),
            app_dock,
            quick_flyout: QuickFlyout::default(),
            last_telem: Instant::now() - Duration::from_secs(10),
            last_gaps: Instant::now() - Duration::from_secs(10),
            last_vp_size: initial_vp,
            current_theme,
            focus_search: false,
            need_activate: false,
            prev_fg_hwnd: None,
            last_fs_check: Instant::now() - Duration::from_secs(2),
            panel_opened_at: Instant::now(),
            was_focused_open: false,
        }
    }

    fn save_extra(&mut self, key: &str, val: Value) {
        self.settings.extra.insert(key.to_string(), val.clone());
        let _ = send_ipc_request(
            &self.pipe_name,
            &json!({ "cmd": "set-setting", "key": key, "value": val }),
            500,
        );
    }

    fn set_scheme(&mut self, id: &str) {
        self.scheme_id = id.to_string();
        self.pal = CaelestiaPalette::get_by_id(&self.scheme_id, Color32::from_rgb(255, 176, 202));
        self.save_extra("caelestiaScheme", json!(self.scheme_id));
    }

    fn toggle_drawer(&mut self, d: CaelestiaDrawer) {
        self.active_drawer = if self.active_drawer == d {
            CaelestiaDrawer::None
        } else {
            self.panel_opened_at = Instant::now();
            self.was_focused_open = false;
            d
        };
        if self.active_drawer == CaelestiaDrawer::Launcher {
            self.launcher_query.clear();
            self.launcher_selected = 0;
            self.focus_search = true;
            self.need_activate = true;
        } else {
            self.focus_search = false;
            self.need_activate = false;
        }
    }

    /// Constant full-monitor transparent viewport (1 pt shy of full width so DWM never treats it
    /// as fullscreen); `SetWindowRgn` clips strictly to the 52px rail (+ open drawer/Rofi modal)
    /// and concave fillets, so opening drawers NEVER resizes the WGL surface or blinks the rail.
    fn sync_viewport_size(&mut self, ctx: &egui::Context) {
        let mon = primary_monitor();
        let scale = mon.dpi_scale.max(0.5);
        let tb_h = if self.taskbar.is_hidden() { 0.0 } else { 48.0 };
        let want = Vec2::new(
            ((mon.width() as f32) / scale - 1.0).max(EXPANDED_VP_W),
            ((mon.height() as f32) / scale - tb_h).max(400.0),
        );
        if (want.x - self.last_vp_size.x).abs() > 1.0 || (want.y - self.last_vp_size.y).abs() > 1.0
        {
            self.last_vp_size = want;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
        }
        self.dock.keep_size(
            (want.x * scale).round() as i32,
            (want.y * scale).round() as i32,
        );
    }

    fn poll_telemetry(&mut self, ctx: &egui::Context) {
        let peak = self.sys_bridge.sample_audio_peak();
        self.bongo.feed_audio(peak);

        if self.last_telem.elapsed() < Duration::from_millis(650) {
            return;
        }
        self.last_telem = Instant::now();
        let (v, m) = self.audio.get_volume_and_mute();
        self.vol_scalar = v;
        self.vol_muted = m;
        if let Ok(st) = serde_json::from_str::<Value>(&self.sys_bridge.sample_stats_json()) {
            self.cpu_pct = st["cpu"].as_f64().unwrap_or(0.0) as f32;
            self.ram_pct = st["ram"].as_f64().unwrap_or(0.0) as f32;
        }
        self.disk_pct = system_drive_usage_pct();
        let snap = self.media_bridge.snapshot();
        self.media_playing = snap.playing;
        self.media_title = snap.title;
        self.media_artist = snap.artist;
        self.media_source = snap.source;
        if self.media_art_key != snap.art_key {
            self.media_art_key = snap.art_key;
            self.media_art_tex = snap
                .art_bytes
                .as_deref()
                .and_then(|b| panel::decode_media_art(b, 64, false))
                .map(|img| ctx.load_texture("cae_media_art", img, TextureOptions::LINEAR));
        }
        self.running_wins = list_running_windows(std::process::id(), 10);
    }

    fn get_thumb(&mut self, ctx: &egui::Context, theme: &Value) -> Option<TextureHandle> {
        let id = theme.get("id").and_then(|v| v.as_str())?.to_string();
        if let Some(hit) = self.thumbs.get(&id) {
            return hit.clone();
        }
        let tex =
            themes::resolve_thumb_path(&self.resources_dir, &self.profile.themes_dir(), theme)
                .and_then(|p| decode_thumb_image(&p, 200))
                .map(|img| ctx.load_texture(format!("cae_{}", id), img, TextureOptions::LINEAR));
        self.thumbs.insert(id, tex.clone());
        tex
    }

    /// Panel textures (theme thumbnails, launcher app icons) are only drawn while a panel is
    /// open: free them a few seconds after the last one closes, then trim the working set.
    fn reclaim_memory(&mut self, ctx: &egui::Context, panel_open: bool) {
        let now = Instant::now();
        match self.reclaim.poll(panel_open, now) {
            ReclaimStep::Release => {
                self.thumbs.clear();
                self.thumbs.shrink_to_fit();
                self.app_icons.clear();
                ctx.request_repaint();
            }
            ReclaimStep::Trim => trim_working_set(),
            ReclaimStep::Idle => {}
        }
        if let Some(wait) = self.reclaim.wake_in(now) {
            ctx.request_repaint_after(wait);
        }
    }
}

impl eframe::App for CaelestiaShellApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.dock.tick(true, AppBarEdge::Left, RAIL_WIDTH);
        self.quick_flyout.track();
        self.reclaim_memory(ctx, self.active_drawer != CaelestiaDrawer::None);
        let sh_hwnd = self.dock.hwnd();
        if self.ws.poll(sh_hwnd) {
            ctx.request_repaint();
        }
        if self.last_fs_check.elapsed() >= Duration::from_millis(250) {
            self.last_fs_check = Instant::now();
            self.super_key
                .set_paused(is_foreground_fullscreen(std::process::id()));
            self.taskbar.enforce_hidden();
        }
        if self.super_key.poll_triggered() {
            if self.active_drawer != CaelestiaDrawer::Launcher {
                self.prev_fg_hwnd = capture_other_foreground(std::process::id());
            }
            self.toggle_drawer(CaelestiaDrawer::Launcher);
            if self.active_drawer == CaelestiaDrawer::Launcher {
                activate_shell_window(sh_hwnd);
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else {
                restore_foreground_window(self.prev_fg_hwnd.take());
            }
            ctx.request_repaint();
        }
        if self.need_activate && self.active_drawer == CaelestiaDrawer::Launcher {
            if ctx.input(|i| i.focused)
                || self.panel_opened_at.elapsed() > Duration::from_millis(250)
            {
                self.need_activate = false;
            } else {
                activate_shell_window(sh_hwnd);
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
            }
        }
        self.poll_telemetry(ctx);
        if self.last_gaps.elapsed() >= Duration::from_millis(650) {
            self.last_gaps = Instant::now();
            self.hypr_gaps.tick(
                self.hypr_gaps_on,
                self.hypr_auto_tile,
                self.outer_gap_px,
                self.inner_gap_px,
                0,
                if self.taskbar.is_hidden() { 0 } else { 48 },
                RAIL_WIDTH as i32 + 2,
                0,
                false,
            );
        }

        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.active_drawer != CaelestiaDrawer::None
        {
            let was_launcher = self.active_drawer == CaelestiaDrawer::Launcher;
            self.active_drawer = CaelestiaDrawer::None;
            if was_launcher {
                restore_foreground_window(self.prev_fg_hwnd.take());
            }
        }
        self.sync_viewport_size(ctx);
        let interval = if self.active_drawer == CaelestiaDrawer::Dashboard {
            Duration::from_millis(33)
        } else {
            Duration::from_millis(250)
        };
        ctx.request_repaint_after(interval);

        let pal = self.pal.clone();
        let screen = ctx.screen_rect();
        let rail_rect = Rect::from_min_max(
            screen.min,
            Pos2::new(screen.left() + RAIL_WIDTH, screen.bottom()),
        );

        // Clip the Win32 window strictly to the 52px rail (+ side drawer OR centered Rofi launcher)
        // + concave fillets so zero opaque black strip ever appears!
        let side_drawer_open = !matches!(
            self.active_drawer,
            CaelestiaDrawer::None | CaelestiaDrawer::Launcher
        );
        let drawer_w = EXPANDED_VP_W.min(screen.width());
        let solid_w = if side_drawer_open {
            (drawer_w - FILLET_RAD).max(RAIL_WIDTH)
        } else {
            RAIL_WIDTH
        };
        let solid_wi = solid_w.round() as i32;
        let hi = screen.height().round() as i32;
        let ri = FILLET_RAD.round() as i32;
        let mut rgn_parts = vec![
            RegionPart::Rect(0, 0, solid_wi, hi),
            RegionPart::ConcaveFillet(solid_wi, 0, ri, 0),
            RegionPart::ConcaveFillet(solid_wi, (hi - ri).max(0), ri, 3),
        ];

        let mut rofi_bounds: Option<Rect> = None;
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                // 1. Paint solid 52px Material 3 left rail surface + 14px concave fillets
                let fillet_x = if side_drawer_open {
                    (screen.left() + drawer_w - FILLET_RAD).max(rail_rect.right())
                } else {
                    rail_rect.right()
                };
                {
                    let p = ui.painter();
                    p.rect_filled(rail_rect, CornerRadius::ZERO, pal.surface);
                    icons::draw_concave_corner(
                        p,
                        Rect::from_min_size(
                            Pos2::new(fillet_x, screen.top()),
                            Vec2::splat(FILLET_RAD),
                        ),
                        0,
                        pal.surface,
                    );
                    icons::draw_concave_corner(
                        p,
                        Rect::from_min_size(
                            Pos2::new(fillet_x, screen.bottom() - FILLET_RAD),
                            Vec2::splat(FILLET_RAD),
                        ),
                        3,
                        pal.surface,
                    );
                }

                // 2. Populate the 52px Material 3 Left Rail (strictly centered, zero dead void)
                self.render_left_rail(ctx, ui, rail_rect, &pal);

                // 3a. Centered Linux Rofi / Caelestia Material 3 Launcher Overlay
                if self.active_drawer == CaelestiaDrawer::Launcher {
                    if screen.width() < 540.0 {
                        ctx.request_repaint();
                    } else {
                        let theme = PanelTheme::caelestia(&pal);
                        let rofi = panel::rofi_rect(screen, 640.0, 512.0);
                        rofi_bounds = Some(rofi);
                        rgn_parts.push(RegionPart::RoundRect(
                            rofi.left().round() as i32,
                            rofi.top().round() as i32,
                            rofi.width().round() as i32,
                            rofi.height().round() as i32,
                            18,
                        ));
                        egui::Area::new(egui::Id::new("cae_rofi_launcher"))
                            .order(egui::Order::Foreground)
                            .fixed_pos(rofi.min)
                            .show(ctx, |ui| {
                                let p = ui.painter();
                                let rad = CornerRadius::same(18);
                                p.rect_filled(rofi, rad, pal.surface_lowest);
                                p.rect_stroke(
                                    rofi,
                                    rad,
                                    Stroke::new(2.0_f32, pal.primary.gamma_multiply(0.82)),
                                    StrokeKind::Inside,
                                );
                                ui.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(rofi.shrink(16.0))
                                        .layout(Layout::top_down(Align::Min)),
                                    |ui| self.render_launcher(ctx, ui, &theme),
                                );
                            });
                    }
                    let focused = ctx.input(|i| i.focused);
                    if focused {
                        self.was_focused_open = true;
                    } else if self.was_focused_open
                        && self.panel_opened_at.elapsed() > Duration::from_millis(350)
                    {
                        self.active_drawer = CaelestiaDrawer::None;
                    }
                    if let Some(rb) = rofi_bounds {
                        if panel::clicked_outside(ctx, &[rb, rail_rect]) {
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                    }
                } else if side_drawer_open {
                    // 3b. Seamless Slide-Out Material 3 Side Drawer joined to the 52px rail
                    let drawer_rect = Rect::from_min_max(
                        Pos2::new(rail_rect.right(), screen.top()),
                        Pos2::new(fillet_x, screen.bottom()),
                    );
                    let card_rect = drawer_rect.shrink2(Vec2::new(8.0, 10.0));
                    {
                        let p = ui.painter();
                        p.rect_filled(drawer_rect, CornerRadius::ZERO, pal.surface);
                        p.rect_filled(card_rect, CornerRadius::same(18), pal.surface_lowest);
                        p.rect_stroke(
                            card_rect,
                            CornerRadius::same(18),
                            Stroke::new(1.0_f32, pal.outline_variant.gamma_multiply(0.55)),
                            StrokeKind::Inside,
                        );
                    }

                    let theme = PanelTheme::caelestia(&pal);
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(card_rect.shrink(14.0))
                            .layout(Layout::top_down(Align::Min)),
                        |ui| match self.active_drawer {
                            CaelestiaDrawer::Dashboard => self.render_dashboard(ui, &theme),
                            CaelestiaDrawer::Utilities => self.render_utilities(ui, &theme),
                            CaelestiaDrawer::Session => self.render_session(ui, &theme),
                            CaelestiaDrawer::Launcher | CaelestiaDrawer::None => {}
                        },
                    );
                    let focused = ctx.input(|i| i.focused);
                    if focused {
                        self.was_focused_open = true;
                    } else if self.was_focused_open
                        && self.panel_opened_at.elapsed() > Duration::from_millis(350)
                    {
                        self.active_drawer = CaelestiaDrawer::None;
                    }
                }
            });

        // Optional bottom app dock (pinned apps + open windows).
        let dock_style = DockStyle {
            bg: pal.surface_container,
            border: pal.outline_variant.gamma_multiply(0.45),
            hover: pal.surface_high,
            accent: pal.primary,
            text: pal.on_surface,
            muted: pal.on_surface_variant,
        };
        let sh_dock = self.dock.hwnd();
        let dock_frame = self.app_dock.show(
            ctx,
            sh_dock,
            &self.running_wins,
            &mut self.app_icons,
            &dock_style,
        );
        for (r, radius) in &dock_frame.region {
            rgn_parts.push(RegionPart::RoundRect(
                r.left().floor() as i32,
                r.top().floor() as i32,
                r.width().ceil() as i32 + 1,
                r.height().ceil() as i32 + 1,
                *radius,
            ));
        }
        match dock_frame.action {
            Some(DockAction::OpenLauncher) => self.toggle_drawer(CaelestiaDrawer::Launcher),
            Some(DockAction::PinnedChanged(list)) => {
                self.save_extra("caelestiaPinnedApps", json!(list))
            }
            None => {}
        }
        self.dock.set_region(&rgn_parts);
    }
}

impl CaelestiaShellApp {
    /// Faithful 52px Caelestia Material 3 vertical rail (`CaelestiaShellWindow.BuildLeftBar`).
    fn render_left_rail(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        rail: Rect,
        pal: &CaelestiaPalette,
    ) {
        let inner = rail.shrink2(Vec2::new(0.0, 12.0));

        // ---- TOP CLUSTER: 4-point Star Logo + Elongating Workspaces Capsule ----
        let top_rect = Rect::from_min_max(
            inner.min,
            Pos2::new(inner.right(), (inner.top() + 210.0).min(inner.bottom())),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(top_rect)
                .layout(Layout::top_down(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;

                // Row 0: 38x38 circular 4-point Caelestia Star Logo (opens Launcher)
                let launcher_open = self.active_drawer == CaelestiaDrawer::Launcher;
                if icons::bar_icon_btn(
                    ui,
                    "logo",
                    38.0,
                    19.0,
                    if launcher_open {
                        pal.on_primary
                    } else {
                        pal.primary
                    },
                    pal.surface_high,
                    Some(if launcher_open {
                        pal.primary
                    } else {
                        pal.primary_container
                    }),
                    19,
                )
                .on_hover_text("App & Wallpaper Launcher (Win / Ctrl+Alt+Space)")
                .clicked()
                {
                    self.toggle_drawer(CaelestiaDrawer::Launcher);
                }

                // Row 1: 34px Workspaces Stadium Capsule (active workspace elongates into vertical pill!)
                let ws_h = 114.0;
                let (ws_rect, ws_resp) =
                    ui.allocate_exact_size(Vec2::new(34.0, ws_h), Sense::hover());
                ui.painter()
                    .rect_filled(ws_rect, CornerRadius::same(17), pal.surface_container);
                // `contains_pointer`, not `hovered`: the pills drawn on top would otherwise
                // swallow the hover and the wheel only worked between them.
                let scroll = ui.input(|i| i.raw_scroll_delta.y);
                if scroll != 0.0 {
                    let sh = self.dock.hwnd();
                    if pointer_over_rect(&ws_resp, ws_rect, sh) {
                        self.ws.scroll(scroll, 5, sh);
                    }
                }
                let mut y = ws_rect.top() + 12.0;
                for ws in 0..5 {
                    let active = self.ws.active() == ws;
                    let pill_h = if active { 26.0 } else { 9.0 };
                    let hit = Rect::from_center_size(
                        Pos2::new(ws_rect.center().x, y + pill_h * 0.5),
                        Vec2::new(26.0, pill_h + 6.0),
                    );
                    let resp = ui
                        .interact(hit, ui.id().with(("cae_ws", ws)), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!("Workspace {} (Alt+{})", ws + 1, ws + 1));
                    let visual = Rect::from_center_size(
                        Pos2::new(ws_rect.center().x, y + pill_h * 0.5),
                        Vec2::new(if active { 10.0 } else { 9.0 }, pill_h),
                    );
                    let col = if active {
                        pal.primary
                    } else if resp.hovered() {
                        pal.on_surface_variant
                    } else {
                        pal.outline_variant
                    };
                    ui.painter().rect_filled(visual, CornerRadius::same(5), col);
                    if resp.clicked() {
                        let sh = self.dock.hwnd();
                        self.ws.switch_to(ws, sh);
                    }
                    y += pill_h + 7.0;
                }
            },
        );

        // ---- CENTER CLUSTER: Recognizable Vector Quick-Dock Capsule (BongoCat, Wallpapers, Windows) ----
        let center_y = inner.center().y - 52.0;
        // The capsule grows with the open apps, as far as the room between the workspaces
        // (top cluster) and the clock / status column (bottom cluster) allows.
        let room =
            2.0 * (center_y - (inner.top() + 180.0)).min((inner.bottom() - 375.0) - center_y);
        let dock_h_for = |apps: usize| {
            let n = 2 + apps.max(1);
            16.0 + n as f32 * 28.0 + (n - 1) as f32 * 6.0
        };
        let mut shown_apps = self.running_wins.len().min(6);
        while shown_apps > 1 && dock_h_for(shown_apps) > room {
            shown_apps -= 1;
        }
        let dock_h = dock_h_for(shown_apps).max(114.0);
        let open_apps: Vec<RunningWindow> =
            self.running_wins.iter().take(shown_apps).cloned().collect();
        let center_rect = Rect::from_center_size(
            Pos2::new(inner.center().x, center_y),
            Vec2::new(38.0, dock_h),
        );
        ui.painter()
            .rect_filled(center_rect, CornerRadius::same(19), pal.surface_container);
        ui.painter().rect_stroke(
            center_rect,
            CornerRadius::same(19),
            Stroke::new(1.0_f32, pal.outline_variant.gamma_multiply(0.35)),
            StrokeKind::Inside,
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(center_rect.shrink2(Vec2::new(0.0, 8.0)))
                .layout(Layout::top_down(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                // 1. BongoCat Dashboard quick button
                let dash_on = self.active_drawer == CaelestiaDrawer::Dashboard;
                if icons::bar_icon_btn(
                    ui,
                    "bongocat",
                    28.0,
                    16.5,
                    if dash_on { pal.on_primary } else { pal.primary },
                    pal.surface_high,
                    dash_on.then_some(pal.primary),
                    14,
                )
                .on_hover_text("Dashboard & BongoCat")
                .clicked()
                {
                    self.toggle_drawer(CaelestiaDrawer::Dashboard);
                }

                // 2. Live Wallpapers / Launcher quick button
                if icons::bar_icon_btn(
                    ui,
                    "wallpaper",
                    28.0,
                    15.0,
                    pal.secondary,
                    pal.surface_high,
                    None,
                    14,
                )
                .on_hover_text("Wallpapers & Apps")
                .clicked()
                {
                    self.toggle_drawer(CaelestiaDrawer::Launcher);
                }

                // 3. Open apps: one icon per window (foreground highlighted, click to focus),
                // like the taskbar module of a Linux bar. With none open, the window glyph opens
                // the launcher.
                if open_apps.is_empty()
                    && icons::bar_icon_btn(
                        ui,
                        "window",
                        28.0,
                        14.5,
                        pal.tertiary,
                        pal.surface_high,
                        None,
                        14,
                    )
                    .on_hover_text("No open windows")
                    .clicked()
                {
                    self.toggle_drawer(CaelestiaDrawer::Launcher);
                }
                for w in &open_apps {
                    let (wr, wresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                    if w.is_foreground {
                        ui.painter()
                            .circle_filled(wr.center(), 14.0, pal.primary_container);
                        ui.painter().circle_filled(
                            Pos2::new(wr.left() - 2.0, wr.center().y),
                            2.0,
                            pal.primary,
                        );
                    } else if wresp.hovered() {
                        ui.painter()
                            .circle_filled(wr.center(), 14.0, pal.surface_high);
                    }
                    let icon_rect = Rect::from_center_size(wr.center(), Vec2::splat(18.0));
                    match w.exe.as_ref().and_then(|p| self.app_icons.get(ctx, p)) {
                        Some(tex) => {
                            egui::Image::from_texture(&tex)
                                .fit_to_exact_size(icon_rect.size())
                                .paint_at(ui, icon_rect);
                        }
                        None => icons::draw_icon(ui.painter(), icon_rect, "window", pal.tertiary),
                    }
                    if wresp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(&w.title)
                        .clicked()
                    {
                        focus_window(w.hwnd);
                    }
                }
            },
        );

        // ---- BOTTOM CLUSTER: Stacked Clock + Status Icons Capsule + Utilities + Power + Close ----
        let bottom_rect = Rect::from_min_max(
            Pos2::new(
                inner.left(),
                (inner.bottom() - 375.0).max(center_rect.bottom() + 14.0),
            ),
            inner.max,
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(bottom_rect)
                .layout(Layout::bottom_up(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;

                // Crisp circular Close Caelestia button
                if icons::bar_icon_btn(
                    ui,
                    "close",
                    30.0,
                    13.5,
                    pal.on_surface_variant,
                    pal.surface_high,
                    Some(pal.surface_low),
                    15,
                )
                .on_hover_text("Close Caelestia Shell")
                .clicked()
                {
                    self.save_extra("caelestiaEnabled", json!(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }

                // Circular 38px Session / Power button
                let sess_open = self.active_drawer == CaelestiaDrawer::Session;
                if icons::bar_icon_btn(
                    ui,
                    "power",
                    38.0,
                    16.5,
                    if sess_open { pal.on_primary } else { pal.error },
                    pal.surface_high,
                    Some(if sess_open {
                        pal.error
                    } else {
                        pal.surface_container
                    }),
                    19,
                )
                .on_hover_text("Session & Power")
                .clicked()
                {
                    self.toggle_drawer(CaelestiaDrawer::Session);
                }

                // Circular 38px Utilities button (vector sliders icon)
                let util_open = self.active_drawer == CaelestiaDrawer::Utilities;
                if icons::bar_icon_btn(
                    ui,
                    "sliders",
                    38.0,
                    16.5,
                    if util_open {
                        pal.on_primary
                    } else {
                        pal.on_surface
                    },
                    pal.surface_high,
                    Some(if util_open {
                        pal.primary
                    } else {
                        pal.surface_container
                    }),
                    19,
                )
                .on_hover_text("Utilities & Material 3 Schemes")
                .clicked()
                {
                    self.toggle_drawer(CaelestiaDrawer::Utilities);
                }

                // 38px Status Icons Capsule (Vector Volume w/ scroll, Wi-Fi, CPU telemetry)
                let (st_rect, _) = ui.allocate_exact_size(Vec2::new(38.0, 96.0), Sense::hover());
                ui.painter()
                    .rect_filled(st_rect, CornerRadius::same(19), pal.surface_container);
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(st_rect.shrink2(Vec2::new(0.0, 6.0)))
                        .layout(Layout::top_down(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        let vol_ico = if self.vol_muted { "mute" } else { "volume" };
                        let vol_resp = icons::bar_icon_btn(
                            ui,
                            vol_ico,
                            26.0,
                            14.5,
                            if self.vol_muted {
                                pal.error
                            } else {
                                pal.primary
                            },
                            pal.surface_high,
                            None,
                            13,
                        )
                        .on_hover_text(format!(
                            "Volume {:.0}% (click mute · scroll adjust)",
                            self.vol_scalar * 100.0
                        ));
                        if vol_resp.clicked() {
                            self.vol_muted = !self.vol_muted;
                            self.audio.set_mute(self.vol_muted);
                        }
                        if vol_resp.hovered() {
                            let scroll = ui.input(|i| i.raw_scroll_delta.y);
                            if scroll.abs() > 1.0 {
                                let step = if scroll > 0.0 { 0.05 } else { -0.05 };
                                self.vol_scalar = (self.vol_scalar + step).clamp(0.0, 1.0);
                                self.audio.set_volume(self.vol_scalar);
                            }
                        }

                        if icons::bar_icon_btn(
                            ui,
                            "wifi",
                            26.0,
                            14.0,
                            pal.on_surface_variant,
                            pal.surface_high,
                            None,
                            13,
                        )
                        .on_hover_text("Wi-Fi")
                        .clicked()
                        {
                            self.quick_flyout.toggle(RadioKind::Wifi);
                        }

                        if icons::bar_icon_btn(
                            ui,
                            "cpu",
                            26.0,
                            14.0,
                            pal.tertiary,
                            pal.surface_high,
                            None,
                            13,
                        )
                        .on_hover_text(format!(
                            "CPU {:.0}% · RAM {:.0}% · Disk {:.0}%",
                            self.cpu_pct, self.ram_pct, self.disk_pct
                        ))
                        .clicked()
                        {
                            self.toggle_drawer(CaelestiaDrawer::Dashboard);
                        }
                    },
                );

                // 40px Stacked HH / MM Clock Capsule (click opens Dashboard + BongoCat!)
                let now = Zoned::now();
                let dash_open = self.active_drawer == CaelestiaDrawer::Dashboard;
                let (clk_rect, clk_resp) =
                    ui.allocate_exact_size(Vec2::new(40.0, 48.0), Sense::click());
                let clk_bg = if dash_open {
                    pal.primary_container
                } else if clk_resp.hovered() {
                    pal.surface_high
                } else {
                    pal.surface_container
                };
                ui.painter()
                    .rect_filled(clk_rect, CornerRadius::same(14), clk_bg);
                ui.painter().text(
                    Pos2::new(clk_rect.center().x, clk_rect.center().y - 9.0),
                    Align2::CENTER_CENTER,
                    now.strftime("%H").to_string(),
                    FontId::proportional(14.5),
                    pal.primary,
                );
                ui.painter().text(
                    Pos2::new(clk_rect.center().x, clk_rect.center().y + 9.0),
                    Align2::CENTER_CENTER,
                    now.strftime("%M").to_string(),
                    FontId::proportional(14.5),
                    pal.on_surface,
                );
                if clk_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Dashboard & BongoCat")
                    .clicked()
                {
                    self.toggle_drawer(CaelestiaDrawer::Dashboard);
                }
            },
        );
    }

    fn render_dashboard(&mut self, ui: &mut egui::Ui, t: &PanelTheme) {
        let pal = self.pal.clone();
        let sub = Zoned::now().strftime("%A, %d %B · %H:%M").to_string();
        if panel::header(ui, "Dashboard", &sub, t) {
            self.active_drawer = CaelestiaDrawer::None;
        }
        egui::ScrollArea::vertical()
            .id_salt("cae_dash")
            .max_height(ui.available_height())
            .auto_shrink([false, true])
            .show(ui, |ui| {
                panel::section(ui, "BongoCat", t);
                self.bongo
                    .draw(ui, &pal, Vec2::new(ui.available_width(), 108.0));
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!(
                        "Audio-reactive & clickable · {} taps",
                        self.bongo.tap_count
                    ))
                    .size(11.0)
                    .color(t.muted),
                );

                // 3 Material 3 Circular Arc Gauges (CPU / RAM / Disk)
                panel::section(ui, "Resources", t);
                Frame::new()
                    .fill(t.control)
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let avail = ui.available_width();
                            let d = ((avail - 24.0) / 3.0).clamp(66.0, 74.0);
                            let spacing = ((avail - d * 3.0) * 0.5).max(8.0);
                            ui.spacing_mut().item_spacing.x = spacing;
                            icons::draw_arc_gauge(
                                ui,
                                "CPU",
                                self.cpu_pct,
                                pal.primary,
                                pal.surface_high,
                                pal.on_surface,
                                pal.on_surface_variant,
                                d,
                            );
                            icons::draw_arc_gauge(
                                ui,
                                "Memory",
                                self.ram_pct,
                                pal.secondary,
                                pal.surface_high,
                                pal.on_surface,
                                pal.on_surface_variant,
                                d,
                            );
                            icons::draw_arc_gauge(
                                ui,
                                "Disk C:",
                                self.disk_pct,
                                pal.tertiary,
                                pal.surface_high,
                                pal.on_surface,
                                pal.on_surface_variant,
                                d,
                            );
                        });
                    });

                panel::section(ui, "Media & sound", t);
                Frame::new()
                    .fill(t.control)
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let title = if self.media_title.is_empty() {
                            "Nothing playing".to_string()
                        } else {
                            icons::ellipsize(&self.media_title, 26)
                        };
                        let sub = if !self.media_artist.is_empty() {
                            icons::ellipsize(&self.media_artist, 28)
                        } else if !self.media_source.is_empty() {
                            icons::ellipsize(&self.media_source, 28)
                        } else {
                            "Windows SMTC".to_string()
                        };
                        ui.horizontal(|ui| {
                            let total_w = ui.available_width();
                            let (art_r, _) =
                                ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                            if let Some(ref art) = self.media_art_tex {
                                ui.painter().image(
                                    art.id(),
                                    art_r,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else {
                                ui.painter().rect_filled(
                                    art_r,
                                    CornerRadius::same(9),
                                    pal.surface_high,
                                );
                                icons::draw_icon(
                                    ui.painter(),
                                    Rect::from_center_size(art_r.center(), Vec2::splat(16.0)),
                                    "volume",
                                    pal.primary,
                                );
                            }
                            let text_w = (total_w - 36.0 - 102.0 - 16.0).max(80.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(text_w, 36.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(title).strong().size(12.5).color(t.text),
                                        )
                                        .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(sub).size(11.0).color(t.muted),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if panel::icon_btn_vec(ui, "next", t).clicked() {
                                    self.media_bridge.send_command("next");
                                }
                                if panel::icon_btn_vec_tinted(
                                    ui,
                                    if self.media_playing { "pause" } else { "play" },
                                    pal.on_primary,
                                    true,
                                    t,
                                )
                                .clicked()
                                {
                                    self.media_bridge.send_command("playPause");
                                }
                                if panel::icon_btn_vec(ui, "prev", t).clicked() {
                                    self.media_bridge.send_command("prev");
                                }
                            });
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let ico = if self.vol_muted { "mute" } else { "volume" };
                            if panel::icon_btn_vec_tinted(
                                ui,
                                ico,
                                if self.vol_muted {
                                    pal.error
                                } else {
                                    pal.primary
                                },
                                false,
                                t,
                            )
                            .clicked()
                            {
                                self.vol_muted = !self.vol_muted;
                                self.audio.set_mute(self.vol_muted);
                            }
                            ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(60.0);
                            let mut v = self.vol_scalar * 100.0;
                            if ui
                                .add(
                                    egui::Slider::new(&mut v, 0.0..=100.0)
                                        .suffix("%")
                                        .fixed_decimals(0),
                                )
                                .changed()
                            {
                                self.vol_scalar = v / 100.0;
                                if self.vol_scalar > 0.005 {
                                    self.vol_muted = false;
                                }
                                self.audio.set_volume(self.vol_scalar);
                            }
                        });
                    });

                let now = Zoned::now();
                panel::section(ui, &now.strftime("%B %Y").to_string(), t);
                Frame::new()
                    .fill(t.control)
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        panel::month_grid(
                            ui,
                            now.year() as i32,
                            now.month() as u32,
                            now.day() as u32,
                            t,
                        );
                    });

                ui.add_space(10.0);
                panel::divider(ui, t);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if icons::bar_chip(
                        ui,
                        Some("pause"),
                        "Pause / resume wallpaper",
                        28.0,
                        t.control,
                        t.hover,
                        t.border.gamma_multiply(0.55),
                        pal.primary,
                        t.text,
                        12,
                    )
                    .clicked()
                    {
                        let _ = send_ipc_request(
                            &self.pipe_name,
                            &json!({ "cmd": "toggle-pause" }),
                            500,
                        );
                    }
                    if icons::bar_chip(
                        ui,
                        Some("settings"),
                        "DiyarDesk Settings",
                        28.0,
                        t.control,
                        t.hover,
                        t.border.gamma_multiply(0.55),
                        pal.primary,
                        t.text,
                        12,
                    )
                    .clicked()
                    {
                        let _ =
                            send_ipc_request(&self.pipe_name, &json!({ "cmd": "settings" }), 500);
                    }
                });
            });
    }

    fn render_launcher(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, t: &PanelTheme) {
        let key_down = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown));
        let key_up = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowUp));
        let key_enter = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
        let quick_f = consume_quick_fkey(ctx);

        enum CaeRow {
            Calc(String),
            App(String, String, PathBuf),
            Wall(String, String, Value),
            Scheme(String, String, Color32),
            Cmd(&'static str, &'static str, &'static str),
        }

        let build_rows =
            |q_raw: &str, all_themes: &[Value], i18n: &I18n, apps: &AppIndexer| -> Vec<CaeRow> {
                let trimmed = q_raw.trim();
                let low = trimmed.to_lowercase();
                let mut rows = Vec::new();
                if let Some(res) = eval_math(trimmed) {
                    rows.push(CaeRow::Calc(res));
                }
                if low.starts_with(">wall") {
                    let q = low.strip_prefix(">wall").unwrap_or("").trim();
                    for th in all_themes {
                        let id = th.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let raw = th.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                        let title = i18n.theme_name(id, raw);
                        if q.is_empty()
                            || title.to_lowercase().contains(q)
                            || id.to_lowercase().contains(q)
                        {
                            rows.push(CaeRow::Wall(id.to_string(), title, th.clone()));
                            if rows.len() >= 18 {
                                break;
                            }
                        }
                    }
                } else if low.starts_with(">scheme") {
                    let q = low.strip_prefix(">scheme").unwrap_or("").trim();
                    for &(sid, name) in CAELESTIA_SCHEMES {
                        if q.is_empty()
                            || name.to_lowercase().contains(q)
                            || sid.to_lowercase().contains(q)
                        {
                            let p =
                                CaelestiaPalette::get_by_id(sid, Color32::from_rgb(255, 176, 202));
                            rows.push(CaeRow::Scheme(sid.to_string(), name.to_string(), p.primary));
                        }
                    }
                } else if low.starts_with('>') {
                    let q = low.trim_start_matches('>').trim();
                    let cmds: &[(&str, &str, &str)] = &[
                        ("wall", "Switch DiyarDesk live wallpaper", "wallpaper"),
                        ("scheme", "Change Material 3 colour scheme", "palette"),
                        ("switcher", "Open floating theme carousel", "sparkles"),
                        ("settings", "Open DiyarDesk settings", "settings"),
                        ("snip", "Open Windows Snipping Tool", "window"),
                        ("hypr", "Toggle Hyprland Gaps Mode", "sliders"),
                        ("tile", "Toggle Hyprland Auto-Tile", "widgets"),
                        ("reload", "Reload active wallpaper", "reboot"),
                        ("lock", "Lock workstation", "lock"),
                        ("sleep", "Suspend PC to sleep", "sleep"),
                        ("logout", "Sign out of Windows session", "logout"),
                        ("reboot", "Restart computer", "reboot"),
                        ("shutdown", "Shut down computer", "shutdown"),
                    ];
                    for &(cmd, desc, ico) in cmds {
                        if q.is_empty() || cmd.contains(q) || desc.to_lowercase().contains(q) {
                            rows.push(CaeRow::Cmd(cmd, desc, ico));
                        }
                    }
                } else {
                    for e in apps.search(trimmed, 24) {
                        rows.push(CaeRow::App(
                            e.name.clone(),
                            e.subtitle.clone(),
                            e.path.clone(),
                        ));
                    }
                }
                rows
            };

        let preview_count = build_rows(
            &self.launcher_query,
            &self.all_themes,
            &self.i18n,
            &self.apps,
        )
        .len();
        let prev_q = self.launcher_query.clone();
        let search = panel::rofi_search_box(
            ui,
            &mut self.launcher_query,
            "Caelestia",
            "Search apps, >wall, >scheme, >cmd, or math…",
            preview_count,
            t,
        );
        if self.launcher_query != prev_q {
            self.launcher_selected = 0;
        }
        if self.focus_search {
            search.request_focus();
            if search.has_focus() || self.panel_opened_at.elapsed() > Duration::from_millis(250) {
                self.focus_search = false;
            }
        }
        ui.add_space(8.0);

        // Quick mode chips (Apps / >wall / >scheme / >cmd)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let trimmed_low = self.launcher_query.trim().to_lowercase();
            let active_mode = if trimmed_low.starts_with(">wall") {
                ">wall "
            } else if trimmed_low.starts_with(">scheme") {
                ">scheme "
            } else if trimmed_low.starts_with('>') {
                ">"
            } else {
                ""
            };
            for &(lbl, pfx) in &[
                ("Apps", ""),
                (">wall", ">wall "),
                (">scheme", ">scheme "),
                (">cmd", ">"),
            ] {
                if panel::chip(ui, active_mode == pfx, lbl, t).clicked() {
                    self.launcher_query = pfx.to_string();
                    self.launcher_selected = 0;
                    self.focus_search = true;
                }
            }
        });
        ui.add_space(6.0);

        let rows = build_rows(
            &self.launcher_query,
            &self.all_themes,
            &self.i18n,
            &self.apps,
        );

        let nav_moved = key_down || key_up;
        if rows.is_empty() {
            self.launcher_selected = 0;
        } else {
            if self.launcher_selected >= rows.len() {
                self.launcher_selected = 0;
            }
            if key_down {
                self.launcher_selected = (self.launcher_selected + 1) % rows.len();
            } else if key_up {
                self.launcher_selected = (self.launcher_selected + rows.len() - 1) % rows.len();
            }
        }

        let mut exec_idx: Option<usize> = if let Some(fi) = quick_f {
            (fi < rows.len()).then_some(fi)
        } else if key_enter && !rows.is_empty() {
            Some(self.launcher_selected)
        } else {
            None
        };

        let list_h = (ui.available_height() - 30.0).max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("cae_apps")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                if rows.is_empty() {
                    ui.add_space(16.0);
                    ui.label(RichText::new("No matching entries").color(t.muted));
                }
                for (idx, row) in rows.iter().enumerate() {
                    let sel = idx == self.launcher_selected;
                    let fkey_owned = (idx < 7).then(|| format!("F{}", idx + 1));
                    let resp = match row {
                        CaeRow::Calc(val) => panel::rofi_row(
                            ui,
                            RofiLead::VecIcon("sparkles"),
                            &format!("= {}", val),
                            "Press Enter to copy result to clipboard",
                            fkey_owned.as_deref(),
                            sel,
                            t,
                        ),
                        CaeRow::App(name, sub, path) => {
                            let tex = self.app_icons.get(ctx, path);
                            let lead = match tex.as_ref() {
                                Some(tx) => RofiLead::AppIcon(tx),
                                None => {
                                    let pstr = path.to_string_lossy();
                                    let ico = if pstr.starts_with("ms-settings") {
                                        "settings"
                                    } else {
                                        "apps"
                                    };
                                    RofiLead::VecIcon(ico)
                                }
                            };
                            panel::rofi_row(ui, lead, name, sub, fkey_owned.as_deref(), sel, t)
                        }
                        CaeRow::Wall(id, title, th_val) => {
                            let tex = self.get_thumb(ctx, th_val);
                            let lead = match tex.as_ref() {
                                Some(tx) => RofiLead::WallThumb(tx),
                                None => RofiLead::VecIcon("wallpaper"),
                            };
                            let sub = if self.current_theme == *id {
                                "Rust OpenGL · Active".to_string()
                            } else {
                                format!("Rust OpenGL · {}", id)
                            };
                            let badge = if self.current_theme == *id {
                                Some("ACTIVE")
                            } else {
                                fkey_owned.as_deref()
                            };
                            panel::rofi_row(ui, lead, title, &sub, badge, sel, t)
                        }
                        CaeRow::Scheme(sid, name, swatch) => {
                            let sub = if self.scheme_id == *sid {
                                "Active Material 3 palette".to_string()
                            } else {
                                format!("Switch Material 3 palette to {}", name)
                            };
                            let badge = if self.scheme_id == *sid {
                                Some("ACTIVE")
                            } else {
                                fkey_owned.as_deref()
                            };
                            panel::rofi_row(
                                ui,
                                RofiLead::Swatch(*swatch),
                                name,
                                &sub,
                                badge,
                                sel,
                                t,
                            )
                        }
                        CaeRow::Cmd(cmd, desc, ico) => panel::rofi_row(
                            ui,
                            RofiLead::VecIcon(ico),
                            &format!(">{}", cmd),
                            desc,
                            fkey_owned.as_deref(),
                            sel,
                            t,
                        ),
                    };
                    if sel && nav_moved {
                        resp.scroll_to_me(Some(Align::Center));
                    }
                    if resp.clicked() {
                        exec_idx = Some(idx);
                    }
                }
            });

        panel::rofi_footer(
            ui,
            "↑↓ Select   ·   Enter Launch   ·   F1–F7 Quick   ·   Esc Close",
            t,
        );

        if let Some(idx) = exec_idx {
            if let Some(row) = rows.get(idx) {
                match row {
                    CaeRow::Calc(val) => {
                        ctx.copy_text(val.clone());
                        self.active_drawer = CaelestiaDrawer::None;
                    }
                    CaeRow::App(_, _, path) => {
                        AppIndexer::launch(path);
                        self.active_drawer = CaelestiaDrawer::None;
                    }
                    CaeRow::Wall(id, _, _) => {
                        let _ = send_ipc_request(
                            &self.pipe_name,
                            &json!({ "cmd": "set-theme", "theme": id }),
                            800,
                        );
                        self.current_theme = id.clone();
                        self.active_drawer = CaelestiaDrawer::None;
                    }
                    CaeRow::Scheme(sid, _, _) => {
                        self.set_scheme(sid);
                        self.active_drawer = CaelestiaDrawer::None;
                    }
                    CaeRow::Cmd(cmd, _, _) => match *cmd {
                        "wall" => {
                            self.launcher_query = ">wall ".into();
                            self.launcher_selected = 0;
                            self.focus_search = true;
                        }
                        "scheme" => {
                            self.launcher_query = ">scheme ".into();
                            self.launcher_selected = 0;
                            self.focus_search = true;
                        }
                        "switcher" => {
                            let _ = send_ipc_request(
                                &self.pipe_name,
                                &json!({ "cmd": "switcher" }),
                                500,
                            );
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "settings" => {
                            let _ = send_ipc_request(
                                &self.pipe_name,
                                &json!({ "cmd": "settings" }),
                                500,
                            );
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "snip" => {
                            shell_execute_open("ms-screenclip:");
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "hypr" => {
                            self.hypr_gaps_on = !self.hypr_gaps_on;
                            let v = self.hypr_gaps_on;
                            self.save_extra("caelestiaHyprGaps", json!(v));
                            if !v {
                                self.hypr_gaps.restore_all();
                            }
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "tile" => {
                            self.hypr_auto_tile = !self.hypr_auto_tile;
                            let v = self.hypr_auto_tile;
                            self.save_extra("caelestiaHyprAutoTile", json!(v));
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "reload" => {
                            let _ =
                                send_ipc_request(&self.pipe_name, &json!({ "cmd": "reload" }), 500);
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "lock" => {
                            run_power_action("lock");
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "sleep" => {
                            run_power_action("sleep");
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "logout" => {
                            run_power_action("signout");
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "reboot" => {
                            run_power_action("restart");
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        "shutdown" => {
                            run_power_action("shutdown");
                            self.active_drawer = CaelestiaDrawer::None;
                        }
                        _ => {}
                    },
                }
                if self.active_drawer == CaelestiaDrawer::None {
                    self.need_activate = false;
                }
            }
        }
    }

    fn render_utilities(&mut self, ui: &mut egui::Ui, t: &PanelTheme) {
        if panel::header(ui, "Utilities", "Material You schemes, sound & tiling", t) {
            self.active_drawer = CaelestiaDrawer::None;
        }
        egui::ScrollArea::vertical()
            .id_salt("cae_utils")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                panel::section(ui, "Material 3 scheme", t);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    for &(id, name) in CAELESTIA_SCHEMES {
                        let sample =
                            CaelestiaPalette::get_by_id(id, Color32::from_rgb(255, 176, 202));
                        let sel = self.scheme_id == id;
                        let (bg, fg, stroke_c) = if sel {
                            (t.accent, t.on_accent, t.accent)
                        } else {
                            (t.control, t.text, t.border.gamma_multiply(0.55))
                        };
                        let galley = ui.painter().layout_no_wrap(
                            name.to_string(),
                            FontId::proportional(11.5),
                            fg,
                        );
                        let (r, resp) = ui.allocate_exact_size(
                            Vec2::new(galley.size().x + 42.0, 28.0),
                            Sense::click(),
                        );
                        let fill = if !sel && resp.hovered() { t.hover } else { bg };
                        ui.painter().rect_filled(r, CornerRadius::same(14), fill);
                        ui.painter().rect_stroke(
                            r,
                            CornerRadius::same(14),
                            Stroke::new(1.0_f32, stroke_c),
                            StrokeKind::Inside,
                        );
                        // 3 tonal dots: Primary, Secondary, Tertiary
                        let dy = r.center().y;
                        ui.painter().circle_filled(
                            Pos2::new(r.left() + 11.0, dy),
                            3.6,
                            sample.primary,
                        );
                        ui.painter().circle_filled(
                            Pos2::new(r.left() + 19.0, dy),
                            3.2,
                            sample.secondary,
                        );
                        ui.painter().circle_filled(
                            Pos2::new(r.left() + 26.5, dy),
                            2.8,
                            sample.tertiary,
                        );
                        ui.painter().galley(
                            Pos2::new(r.left() + 34.0, r.center().y - galley.size().y * 0.5),
                            galley,
                            fg,
                        );
                        if resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.set_scheme(id);
                        }
                    }
                });

                panel::section(ui, "Sound", t);
                ui.horizontal(|ui| {
                    ui.add_space(2.0);
                    let ico = if self.vol_muted { "mute" } else { "volume" };
                    if panel::icon_btn_vec_tinted(
                        ui,
                        ico,
                        if self.vol_muted {
                            self.pal.error
                        } else {
                            self.pal.primary
                        },
                        false,
                        t,
                    )
                    .clicked()
                    {
                        self.vol_muted = !self.vol_muted;
                        self.audio.set_mute(self.vol_muted);
                    }
                    ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(60.0);
                    let mut v = self.vol_scalar * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut v, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        self.vol_scalar = v / 100.0;
                        self.audio.set_volume(self.vol_scalar);
                    }
                });

                panel::section(ui, "Windows & HyprGaps", t);
                if panel::switch_row(ui, &mut self.hypr_gaps_on, "Window gaps (HyprGaps)", t) {
                    let v = self.hypr_gaps_on;
                    self.save_extra("caelestiaHyprGaps", json!(v));
                    if !v {
                        self.hypr_gaps.restore_all();
                    }
                }
                if panel::switch_row(ui, &mut self.hypr_auto_tile, "Master/stack auto-tiling", t) {
                    let v = self.hypr_auto_tile;
                    self.save_extra("caelestiaHyprAutoTile", json!(v));
                }
                if panel::slider_row(
                    ui,
                    "Outer gap",
                    egui::Slider::new(&mut self.outer_gap_px, 0..=48).suffix(" px"),
                    t,
                )
                .changed()
                {
                    let v = self.outer_gap_px;
                    self.save_extra("caelestiaHyprOuterGap", json!(v));
                }
                if panel::slider_row(
                    ui,
                    "Inner gap",
                    egui::Slider::new(&mut self.inner_gap_px, 0..=32).suffix(" px"),
                    t,
                )
                .changed()
                {
                    let v = self.inner_gap_px;
                    self.save_extra("caelestiaHyprInnerGap", json!(v));
                }
                let mut hide_tb = self.taskbar.is_hidden();
                if panel::switch_row(ui, &mut hide_tb, "Hide Windows taskbar", t) {
                    self.taskbar.set_hidden(hide_tb);
                    self.save_extra("caelestiaHideTaskbar", json!(hide_tb));
                }

                panel::section(
                    ui,
                    &self.i18n.ui_or("shellLauncherKey", "Launcher shortcut"),
                    t,
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                    let cur_lk = self.super_key.mode().as_str();
                    for &(id, lbl) in LAUNCHER_KEY_PRESETS {
                        if panel::chip(ui, cur_lk == id, lbl, t).clicked() {
                            self.super_key.set_mode(LauncherKeyMode::parse(id));
                            self.save_extra("caelestiaLauncherKey", json!(id));
                        }
                    }
                });

                panel::section(ui, "Workspace transition", t);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                    let cur_tr = self.ws.transition_style();
                    for &(id, lbl) in WS_TRANSITION_STYLES {
                        if panel::chip(ui, cur_tr == id, lbl, t).clicked() {
                            self.ws.set_transition_style(id);
                            self.save_extra("caelestiaWsTransition", json!(id));
                        }
                    }
                });
                panel::section(ui, "Workspace shortcut", t);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                    let cur_hk = self.ws.hotkey_preset();
                    for &(id, lbl) in WS_HOTKEY_PRESETS {
                        if panel::chip(ui, cur_hk == id, lbl, t).clicked() {
                            self.ws.set_hotkey_preset(id);
                            self.save_extra("caelestiaWsHotkey", json!(id));
                        }
                    }
                });
            });
    }

    fn render_session(&mut self, ui: &mut egui::Ui, t: &PanelTheme) {
        if panel::header(ui, "Session", "Lock, sleep or turn off this PC", t) {
            self.active_drawer = CaelestiaDrawer::None;
        }
        ui.add_space(10.0);
        let actions = [
            ("lock", "lock", "Lock screen", self.pal.primary),
            ("sleep", "sleep", "Sleep", self.pal.tertiary),
            ("signout", "logout", "Sign out", self.pal.on_surface),
            ("restart", "reboot", "Restart", self.pal.tertiary),
            ("shutdown", "shutdown", "Shut down", self.pal.error),
        ];
        let tile_w = ((ui.available_width() - 10.0) * 0.5).floor();
        for pair in actions.chunks(2) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for &(act, ico, lbl, col) in pair {
                    let w = if pair.len() == 1 {
                        ui.available_width()
                    } else {
                        tile_w
                    };
                    if panel::action_tile_vec(ui, ico, lbl, col, w, t).clicked() {
                        run_power_action(act);
                        self.active_drawer = CaelestiaDrawer::None;
                    }
                }
            });
            ui.add_space(10.0);
        }
    }
}

pub fn run_caelestia_shell(resources_dir: PathBuf) -> Result<(), String> {
    let mon = primary_monitor();
    let scale = mon.dpi_scale.max(0.5);
    let profile = InstallProfile::current();
    let settings = Settings::load_from(&profile.settings_file());
    let tb_h = if extra_bool(&settings, "caelestiaHideTaskbar", false) {
        0.0
    } else {
        48.0
    };
    let w = ((mon.width() as f32) / scale - 1.0).max(EXPANDED_VP_W);
    let h = ((mon.height() as f32) / scale - tb_h).max(400.0);
    let viewport = egui::ViewportBuilder::default()
        .with_title("DiyarDesk Caelestia Shell")
        .with_position(Pos2::new(
            (mon.left as f32) / scale,
            (mon.top as f32) / scale,
        ))
        .with_inner_size([w, h])
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false);
    let opts = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "DiyarDesk Caelestia Shell",
        opts,
        Box::new(move |cc| Ok(Box::new(CaelestiaShellApp::new(cc, resources_dir.clone())))),
    )
    .map_err(|e| format!("Caelestia shell error: {}", e))
}

fn extra_str(s: &Settings, key: &str, def: &str) -> String {
    s.extra
        .get(key)
        .and_then(|v| v.as_str())
        .map(|x| x.to_string())
        .unwrap_or_else(|| def.to_string())
}

fn extra_bool(s: &Settings, key: &str, def: bool) -> bool {
    s.extra.get(key).and_then(|v| v.as_bool()).unwrap_or(def)
}

fn extra_i32(s: &Settings, key: &str, def: i32) -> i32 {
    s.extra
        .get(key)
        .and_then(|v| v.as_i64())
        .map(|x| x as i32)
        .unwrap_or(def)
}
