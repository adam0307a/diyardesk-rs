//! Pure Rust Ambxst Desktop Shell (`--ui-shell ambxst`):
//! Edge/floating status bar with preset-aware surfaces (Aero gloss, Win95 bevel, halftone),
//! centered Compact Dynamic Notch pill, and 5-tab Dynamic Notch dashboard (left vector rail +
//! Home/Media/QuickToggles/Calendar/Pomodoro/SolarArc, 11 Presets & Wallpapers, System/HyprGaps,
//! App Launcher, Session Power).

use crate::bridges::{MediaBridge, SystemBridge};
use crate::i18n::I18n;
use crate::ipc::send_ipc_request;
use crate::memory::{trim_working_set, IdleReclaim, ReclaimStep};
use crate::profile::InstallProfile;
use crate::settings::Settings;
use crate::shells::app_dock::{AppDock, DockAction, DockConfig, DockStyle};
use crate::shells::icons;
use crate::shells::launcher::{
    activate_shell_window, capture_other_foreground, consume_quick_fkey, eval_math,
    is_foreground_fullscreen, restore_foreground_window, AppIconCache, LauncherKeyMode,
    SuperKeyHook, LAUNCHER_KEY_PRESETS,
};
use crate::shells::palettes::{with_alpha, AmbxstPalette, AMBXST_PRESETS};
use crate::shells::panel::{self, Anchor, PanelTheme, RofiLead};
use crate::shells::radios::{QuickFlyout, RadioKind, Radios};
use crate::shells::sys::{
    focus_window, list_running_windows, primary_monitor, run_power_action, system_drive_usage_pct,
    AppBarEdge, AppIndexer, BlueLightOverlay, HyprGapsManager, RegionPart, RunningWindow,
    ShellAudioController, ShellDock, ShellTaskbarController,
};
use crate::shells::workspace::{
    pointer_over_rect, WorkspaceController, WS_HOTKEY_PRESETS, WS_TRANSITION_STYLES,
};
use crate::themes;
use crate::ui_settings::{decode_thumb_image, install_system_fonts};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Key, Layout, Pos2, Rect, RichText,
    Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use jiff::Zoned;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const BAR_HEIGHT_ATTACHED: f32 = 38.0;
const BAR_HEIGHT_FLOATING: f32 = 44.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NotchTab {
    None,
    Home,
    Themes,
    System,
    Launcher,
    Power,
}

struct AmbxstShellApp {
    resources_dir: PathBuf,
    profile: InstallProfile,
    pipe_name: String,
    settings: Settings,
    i18n: I18n,
    pal: AmbxstPalette,
    preset_id: String,
    opacity: f32,
    oled: bool,
    light_mode: bool,
    use_12h: bool,
    bar_pos: String,
    floating_bar: bool,
    /// Real Windows Wi-Fi / Bluetooth state shown on the quick toggles.
    radios: Radios,
    /// Windows quick settings flyout the Wi-Fi / Bluetooth toggles open and close.
    quick_flyout: QuickFlyout,
    dnd: bool,
    caffeine_on: bool,
    game_mode: bool,
    hypr_gaps_on: bool,
    hypr_auto_tile: bool,
    blue_light_on: bool,

    active_tab: NotchTab,
    ws: WorkspaceController,
    super_key: SuperKeyHook,
    launcher_query: String,
    launcher_selected: usize,
    all_themes: Vec<Value>,
    thumbs: HashMap<String, Option<TextureHandle>>,
    app_icons: AppIconCache,
    /// Drops `thumbs` / `app_icons` once every panel has been closed a while.
    reclaim: IdleReclaim,

    // Live hardware/OS controllers
    audio: ShellAudioController,
    taskbar: ShellTaskbarController,
    dock: ShellDock,
    blue_light: BlueLightOverlay,
    hypr_gaps: HyprGapsManager,
    sys_bridge: SystemBridge,
    media_bridge: MediaBridge,
    apps: AppIndexer,

    // Cached telemetry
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
    last_telem: Instant,
    last_gaps: Instant,
    start_instant: Instant,

    // Pomodoro timer (25 min default)
    pomo_running: bool,
    pomo_remaining_secs: u32,
    pomo_last_tick: Instant,
    last_vp_size: Vec2,
    bar_rect: Rect,
    current_theme: String,
    focus_search: bool,
    need_activate: bool,
    prev_fg_hwnd: Option<isize>,
    last_fs_check: Instant,
    panel_opened_at: Instant,
    was_focused_open: bool,
}

impl AmbxstShellApp {
    fn new(cc: &eframe::CreationContext<'_>, resources_dir: PathBuf) -> Self {
        install_system_fonts(&cc.egui_ctx);
        let profile = InstallProfile::current().clone();
        let pipe_name = profile.ipc_pipe_name();
        let settings = Settings::load_from(&profile.settings_file());
        let current_theme = settings.theme.clone();
        let i18n = I18n::load(&resources_dir, &settings.lang);

        let preset_id = extra_str(&settings, "ambxstPreset", "ambxst");
        let oled = extra_bool(&settings, "ambxstOled", false);
        let light_mode = extra_bool(&settings, "ambxstLightMode", false);
        let use_12h = extra_bool(&settings, "ambxstUse12h", false);
        let bar_pos = extra_str(&settings, "ambxstBarPos", "top");
        let hypr_gaps_on = extra_bool(&settings, "ambxstHyprGaps", false);
        let hypr_auto_tile = extra_bool(&settings, "ambxstHyprAutoTile", false);
        let blue_light_on = extra_bool(&settings, "ambxstBlueLight", false);
        let hide_tb = extra_bool(&settings, "ambxstHideTaskbar", false);
        let app_dock = AppDock::new(
            DockConfig {
                show: extra_bool(&settings, "ambxstShowDock", true),
                autohide: extra_bool(&settings, "ambxstDockAutohide", false),
                smart_hide: extra_bool(&settings, "ambxstDockSmartHide", true),
            },
            &extra_str(&settings, "ambxstPinnedApps", ""),
        );
        let ws_hotkey = extra_str(
            &settings,
            "ambxstWsHotkey",
            &extra_str(&settings, "caelestiaWsHotkey", "alt"),
        );
        let ws_transition = extra_str(
            &settings,
            "ambxstWsTransition",
            &extra_str(&settings, "ml4wWsTransition", "slide"),
        );
        let ws = WorkspaceController::new(&ws_hotkey, &ws_transition, Some(cc.egui_ctx.clone()));
        let launcher_mode =
            LauncherKeyMode::parse(&extra_str(&settings, "ambxstLauncherKey", "alt"));
        let super_key = SuperKeyHook::start(launcher_mode, Some(cc.egui_ctx.clone()));

        let pal = AmbxstPalette::resolve(
            &preset_id,
            Color32::from_rgb(244, 168, 150),
            oled,
            light_mode,
        );
        let opacity = extra_f32(&settings, "ambxstOpacity", pal.default_opacity).clamp(0.25, 1.0);
        let bar_style = extra_str(&settings, "ambxstBarStyle", pal.default_bar_style);
        let floating_bar = bar_style.eq_ignore_ascii_case("floating");

        let mut taskbar = ShellTaskbarController::new();
        taskbar.set_hidden(hide_tb);
        let mut blue_light = BlueLightOverlay::new();
        blue_light.set_enabled(blue_light_on);

        let all_themes = themes::load_all_themes(&resources_dir, &profile.themes_dir());
        let mon = primary_monitor();
        let scale = mon.dpi_scale.max(0.5);
        let initial_vp = Vec2::new(
            (mon.width() as f32) / scale,
            ((mon.height() as f32) / scale - 1.0).max(580.0),
        );
        Self {
            resources_dir,
            profile,
            pipe_name,
            settings,
            i18n,
            pal,
            preset_id,
            opacity,
            oled,
            light_mode,
            use_12h,
            bar_pos,
            floating_bar,
            radios: Radios::new(),
            quick_flyout: QuickFlyout::default(),
            dnd: false,
            caffeine_on: false,
            game_mode: false,
            hypr_gaps_on,
            hypr_auto_tile,
            blue_light_on,
            active_tab: NotchTab::None,
            ws,
            super_key,
            launcher_query: String::new(),
            launcher_selected: 0,
            all_themes,
            thumbs: HashMap::new(),
            app_icons: AppIconCache::new(),
            reclaim: IdleReclaim::default(),
            audio: ShellAudioController::new(),
            taskbar,
            dock: ShellDock::new(),
            blue_light,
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
            last_telem: Instant::now() - Duration::from_secs(10),
            last_gaps: Instant::now() - Duration::from_secs(10),
            start_instant: Instant::now(),
            pomo_running: false,
            pomo_remaining_secs: 25 * 60,
            pomo_last_tick: Instant::now(),
            last_vp_size: initial_vp,
            bar_rect: Rect::NOTHING,
            current_theme,
            focus_search: false,
            need_activate: false,
            prev_fg_hwnd: None,
            last_fs_check: Instant::now() - Duration::from_secs(2),
            panel_opened_at: Instant::now(),
            was_focused_open: false,
        }
    }

    fn collapsed_bar_height(&self) -> f32 {
        if self.floating_bar {
            BAR_HEIGHT_FLOATING
        } else {
            BAR_HEIGHT_ATTACHED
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

    fn apply_preset(&mut self, id: &str) {
        self.preset_id = id.to_string();
        self.pal = AmbxstPalette::resolve(
            &self.preset_id,
            Color32::from_rgb(244, 168, 150),
            self.oled,
            self.light_mode,
        );
        self.opacity = self.pal.default_opacity;
        self.floating_bar = self.pal.default_bar_style.eq_ignore_ascii_case("floating");
        self.save_extra("ambxstPreset", json!(self.preset_id));
    }

    fn toggle_tab(&mut self, tab: NotchTab) {
        self.active_tab = if self.active_tab == tab {
            NotchTab::None
        } else {
            self.panel_opened_at = Instant::now();
            self.was_focused_open = false;
            tab
        };
        if self.active_tab == NotchTab::Launcher {
            self.launcher_query.clear();
            self.launcher_selected = 0;
            self.focus_search = true;
            self.need_activate = true;
        } else {
            self.focus_search = false;
            self.need_activate = false;
        }
    }

    /// Keeps the transparent viewport at a constant full-monitor size (1 pt shy of full height so
    /// DWM/G-Sync never flags it as fullscreen). `SetWindowRgn` clips rendering & click-through to
    /// the bar (+ any open panel), so clicking bar buttons NEVER resizes the WGL surface or blinks.
    fn sync_viewport_size(&mut self, ctx: &egui::Context) {
        let mon = primary_monitor();
        let scale = mon.dpi_scale.max(0.5);
        let want = Vec2::new(
            (mon.width() as f32) / scale,
            ((mon.height() as f32) / scale - 1.0).max(580.0),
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
                .and_then(|b| panel::decode_media_art(b, 96, true))
                .map(|img| ctx.load_texture("amb_media_art", img, TextureOptions::LINEAR));
        }
        self.running_wins = list_running_windows(std::process::id(), 10);
    }

    fn tick_pomodoro(&mut self) {
        if self.pomo_running && self.pomo_last_tick.elapsed() >= Duration::from_secs(1) {
            self.pomo_last_tick = Instant::now();
            if self.pomo_remaining_secs > 0 {
                self.pomo_remaining_secs -= 1;
            } else {
                self.pomo_running = false;
            }
        }
    }

    fn get_thumb(&mut self, ctx: &egui::Context, theme: &Value) -> Option<TextureHandle> {
        let id = theme.get("id").and_then(|v| v.as_str())?.to_string();
        if let Some(hit) = self.thumbs.get(&id) {
            return hit.clone();
        }
        let tex =
            themes::resolve_thumb_path(&self.resources_dir, &self.profile.themes_dir(), theme)
                .and_then(|p| decode_thumb_image(&p, 220))
                .map(|img| ctx.load_texture(format!("amb_{}", id), img, TextureOptions::LINEAR));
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

    fn format_clock(&self) -> String {
        let now = Zoned::now();
        if self.use_12h {
            now.strftime("%I:%M %p").to_string()
        } else {
            now.strftime("%H:%M").to_string()
        }
    }
}

impl eframe::App for AmbxstShellApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dock_h = self.collapsed_bar_height();
        self.dock.tick(true, AppBarEdge::Top, dock_h);
        self.reclaim_memory(ctx, self.active_tab != NotchTab::None);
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
            if self.active_tab != NotchTab::Launcher {
                self.prev_fg_hwnd = capture_other_foreground(std::process::id());
            }
            self.toggle_tab(NotchTab::Launcher);
            if self.active_tab == NotchTab::Launcher {
                activate_shell_window(sh_hwnd);
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else {
                restore_foreground_window(self.prev_fg_hwnd.take());
            }
            ctx.request_repaint();
        }
        if self.need_activate && self.active_tab == NotchTab::Launcher {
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
        self.tick_pomodoro();
        if self.last_gaps.elapsed() >= Duration::from_millis(650) {
            self.last_gaps = Instant::now();
            self.hypr_gaps.tick(
                self.hypr_gaps_on,
                self.hypr_auto_tile,
                12,
                10,
                dock_h as i32 + 2,
                if self.taskbar.is_hidden() { 0 } else { 48 },
                0,
                0,
                false,
            );
        }

        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.active_tab != NotchTab::None {
            let was_launcher = self.active_tab == NotchTab::Launcher;
            self.active_tab = NotchTab::None;
            if was_launcher {
                restore_foreground_window(self.prev_fg_hwnd.take());
            }
        }
        self.sync_viewport_size(ctx);
        let repaint_ms = if self.media_playing || self.active_tab != NotchTab::None {
            80
        } else {
            250
        };
        ctx.request_repaint_after(Duration::from_millis(repaint_ms));

        let pal = self.pal.clone();
        let bg_bar = with_alpha(pal.bg_base, self.opacity);
        let bg_panel = with_alpha(pal.bg_elevated, (self.opacity + 0.05).min(1.0));
        let screen = ctx.screen_rect();
        let phase = self.start_instant.elapsed().as_secs_f32();
        // Bar-only palette: pills and chips follow the bar opacity (panels keep `pal`).
        let bar_pal = pal.with_surface_alpha(self.opacity);

        // Exact top bar rectangle: attached = flush full width (zero corner gaps!),
        // floating = sleek inset pill.
        let bar_rect = if self.floating_bar {
            Rect::from_min_max(
                Pos2::new(screen.left() + 8.0, screen.top() + 4.0),
                Pos2::new(screen.right() - 8.0, screen.top() + 40.0),
            )
        } else {
            Rect::from_min_max(
                screen.min,
                Pos2::new(screen.right(), screen.top() + BAR_HEIGHT_ATTACHED),
            )
        };
        self.bar_rect = bar_rect;

        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                let pal = &bar_pal;
                // Paint preset-aware bar surface (solid / glass / aero / win95_bevel / halftone).
                let bar_rad = CornerRadius::same(if self.floating_bar {
                    pal.corner_radius.clamp(0.0, 14.0) as u8
                } else {
                    0
                });
                icons::paint_ambxst_surface(
                    ui.painter(),
                    bar_rect,
                    pal,
                    bg_bar,
                    bar_rad,
                    !self.floating_bar,
                );

                // Reserve center band for the signature Ambxst Compact Dynamic Notch pill (dead-center).
                let notch_w = 248.0_f32.min((bar_rect.width() * 0.24).max(196.0));
                let notch_h = 26.0_f32;
                let notch_rect = Rect::from_center_size(
                    Pos2::new(bar_rect.center().x, bar_rect.center().y),
                    Vec2::new(notch_w, notch_h),
                );

                let left_rect = Rect::from_min_max(
                    Pos2::new(bar_rect.left() + 12.0, bar_rect.top()),
                    Pos2::new(
                        (notch_rect.left() - 32.0).max(bar_rect.left() + 120.0),
                        bar_rect.bottom(),
                    ),
                );
                let right_rect = Rect::from_min_max(
                    Pos2::new(
                        (notch_rect.right() + 32.0).min(bar_rect.right() - 120.0),
                        bar_rect.top(),
                    ),
                    Pos2::new(bar_rect.right() - 14.0, bar_rect.bottom()),
                );

                // ---- LEFT BAR GROUP (strictly vertically centered) ----
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(left_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        // Ambxst Mascot Emblem Button
                        let (mr, mresp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                        let mbg = if self.active_tab == NotchTab::Launcher {
                            pal.accent
                        } else if mresp.hovered() {
                            pal.bg_hover
                        } else {
                            pal.bg_control
                        };
                        ui.painter().circle_filled(mr.center(), 13.0, mbg);
                        let (body_c, eye_c) = if self.active_tab == NotchTab::Launcher {
                            (pal.on_accent, pal.accent)
                        } else {
                            (pal.accent, pal.bg_base)
                        };
                        icons::draw_ambxst_mascot(
                            ui.painter(),
                            Rect::from_center_size(mr.center(), Vec2::splat(16.0)),
                            body_c,
                            eye_c,
                        );
                        if mresp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Ambxst App Launcher (Alt / Ctrl+Alt+Space)")
                            .clicked()
                        {
                            self.toggle_tab(NotchTab::Launcher);
                        }

                        // Workspace capsule (1..5 pills — real animated Windows Virtual Desktop switch!)
                        let ws_pill_w = 5.0 * 20.0 + 4.0 * 3.0 + 10.0;
                        let (ws_cap, ws_cap_resp) =
                            ui.allocate_exact_size(Vec2::new(ws_pill_w, 26.0), Sense::hover());
                        // `contains_pointer`, not `hovered`: the 1..5 buttons drawn on top would
                        // otherwise swallow the hover and the wheel only worked between them.
                        let scroll = ui.input(|i| i.raw_scroll_delta.y);
                        if scroll != 0.0 {
                            let sh = self.dock.hwnd();
                            if pointer_over_rect(&ws_cap_resp, ws_cap, sh) {
                                self.ws.scroll(scroll, 5, sh);
                            }
                        }
                        ui.painter()
                            .rect_filled(ws_cap, CornerRadius::same(13), pal.bg_control);
                        ui.painter().rect_stroke(
                            ws_cap,
                            CornerRadius::same(13),
                            Stroke::new(1.0_f32, pal.border.gamma_multiply(0.55)),
                            StrokeKind::Inside,
                        );
                        for ws in 0..5 {
                            let sel = self.ws.active() == ws;
                            let cx = ws_cap.left() + 15.0 + ws as f32 * 23.0;
                            let wr = Rect::from_center_size(
                                Pos2::new(cx, ws_cap.center().y),
                                Vec2::splat(20.0),
                            );
                            let wresp = ui
                                .interact(wr, ui.id().with(("amb_ws", ws)), Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!("Workspace {} (Alt+{})", ws + 1, ws + 1));
                            let fill = if sel {
                                pal.accent
                            } else if wresp.hovered() {
                                pal.bg_hover
                            } else {
                                Color32::TRANSPARENT
                            };
                            if fill.a() > 0 {
                                ui.painter().circle_filled(wr.center(), 10.0, fill);
                            }
                            ui.painter().text(
                                wr.center(),
                                Align2::CENTER_CENTER,
                                format!("{}", ws + 1),
                                FontId::proportional(11.0),
                                if sel { pal.on_accent } else { pal.text_muted },
                            );
                            if wresp.clicked() {
                                let sh = self.dock.hwnd();
                                self.ws.switch_to(ws, sh);
                            }
                        }

                        // Subtle separator before running windows
                        if !self.running_wins.is_empty() {
                            icons::bar_separator(ui, 22.0, pal.border.gamma_multiply(0.65));
                        }

                        // Up to 2 framed running window pills (clean ellipsis, generous breathing room)
                        let win_cap = if left_rect.width() > 500.0 { 2 } else { 1 };
                        for w in self.running_wins.iter().take(win_cap) {
                            let short = icons::ellipsize(&w.title, 22);
                            let (bg, border_c, fg) = if w.is_foreground {
                                (pal.bg_control, pal.accent.gamma_multiply(0.60), pal.text)
                            } else {
                                (
                                    pal.bg_elevated,
                                    pal.border.gamma_multiply(0.45),
                                    pal.text_muted,
                                )
                            };
                            if icons::bar_chip(
                                ui,
                                Some("window"),
                                &short,
                                24.0,
                                bg,
                                pal.bg_hover,
                                border_c,
                                if w.is_foreground {
                                    pal.accent
                                } else {
                                    pal.text_muted
                                },
                                fg,
                                11,
                            )
                            .on_hover_text(&w.title)
                            .clicked()
                            {
                                focus_window(w.hwnd);
                            }
                        }
                    },
                );

                // ---- CENTER SIGNATURE COMPACT DYNAMIC NOTCH PILL ----
                self.render_compact_notch_pill(ui, notch_rect, pal, phase);

                // ---- RIGHT BAR GROUP (strictly vertically centered) ----
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(Layout::right_to_left(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;

                        // Close Ambxst Shell
                        if icons::bar_icon_btn(
                            ui,
                            "close",
                            26.0,
                            13.0,
                            pal.text_muted,
                            pal.bg_hover,
                            None,
                            13,
                        )
                        .on_hover_text("Close Ambxst Shell")
                        .clicked()
                        {
                            self.save_extra("ambxstEnabled", json!(false));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }

                        // Power menu button
                        if icons::bar_icon_btn(
                            ui,
                            "power",
                            26.0,
                            14.0,
                            if self.active_tab == NotchTab::Power {
                                pal.on_accent
                            } else {
                                pal.error
                            },
                            pal.bg_hover,
                            (self.active_tab == NotchTab::Power).then_some(pal.error),
                            13,
                        )
                        .on_hover_text("Session & Power")
                        .clicked()
                        {
                            self.toggle_tab(NotchTab::Power);
                        }

                        // Clock chip (opens Home notch)
                        let clock_str = self.format_clock();
                        if icons::bar_chip(
                            ui,
                            None,
                            &clock_str,
                            24.0,
                            pal.bg_control,
                            pal.bg_hover,
                            pal.border.gamma_multiply(0.55),
                            pal.accent,
                            pal.text,
                            11,
                        )
                        .on_hover_text("Open Dynamic Notch Dashboard")
                        .clicked()
                        {
                            self.toggle_tab(NotchTab::Home);
                        }

                        // System settings gear
                        if icons::bar_icon_btn(
                            ui,
                            "settings",
                            26.0,
                            14.5,
                            if self.active_tab == NotchTab::System {
                                pal.on_accent
                            } else {
                                pal.text
                            },
                            pal.bg_hover,
                            (self.active_tab == NotchTab::System).then_some(pal.accent),
                            13,
                        )
                        .on_hover_text("System & Window Controls")
                        .clicked()
                        {
                            self.toggle_tab(NotchTab::System);
                        }

                        // Themes & Presets palette button
                        if icons::bar_icon_btn(
                            ui,
                            "palette",
                            26.0,
                            14.5,
                            if self.active_tab == NotchTab::Themes {
                                pal.on_accent
                            } else {
                                pal.accent
                            },
                            pal.bg_hover,
                            (self.active_tab == NotchTab::Themes).then_some(pal.accent),
                            13,
                        )
                        .on_hover_text("Ambxst Presets & Wallpapers")
                        .clicked()
                        {
                            self.toggle_tab(NotchTab::Themes);
                        }

                        icons::bar_separator(ui, 22.0, pal.border.gamma_multiply(0.55));

                        // Volume chip (click mute, scroll adjusts +/- 4%)
                        let vol_lbl = if self.vol_muted {
                            "Mute".to_string()
                        } else {
                            format!("{:.0}%", self.vol_scalar * 100.0)
                        };
                        let vol_ico = if self.vol_muted { "mute" } else { "volume" };
                        let vol_resp = icons::bar_chip(
                            ui,
                            Some(vol_ico),
                            &vol_lbl,
                            24.0,
                            Color32::TRANSPARENT,
                            pal.bg_hover,
                            Color32::TRANSPARENT,
                            if self.vol_muted {
                                pal.error
                            } else {
                                pal.accent
                            },
                            pal.text,
                            10,
                        )
                        .on_hover_text("Click to mute · Scroll to adjust volume");
                        if vol_resp.clicked() {
                            self.vol_muted = !self.vol_muted;
                            self.audio.set_mute(self.vol_muted);
                        }
                        if vol_resp.hovered() {
                            let scroll = ui.input(|i| i.raw_scroll_delta.y);
                            if scroll.abs() > 1.0 {
                                let step = if scroll > 0.0 { 0.04 } else { -0.04 };
                                self.vol_scalar = (self.vol_scalar + step).clamp(0.0, 1.0);
                                self.audio.set_volume(self.vol_scalar);
                            }
                        }

                        // CPU chip
                        let cpu_lbl = format!("{:.0}%", self.cpu_pct);
                        if icons::bar_chip(
                            ui,
                            Some("cpu"),
                            &cpu_lbl,
                            24.0,
                            Color32::TRANSPARENT,
                            pal.bg_hover,
                            Color32::TRANSPARENT,
                            pal.text_muted,
                            pal.text_muted,
                            10,
                        )
                        .on_hover_text(format!(
                            "CPU {:.0}% · RAM {:.0}% · Disk {:.0}%",
                            self.cpu_pct, self.ram_pct, self.disk_pct
                        ))
                        .clicked()
                        {
                            self.toggle_tab(NotchTab::System);
                        }
                    },
                );
            });

        // ---- EXPANDED AMBXST DYNAMIC NOTCH (Left Vector Rail + 5-Tab Pane) ----
        let mut rgn_parts = Vec::with_capacity(2);
        if self.floating_bar {
            rgn_parts.push(RegionPart::RoundRect(
                bar_rect.left().round() as i32,
                bar_rect.top().round() as i32,
                bar_rect.width().round() as i32,
                bar_rect.height().round() as i32,
                pal.corner_radius.clamp(0.0, 14.0) as i32,
            ));
        } else {
            rgn_parts.push(RegionPart::Rect(
                bar_rect.left().round() as i32,
                bar_rect.top().round() as i32,
                bar_rect.width().round() as i32,
                bar_rect.height().round() as i32,
            ));
        }

        if self.active_tab == NotchTab::Launcher {
            if screen.height() < 360.0 {
                ctx.request_repaint();
            } else {
                let theme = PanelTheme::ambxst(&pal, bg_panel);
                let rofi = panel::rofi_rect(screen, 640.0, 496.0);
                rgn_parts.push(RegionPart::RoundRect(
                    rofi.left().round() as i32,
                    rofi.top().round() as i32,
                    rofi.width().round() as i32,
                    rofi.height().round() as i32,
                    theme.radius as i32,
                ));
                egui::Area::new(egui::Id::new("ambxst_rofi_launcher"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(rofi.min)
                    .show(ctx, |ui| {
                        icons::paint_ambxst_surface(
                            ui.painter(),
                            rofi,
                            &pal,
                            theme.fill,
                            CornerRadius::same(theme.radius),
                            false,
                        );
                        ui.painter().rect_stroke(
                            rofi,
                            CornerRadius::same(theme.radius),
                            Stroke::new(2.0_f32, pal.accent.gamma_multiply(0.82)),
                            StrokeKind::Inside,
                        );
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(rofi.shrink(16.0))
                                .layout(Layout::top_down(Align::Min)),
                            |ui| self.render_launcher_tab(ctx, ui, &theme),
                        );
                    });
                let focused = ctx.input(|i| i.focused);
                if focused {
                    self.was_focused_open = true;
                } else if self.was_focused_open
                    && self.panel_opened_at.elapsed() > Duration::from_millis(350)
                {
                    self.active_tab = NotchTab::None;
                }
                if panel::clicked_outside(ctx, &[rofi, self.bar_rect]) {
                    self.active_tab = NotchTab::None;
                }
            }
        } else if self.active_tab != NotchTab::None {
            let theme = PanelTheme::ambxst(&pal, bg_panel);
            let top = self.bar_rect.bottom() + 6.0;
            let slot = panel::panel_rect(ctx.screen_rect(), Anchor::Center, top, 780.0);
            let card_rect =
                Rect::from_min_size(slot.min, Vec2::new(slot.width(), slot.height().min(392.0)));
            rgn_parts.push(RegionPart::RoundRect(
                card_rect.left().round() as i32,
                card_rect.top().round() as i32,
                card_rect.width().round() as i32,
                card_rect.height().round() as i32,
                theme.radius as i32,
            ));

            let area_resp = egui::Area::new(egui::Id::new("ambxst_notch"))
                .order(egui::Order::Foreground)
                .fixed_pos(slot.min)
                .show(ctx, |ui| {
                    icons::paint_ambxst_surface(
                        ui.painter(),
                        card_rect,
                        &pal,
                        theme.fill,
                        CornerRadius::same(theme.radius),
                        false,
                    );

                    let inner_rect = card_rect.shrink(12.0);
                    let rail_rect =
                        Rect::from_min_size(inner_rect.min, Vec2::new(42.0, inner_rect.height()));
                    let div_x = rail_rect.right() + 6.0;
                    ui.painter().vline(
                        div_x,
                        inner_rect.y_range(),
                        Stroke::new(1.0_f32, pal.border.gamma_multiply(0.6)),
                    );
                    let content_rect = Rect::from_min_max(
                        Pos2::new(div_x + 10.0, inner_rect.top()),
                        inner_rect.max,
                    );

                    self.render_notch_rail(ui, rail_rect, &pal);

                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(content_rect)
                            .layout(Layout::top_down(Align::Min)),
                        |ui| match self.active_tab {
                            NotchTab::Home => self.render_home_tab(ui, &theme),
                            NotchTab::Themes => self.render_themes_tab(ctx, ui, &theme),
                            NotchTab::System => self.render_system_tab(ui, &theme),
                            NotchTab::Power => self.render_power_tab(ui, &theme),
                            NotchTab::Launcher | NotchTab::None => {}
                        },
                    );
                });
            let focused = ctx.input(|i| i.focused);
            if focused {
                self.was_focused_open = true;
            } else if self.was_focused_open
                && self.panel_opened_at.elapsed() > Duration::from_millis(350)
                // Focus went to the Windows quick settings flyout a toggle opened: stay open
                // so the same toggle can close it again.
                && !self.quick_flyout.any_open()
            {
                self.active_tab = NotchTab::None;
            }
            let notch_bounds = card_rect.union(area_resp.response.rect);
            if panel::clicked_outside(ctx, &[notch_bounds, self.bar_rect]) {
                self.active_tab = NotchTab::None;
            }
        }
        // Bottom app dock (pinned apps + open windows).
        let dock_style = DockStyle {
            bg: pal.bg_elevated,
            border: pal.border.gamma_multiply(0.55),
            hover: pal.bg_hover,
            accent: pal.accent,
            text: pal.text,
            muted: pal.text_muted,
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
            Some(DockAction::OpenLauncher) => self.toggle_tab(NotchTab::Launcher),
            Some(DockAction::PinnedChanged(list)) => {
                self.save_extra("ambxstPinnedApps", json!(list))
            }
            None => {}
        }
        self.dock.set_region(&rgn_parts);
    }
}

impl AmbxstShellApp {
    /// Signature Ambxst centered Compact Dynamic Notch pill (mascot + play/pause + wave + label + chevron).
    fn render_compact_notch_pill(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        pal: &AmbxstPalette,
        phase: f32,
    ) {
        let open = self.active_tab != NotchTab::None;
        let play_center = Pos2::new(rect.left() + 36.0, rect.center().y);
        let play_rect = Rect::from_center_size(play_center, Vec2::splat(20.0));

        // Interact with play button first, then the outer pill so clicking play doesn't toggle notch.
        let play_resp = ui
            .interact(play_rect, ui.id().with("amb_notch_play"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if self.media_playing {
                "Pause media"
            } else {
                "Play media"
            });
        let pill_resp = ui
            .interact(rect, ui.id().with("amb_notch_pill"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Toggle Ambxst Dynamic Notch");

        let p = ui.painter();
        let pill_bg = if open {
            pal.bg_hover
        } else if pill_resp.hovered() {
            pal.bg_control
        } else {
            pal.bg_elevated
        };
        let border_col = if open || pill_resp.hovered() {
            pal.accent.gamma_multiply(0.75)
        } else {
            pal.border.gamma_multiply(0.85)
        };
        p.rect_filled(rect, CornerRadius::same(13), pill_bg);
        p.rect_stroke(
            rect,
            CornerRadius::same(13),
            Stroke::new(1.0_f32, border_col),
            StrokeKind::Inside,
        );

        // 1. Mini Ambxst mascot badge on left
        let art_center = Pos2::new(rect.left() + 14.0, rect.center().y);
        p.circle_filled(
            art_center,
            9.5,
            Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 38),
        );
        icons::draw_ambxst_mascot(
            p,
            Rect::from_center_size(art_center, Vec2::splat(13.0)),
            pal.accent,
            pal.bg_base,
        );

        // 2. Play/Pause circle button
        p.circle_filled(
            play_center,
            9.0,
            if play_resp.hovered() {
                pal.accent
            } else {
                pal.bg_control
            },
        );
        icons::draw_icon(
            p,
            Rect::from_center_size(play_center, Vec2::splat(10.0)),
            if self.media_playing { "pause" } else { "play" },
            if play_resp.hovered() {
                pal.on_accent
            } else {
                pal.accent
            },
        );

        // 3. Animated 7-bar audio wave equalizer
        let wave_x0 = rect.left() + 52.0;
        let bars = 7usize;
        for i in 0..bars {
            let amp = if self.media_playing {
                0.35 + 0.65 * ((phase * 5.2 + i as f32 * 0.9).sin().abs())
            } else {
                0.24 + 0.14 * ((phase * 1.4 + i as f32 * 0.7).sin() * 0.5 + 0.5)
            };
            let bh = (amp * 13.0).clamp(3.0, 13.0);
            let bx = wave_x0 + i as f32 * 4.2;
            p.rect_filled(
                Rect::from_center_size(Pos2::new(bx, rect.center().y), Vec2::new(2.2, bh)),
                CornerRadius::same(1),
                if self.media_playing {
                    pal.media_accent
                } else {
                    pal.accent.gamma_multiply(0.75)
                },
            );
        }

        // 4. Ellipsized track or Pomodoro or preset identity (no duplicate clock!)
        let label_text = if !self.media_title.is_empty() {
            icons::ellipsize(&self.media_title, 20)
        } else if self.pomo_running {
            format!(
                "Focus {:02}:{:02}",
                self.pomo_remaining_secs / 60,
                self.pomo_remaining_secs % 60
            )
        } else {
            pal.name.to_string()
        };
        let text_left = wave_x0 + bars as f32 * 4.2 + 6.0;
        let text_right = rect.right() - 24.0;
        let max_tw = (text_right - text_left).max(20.0);
        let galley = p.layout(label_text, FontId::proportional(11.5), pal.text, max_tw);
        p.with_clip_rect(Rect::from_min_max(
            Pos2::new(text_left, rect.top()),
            Pos2::new(text_right, rect.bottom()),
        ))
        .galley(
            Pos2::new(text_left, rect.center().y - galley.size().y * 0.5),
            galley,
            pal.text,
        );

        // 5. Right expand/collapse chevron
        let chev_center = Pos2::new(rect.right() - 13.0, rect.center().y);
        icons::draw_icon(
            p,
            Rect::from_center_size(chev_center, Vec2::splat(11.0)),
            if open { "chevron_up" } else { "chevron_down" },
            pal.text_muted,
        );

        if play_resp.clicked() {
            self.media_bridge.send_command("playPause");
        } else if pill_resp.clicked() {
            if self.active_tab == NotchTab::None {
                self.toggle_tab(NotchTab::Home);
            } else {
                self.active_tab = NotchTab::None;
            }
        }
    }

    /// Signature 42px vertical icon rail on the left edge of the expanded Ambxst Notch.
    /// Top 5 tab buttons and bottom 2 utility buttons live in non-overlapping rects (zero collision).
    fn render_notch_rail(&mut self, ui: &mut egui::Ui, rail_rect: Rect, pal: &AmbxstPalette) {
        let top_rect = Rect::from_min_max(
            rail_rect.min,
            Pos2::new(rail_rect.right(), rail_rect.top() + 210.0),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(top_rect)
                .layout(Layout::top_down(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let tabs = [
                    (NotchTab::Home, "home", "Home Dashboard"),
                    (NotchTab::Themes, "palette", "Presets & Wallpapers"),
                    (NotchTab::System, "heart", "System & HyprGaps"),
                    (NotchTab::Launcher, "apps", "App Launcher"),
                    (NotchTab::Power, "power", "Session & Power"),
                ];
                for (tab, ico, tip) in tabs {
                    let active = self.active_tab == tab;
                    let active_fill = if tab == NotchTab::Power {
                        pal.error
                    } else {
                        pal.accent
                    };
                    let icon_col = if active {
                        pal.on_accent
                    } else if tab == NotchTab::Power {
                        pal.error
                    } else {
                        pal.text_muted
                    };
                    if icons::bar_icon_btn(
                        ui,
                        ico,
                        34.0,
                        16.5,
                        icon_col,
                        pal.bg_hover,
                        active.then_some(active_fill),
                        11,
                    )
                    .on_hover_text(tip)
                    .clicked()
                    {
                        self.active_tab = tab;
                        if tab == NotchTab::Launcher {
                            self.launcher_selected = 0;
                            self.focus_search = true;
                            self.panel_opened_at = Instant::now();
                        } else {
                            self.focus_search = false;
                        }
                    }
                }
            },
        );

        let bot_rect = Rect::from_min_max(
            Pos2::new(
                rail_rect.left(),
                (rail_rect.bottom() - 80.0).max(top_rect.bottom() + 8.0),
            ),
            rail_rect.max,
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(bot_rect)
                .layout(Layout::bottom_up(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if icons::bar_icon_btn(
                    ui,
                    "chevron_up",
                    32.0,
                    15.0,
                    pal.text_muted,
                    pal.bg_hover,
                    None,
                    10,
                )
                .on_hover_text("Collapse Notch")
                .clicked()
                {
                    self.active_tab = NotchTab::None;
                }
                if icons::bar_icon_btn(
                    ui,
                    "settings",
                    32.0,
                    15.0,
                    pal.text_muted,
                    pal.bg_hover,
                    None,
                    10,
                )
                .on_hover_text("Open DiyarDesk Settings")
                .clicked()
                {
                    let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "settings" }), 500);
                }
            },
        );
    }

    fn render_home_tab(&mut self, ui: &mut egui::Ui, t: &PanelTheme) {
        let pal = self.pal.clone();
        self.radios.poll();
        self.quick_flyout.track();
        let radio_states = self.radios.states();
        let phase = self.start_instant.elapsed().as_secs_f32();
        ui.columns(3, |cols| {
            // Column 0: Media Card with wavy progress ring + vector transport + volume
            let ui = &mut cols[0];
            Frame::new()
                .fill(pal.bg_control)
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.55)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.set_min_height(338.0);
                    ui.vertical_centered(|ui| {
                        // Circular media ring with mascot
                        let (rr, _) = ui.allocate_exact_size(Vec2::splat(96.0), Sense::hover());
                        let p = ui.painter();
                        let c = rr.center();
                        p.circle_stroke(
                            c,
                            42.0,
                            Stroke::new(3.0_f32, pal.border.gamma_multiply(0.7)),
                        );
                        // Animated wavy accent ring when playing (48 unique vertices, no duplicate seam)
                        let mut ring_pts = Vec::with_capacity(48);
                        for i in 0..48 {
                            let a = (i as f32 / 48.0) * std::f32::consts::TAU;
                            let ripple = if self.media_playing {
                                (a * 6.0 + phase * 4.5).sin() * 2.4
                            } else {
                                0.0
                            };
                            let rad = 42.0 + ripple;
                            ring_pts.push(Pos2::new(c.x + rad * a.cos(), c.y + rad * a.sin()));
                        }
                        p.add(Shape::closed_line(
                            ring_pts,
                            Stroke::new(2.5_f32, pal.media_accent),
                        ));
                        p.circle_filled(c, 32.0, pal.bg_elevated);
                        if let Some(ref art) = self.media_art_tex {
                            let art_rect = Rect::from_center_size(c, Vec2::splat(64.0));
                            p.image(
                                art.id(),
                                art_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        } else {
                            icons::draw_ambxst_mascot(
                                p,
                                Rect::from_center_size(c, Vec2::splat(30.0)),
                                pal.accent,
                                pal.bg_base,
                            );
                        }

                        ui.add_space(10.0);
                        let title = if self.media_title.is_empty() {
                            "Nothing Playing".to_string()
                        } else {
                            icons::ellipsize(&self.media_title, 22)
                        };
                        ui.label(RichText::new(title).strong().size(13.0).color(t.text));
                        let artist = if !self.media_artist.is_empty() {
                            icons::ellipsize(&self.media_artist, 24)
                        } else if !self.media_source.is_empty() {
                            icons::ellipsize(&self.media_source, 24)
                        } else {
                            "Windows SMTC".to_string()
                        };
                        ui.label(RichText::new(artist).size(11.0).color(t.muted));

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            let row_w = 104.0;
                            let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                            ui.add_space(pad);
                            if panel::icon_btn_vec(ui, "prev", t).clicked() {
                                self.media_bridge.send_command("prev");
                            }
                            ui.add_space(4.0);
                            if panel::icon_btn_vec_tinted(
                                ui,
                                if self.media_playing { "pause" } else { "play" },
                                pal.on_accent,
                                true,
                                t,
                            )
                            .clicked()
                            {
                                self.media_bridge.send_command("playPause");
                            }
                            ui.add_space(4.0);
                            if panel::icon_btn_vec(ui, "next", t).clicked() {
                                self.media_bridge.send_command("next");
                            }
                        });
                    });

                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        let ico = if self.vol_muted { "mute" } else { "volume" };
                        if panel::icon_btn_vec_tinted(
                            ui,
                            ico,
                            if self.vol_muted {
                                pal.error
                            } else {
                                pal.accent
                            },
                            false,
                            t,
                        )
                        .clicked()
                        {
                            self.vol_muted = !self.vol_muted;
                            self.audio.set_mute(self.vol_muted);
                        }
                        ui.spacing_mut().slider_width = (ui.available_width() - 48.0).max(50.0);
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

            // Column 1: 5 Vector Quick Toggles + Month Calendar
            let ui = &mut cols[1];
            panel::section(ui, "Quick toggles", t);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (kind, icon, name) in [
                    (RadioKind::Wifi, "wifi", "Wi-Fi"),
                    (RadioKind::Bluetooth, "bluetooth", "Bluetooth"),
                ] {
                    // Lit = radio on in Windows; click opens / closes the Windows panel.
                    let on =
                        radio_states.get(kind).unwrap_or(false) || self.quick_flyout.is_open(kind);
                    let hint = match radio_states.get(kind) {
                        Some(true) => format!("{name}: on"),
                        Some(false) => format!("{name}: off"),
                        None => name.to_string(),
                    };
                    if panel::icon_btn_vec_tinted(ui, icon, t.text, on, t)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        self.quick_flyout.toggle(kind);
                    }
                }
                if panel::icon_btn_vec_tinted(ui, "dnd", t.text, self.dnd, t)
                    .on_hover_text("Do Not Disturb")
                    .clicked()
                {
                    self.dnd = !self.dnd;
                }
                if panel::icon_btn_vec_tinted(ui, "coffee", t.text, self.caffeine_on, t)
                    .on_hover_text("Keep Awake")
                    .clicked()
                {
                    self.caffeine_on = !self.caffeine_on;
                }
                if panel::icon_btn_vec_tinted(ui, "gamepad", t.text, self.game_mode, t)
                    .on_hover_text("Game Mode (Pause Wallpaper)")
                    .clicked()
                {
                    self.game_mode = !self.game_mode;
                    let _ = send_ipc_request(
                        &self.pipe_name,
                        &json!({ "cmd": if self.game_mode { "pause" } else { "resume" } }),
                        500,
                    );
                }
                if panel::icon_btn_vec_tinted(ui, "sun", pal.warn, self.blue_light_on, t)
                    .on_hover_text("Blue Light Filter")
                    .clicked()
                {
                    self.blue_light_on = !self.blue_light_on;
                    self.blue_light.set_enabled(self.blue_light_on);
                    self.save_extra("ambxstBlueLight", json!(self.blue_light_on));
                }
            });

            let now = Zoned::now();
            panel::section(ui, &now.strftime("%B %Y").to_string(), t);
            panel::month_grid(
                ui,
                now.year() as i32,
                now.month() as u32,
                now.day() as u32,
                t,
            );

            // Column 2: Pomodoro Focus Timer + Solar Arc
            let ui = &mut cols[2];
            panel::section(ui, "Focus timer", t);
            Frame::new()
                .fill(pal.bg_control)
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.55)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{:02}:{:02}",
                                self.pomo_remaining_secs / 60,
                                self.pomo_remaining_secs % 60
                            ))
                            .size(30.0)
                            .strong()
                            .color(pal.accent),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let row_w = 138.0;
                            let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                            ui.add_space(pad);
                            let lbl = if self.pomo_running { "Pause" } else { "Start" };
                            if panel::chip(ui, self.pomo_running, lbl, t).clicked() {
                                self.pomo_running = !self.pomo_running;
                                self.pomo_last_tick = Instant::now();
                            }
                            if panel::chip(ui, false, "Reset 25m", t).clicked() {
                                self.pomo_running = false;
                                self.pomo_remaining_secs = 25 * 60;
                            }
                        });
                    });
                });

            panel::section(ui, "Daylight arc", t);
            let hour = now.hour() as f32 + now.minute() as f32 / 60.0;
            let prog = ((hour - 6.0) / 12.0).clamp(0.0, 1.0);
            let w = ui.available_width();
            let (arc, _) = ui.allocate_exact_size(Vec2::new(w, 66.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(arc, CornerRadius::same(12), pal.bg_control);
            painter.rect_stroke(
                arc,
                CornerRadius::same(12),
                Stroke::new(1.0_f32, pal.border.gamma_multiply(0.55)),
                StrokeKind::Inside,
            );
            let pt = |p: f32| {
                Pos2::new(
                    arc.left() + 18.0 + p * (arc.width() - 36.0),
                    arc.bottom() - 14.0 - (p * std::f32::consts::PI).sin() * 36.0,
                )
            };
            let pts: Vec<Pos2> = (0..=32).map(|i| pt(i as f32 / 32.0)).collect();
            painter.add(Shape::line(
                pts,
                Stroke::new(1.6_f32, pal.border.gamma_multiply(0.9)),
            ));
            let sun_pos = pt(prog);
            painter.circle_filled(
                sun_pos,
                10.0,
                Color32::from_rgba_unmultiplied(pal.warn.r(), pal.warn.g(), pal.warn.b(), 55),
            );
            painter.circle_filled(sun_pos, 5.5, pal.warn);
            ui.add_space(6.0);
            ui.label(
                RichText::new(now.strftime("%A, %d %B %Y").to_string())
                    .size(11.5)
                    .color(t.muted),
            );
        });
    }

    fn render_themes_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, t: &PanelTheme) {
        panel::section(ui, "Ambxst presets", t);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for &(id, name) in AMBXST_PRESETS {
                let sample =
                    AmbxstPalette::resolve(id, Color32::from_rgb(244, 168, 150), false, false);
                let sel = self.preset_id == id;
                let (bg, fg, stroke_c) = if sel {
                    (t.accent, t.on_accent, t.accent)
                } else {
                    (t.control, t.text, t.border.gamma_multiply(0.6))
                };
                let font = FontId::proportional(11.5);
                let galley = ui.painter().layout_no_wrap(name.to_string(), font, fg);
                let w = galley.size().x + 30.0;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click());
                let fill = if !sel && resp.hovered() { t.hover } else { bg };
                let p = ui.painter();
                p.rect_filled(r, CornerRadius::same(13), fill);
                p.rect_stroke(
                    r,
                    CornerRadius::same(13),
                    Stroke::new(1.0_f32, stroke_c),
                    StrokeKind::Inside,
                );
                // Dual swatch circle showing preset bg + accent
                let dot_c = Pos2::new(r.left() + 12.0, r.center().y);
                p.circle_filled(dot_c, 6.0, sample.bg_base);
                p.circle_filled(dot_c, 3.2, sample.accent);
                p.galley(
                    Pos2::new(r.left() + 23.0, r.center().y - galley.size().y * 0.5),
                    galley,
                    fg,
                );
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.apply_preset(id);
                }
            }
        });

        ui.add_space(4.0);
        ui.columns(4, |cols| {
            if panel::switch_row(&mut cols[0], &mut self.oled, "OLED", t) {
                let v = self.oled;
                self.save_extra("ambxstOled", json!(v));
                self.apply_preset(&self.preset_id.clone());
            }
            if panel::switch_row(&mut cols[1], &mut self.light_mode, "Light", t) {
                let v = self.light_mode;
                self.save_extra("ambxstLightMode", json!(v));
                self.apply_preset(&self.preset_id.clone());
            }
            if panel::switch_row(&mut cols[2], &mut self.use_12h, "12h clock", t) {
                let v = self.use_12h;
                self.save_extra("ambxstUse12h", json!(v));
            }
            if panel::switch_row(&mut cols[3], &mut self.floating_bar, "Floating bar", t) {
                let style = if self.floating_bar {
                    "floating"
                } else {
                    "attached"
                };
                self.save_extra("ambxstBarStyle", json!(style));
            }
        });

        panel::section(ui, "Live wallpapers", t);
        let themes_copy = self.all_themes.clone();
        let mut pick: Option<String> = None;
        let gap = 10.0;
        let tile_w = ((ui.available_width() - gap * 3.0) / 4.0).floor();
        let tile = Vec2::new(tile_w, (tile_w * 0.54).round());
        egui::ScrollArea::vertical()
            .id_salt("amb_walls")
            .max_height(ui.available_height())
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for row in themes_copy.chunks(4) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for th in row {
                            let id = th.get("id").and_then(|v| v.as_str()).unwrap_or("");
                            let raw = th.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                            let lbl = self.i18n.theme_name(id, raw);
                            let tex = self.get_thumb(ctx, th);
                            let sel = self.current_theme == id;
                            if panel::thumb_tile(ui, tex.as_ref(), &lbl, tile, sel, t).clicked() {
                                pick = Some(id.to_string());
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        if let Some(tid) = pick {
            let _ = send_ipc_request(
                &self.pipe_name,
                &json!({ "cmd": "set-theme", "theme": tid }),
                800,
            );
            self.current_theme = tid;
        }
    }

    fn render_system_tab(&mut self, ui: &mut egui::Ui, t: &PanelTheme) {
        let pal = self.pal.clone();
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            panel::section(ui, "System telemetry", t);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                icons::draw_arc_gauge(
                    ui,
                    "CPU",
                    self.cpu_pct,
                    pal.accent,
                    pal.bg_control,
                    pal.text,
                    pal.text_muted,
                    82.0,
                );
                icons::draw_arc_gauge(
                    ui,
                    "RAM",
                    self.ram_pct,
                    pal.success,
                    pal.bg_control,
                    pal.text,
                    pal.text_muted,
                    82.0,
                );
                icons::draw_arc_gauge(
                    ui,
                    "Disk C:",
                    self.disk_pct,
                    pal.warn,
                    pal.bg_control,
                    pal.text,
                    pal.text_muted,
                    82.0,
                );
            });
            ui.add_space(8.0);
            panel::section(ui, "Appearance", t);
            if panel::slider_row(
                ui,
                "Bar opacity",
                egui::Slider::new(&mut self.opacity, 0.25..=1.0).fixed_decimals(2),
                t,
            )
            .changed()
            {
                let v = self.opacity;
                self.save_extra("ambxstOpacity", json!(v));
            }

            let ui = &mut cols[1];
            panel::section(ui, "Windows & HyprGaps", t);
            if panel::switch_row(ui, &mut self.hypr_gaps_on, "Window gaps (HyprGaps)", t) {
                let v = self.hypr_gaps_on;
                self.save_extra("ambxstHyprGaps", json!(v));
                if !v {
                    self.hypr_gaps.restore_all();
                }
            }
            if panel::switch_row(ui, &mut self.hypr_auto_tile, "Master/stack auto-tiling", t) {
                let v = self.hypr_auto_tile;
                self.save_extra("ambxstHyprAutoTile", json!(v));
            }
            let mut hide_tb = self.taskbar.is_hidden();
            if panel::switch_row(ui, &mut hide_tb, "Hide Windows taskbar", t) {
                self.taskbar.set_hidden(hide_tb);
                self.save_extra("ambxstHideTaskbar", json!(hide_tb));
            }
            if panel::switch_row(ui, &mut self.blue_light_on, "Blue light filter", t) {
                self.blue_light.set_enabled(self.blue_light_on);
                self.save_extra("ambxstBlueLight", json!(self.blue_light_on));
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
                        self.save_extra("ambxstLauncherKey", json!(id));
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
                        self.save_extra("ambxstWsTransition", json!(id));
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
                        self.save_extra("ambxstWsHotkey", json!(id));
                    }
                }
            });
        });
        let _ = &self.bar_pos;
    }

    fn render_launcher_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, t: &PanelTheme) {
        let key_down = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown));
        let key_up = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowUp));
        let key_enter = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
        let quick_f = consume_quick_fkey(ctx);

        enum AmbRow {
            Calc(String),
            Wall(String, String, Value),
            Preset(String, String, Color32),
            App(String, String, PathBuf),
        }

        let build_rows = |q_raw: &str,
                          all_themes: &[Value],
                          i18n: &I18n,
                          apps: &AppIndexer,
                          oled: bool,
                          light: bool|
         -> Vec<AmbRow> {
            let trimmed = q_raw.trim();
            let low = trimmed.to_lowercase();
            let mut rows = Vec::new();
            if low.starts_with("@preset") {
                let q = low.strip_prefix("@preset").unwrap_or("").trim();
                for &(pid, name) in AMBXST_PRESETS {
                    if q.is_empty()
                        || name.to_lowercase().contains(q)
                        || pid.to_lowercase().contains(q)
                    {
                        let p = AmbxstPalette::resolve(
                            pid,
                            Color32::from_rgb(244, 168, 150),
                            oled,
                            light,
                        );
                        rows.push(AmbRow::Preset(pid.to_string(), name.to_string(), p.accent));
                    }
                }
            } else if let Some(wq_raw) = trimmed.strip_prefix('@') {
                let wq = wq_raw.trim().to_lowercase();
                for th in all_themes {
                    let id = th.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    let raw = th.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                    let title = i18n.theme_name(id, raw);
                    if wq.is_empty()
                        || title.to_lowercase().contains(&wq)
                        || id.to_lowercase().contains(&wq)
                    {
                        rows.push(AmbRow::Wall(id.to_string(), title, th.clone()));
                        if rows.len() >= 18 {
                            break;
                        }
                    }
                }
            } else {
                if let Some(res) = eval_math(trimmed) {
                    rows.push(AmbRow::Calc(res));
                }
                for e in apps.search(trimmed, 24) {
                    rows.push(AmbRow::App(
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
            self.oled,
            self.light_mode,
        )
        .len();

        let prev_q = self.launcher_query.clone();
        let search = panel::rofi_search_box(
            ui,
            &mut self.launcher_query,
            "Ambxst",
            "Search apps, @wallpaper, @preset, or =math…",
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

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let low = self.launcher_query.trim().to_lowercase();
            let active_pfx = if low.starts_with("@preset") {
                "@preset "
            } else if low.starts_with('@') {
                "@"
            } else if low.starts_with('=') {
                "="
            } else {
                ""
            };
            for &(lbl, pfx) in &[
                ("Apps", ""),
                ("@wall", "@"),
                ("@preset", "@preset "),
                ("=calc", "="),
            ] {
                if panel::chip(ui, active_pfx == pfx, lbl, t).clicked() {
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
            self.oled,
            self.light_mode,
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
            .id_salt("amb_apps")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                if rows.is_empty() {
                    ui.add_space(16.0);
                    ui.label(RichText::new("No matching apps").color(t.muted));
                }
                for (idx, row) in rows.iter().enumerate() {
                    let sel = idx == self.launcher_selected;
                    let fkey_owned = (idx < 7).then(|| format!("F{}", idx + 1));
                    let resp = match row {
                        AmbRow::Calc(val) => panel::rofi_row(
                            ui,
                            RofiLead::VecIcon("sparkles"),
                            &format!("= {}", val),
                            "Press Enter or click to copy result",
                            fkey_owned.as_deref(),
                            sel,
                            t,
                        ),
                        AmbRow::Wall(id, title, th_val) => {
                            let tex = self.get_thumb(ctx, th_val);
                            let lead = match tex.as_ref() {
                                Some(tx) => RofiLead::WallThumb(tx),
                                None => RofiLead::VecIcon("wallpaper"),
                            };
                            let badge = if self.current_theme == *id {
                                Some("ACTIVE")
                            } else {
                                fkey_owned.as_deref()
                            };
                            panel::rofi_row(
                                ui,
                                lead,
                                title,
                                &format!("Switch live wallpaper ({})", id),
                                badge,
                                sel,
                                t,
                            )
                        }
                        AmbRow::Preset(pid, name, swatch) => {
                            let badge = if self.preset_id == *pid {
                                Some("ACTIVE")
                            } else {
                                fkey_owned.as_deref()
                            };
                            panel::rofi_row(
                                ui,
                                RofiLead::Swatch(*swatch),
                                name,
                                &format!("Apply Ambxst preset ({})", pid),
                                badge,
                                sel,
                                t,
                            )
                        }
                        AmbRow::App(name, sub, path) => {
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
                    AmbRow::Calc(val) => ctx.copy_text(val.clone()),
                    AmbRow::Wall(id, _, _) => {
                        let _ = send_ipc_request(
                            &self.pipe_name,
                            &json!({ "cmd": "set-theme", "theme": id }),
                            800,
                        );
                        self.current_theme = id.clone();
                    }
                    AmbRow::Preset(pid, _, _) => self.apply_preset(pid),
                    AmbRow::App(_, _, path) => AppIndexer::launch(path),
                }
                self.active_tab = NotchTab::None;
                self.need_activate = false;
            }
        }
    }

    fn render_power_tab(&mut self, ui: &mut egui::Ui, t: &PanelTheme) {
        ui.add_space(48.0);
        panel::section(ui, "Session actions", t);
        ui.add_space(8.0);
        let actions = [
            ("lock", "lock", "Lock", self.pal.accent),
            ("sleep", "sleep", "Sleep", self.pal.warn),
            ("signout", "logout", "Sign out", self.pal.text),
            ("restart", "reboot", "Restart", self.pal.warn),
            ("shutdown", "shutdown", "Shut down", self.pal.error),
        ];
        let w = ((ui.available_width() - 10.0 * 4.0) / 5.0).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (act, ico, lbl, col) in actions {
                if panel::action_tile_vec(ui, ico, lbl, col, w, t).clicked() {
                    run_power_action(act);
                    self.active_tab = NotchTab::None;
                }
            }
        });
    }
}

pub fn run_ambxst_shell(resources_dir: PathBuf) -> Result<(), String> {
    let mon = primary_monitor();
    let scale = mon.dpi_scale.max(0.5);
    let w = (mon.width() as f32) / scale;
    let h = ((mon.height() as f32) / scale - 1.0).max(580.0);
    let viewport = egui::ViewportBuilder::default()
        .with_title("DiyarDesk Ambxst Shell")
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
        "DiyarDesk Ambxst Shell",
        opts,
        Box::new(move |cc| Ok(Box::new(AmbxstShellApp::new(cc, resources_dir.clone())))),
    )
    .map_err(|e| format!("Ambxst shell error: {}", e))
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

fn extra_f32(s: &Settings, key: &str, def: f32) -> f32 {
    s.extra
        .get(key)
        .and_then(|v| v.as_f64())
        .map(|x| x as f32)
        .unwrap_or(def)
}
