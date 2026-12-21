//! Pure Rust ML4W Hyprland-style Desktop Shell (`--ui-shell ml4w`):
//! Centered Floating Waybar Pill (Wallpaper btn, 1..5 Workspaces, Window count, Apps grid,
//! Stacked Clock/Date, Telemetry chips, `dd.` Control Center badge, Power) +
//! Left Wallpaper Sidebar + Right Control Center (2x2 vector toggles, 9 color schemes + 8
//! terminal dots, HyprGaps outer/inner gaps + Master-Stack auto-tiling, Blue Light Filter)
//! + Fuzzy App Launcher + Calendar & Session Power modals.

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
use crate::shells::palettes::{with_alpha, Ml4wPalette, ML4W_SCHEMES};
use crate::shells::panel::{self, Anchor, PanelTheme, RofiLead};
use crate::shells::radios::{QuickFlyout, RadioKind};
use crate::shells::sys::{
    focus_window, foreground_window_title, list_running_windows, primary_monitor, run_power_action,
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
    Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use jiff::Zoned;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const ISLAND_HEIGHT: f32 = 36.0;
const ISLAND_TOP: f32 = 6.0;
const ISLAND_MARGIN_X: f32 = 12.0;
const ISLAND_RADIUS: u8 = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ml4wPanel {
    None,
    Wallpapers,
    ControlCenter,
    Launcher,
    Calendar,
    Power,
}

struct Ml4wShellApp {
    resources_dir: PathBuf,
    profile: InstallProfile,
    pipe_name: String,
    settings: Settings,
    i18n: I18n,
    pal: Ml4wPalette,
    scheme_id: String,
    opacity: f32,
    hypr_gaps_on: bool,
    hypr_auto_tile: bool,
    outer_gap_px: i32,
    inner_gap_px: i32,
    blue_light_on: bool,

    active_panel: Ml4wPanel,
    ws: WorkspaceController,
    super_key: SuperKeyHook,
    launcher_query: String,
    launcher_selected: usize,
    all_themes: Vec<Value>,
    thumbs: HashMap<String, Option<TextureHandle>>,
    app_icons: AppIconCache,
    /// Drops `thumbs` / `app_icons` once every panel has been closed a while.
    reclaim: IdleReclaim,

    audio: ShellAudioController,
    taskbar: ShellTaskbarController,
    dock: ShellDock,
    blue_light: BlueLightOverlay,
    hypr_gaps: HyprGapsManager,
    sys_bridge: SystemBridge,
    media_bridge: MediaBridge,
    apps: AppIndexer,

    vol_scalar: f32,
    vol_muted: bool,
    cpu_pct: f32,
    ram_pct: f32,
    media_title: String,
    media_artist: String,
    media_source: String,
    media_playing: bool,
    media_art_key: String,
    media_art_tex: Option<TextureHandle>,
    fg_title: String,
    running_wins: Vec<RunningWindow>,
    app_dock: AppDock,
    /// Windows Wi-Fi quick settings flyout opened from the bar's Wi-Fi icon.
    quick_flyout: QuickFlyout,
    last_telem: Instant,
    last_gaps: Instant,
    last_vp_size: Vec2,
    bar_rect: Rect,
    measured_left_w: f32,
    measured_right_w: f32,
    current_theme: String,
    focus_search: bool,
    need_activate: bool,
    prev_fg_hwnd: Option<isize>,
    last_fs_check: Instant,
    panel_opened_at: Instant,
    was_focused_open: bool,
}

impl Ml4wShellApp {
    fn new(cc: &eframe::CreationContext<'_>, resources_dir: PathBuf) -> Self {
        install_system_fonts(&cc.egui_ctx);
        let profile = InstallProfile::current().clone();
        let pipe_name = profile.ipc_pipe_name();
        let settings = Settings::load_from(&profile.settings_file());
        let current_theme = settings.theme.clone();
        let i18n = I18n::load(&resources_dir, &settings.lang);

        let scheme_id = extra_str(&settings, "ml4wScheme", "ml4w");
        let opacity = extra_f32(&settings, "ml4wOpacity", 0.88).clamp(0.25, 1.0);
        let hypr_gaps_on = extra_bool(&settings, "ml4wHyprGaps", false);
        let hypr_auto_tile = extra_bool(&settings, "ml4wHyprAutoTile", false);
        let outer_gap_px = extra_i32(&settings, "ml4wHyprOuterGap", 14).clamp(0, 48);
        let inner_gap_px = extra_i32(&settings, "ml4wHyprInnerGap", 10).clamp(0, 32);
        let blue_light_on = extra_bool(&settings, "ml4wBlueLight", false);
        let hide_tb = extra_bool(&settings, "ml4wHideTaskbar", false);
        let app_dock = AppDock::new(
            DockConfig {
                show: extra_bool(&settings, "ml4wShowDock", true),
                autohide: extra_bool(&settings, "ml4wDockAutohide", false),
                smart_hide: extra_bool(&settings, "ml4wDockSmartHide", true),
            },
            &extra_str(&settings, "ml4wPinnedApps", ""),
        );
        let ws_hotkey = extra_str(
            &settings,
            "ml4wWsHotkey",
            &extra_str(&settings, "caelestiaWsHotkey", "alt"),
        );
        let ws_transition = extra_str(&settings, "ml4wWsTransition", "slide");
        let ws = WorkspaceController::new(&ws_hotkey, &ws_transition, Some(cc.egui_ctx.clone()));
        let launcher_mode = LauncherKeyMode::parse(&extra_str(&settings, "ml4wLauncherKey", "alt"));
        let super_key = SuperKeyHook::start(launcher_mode, Some(cc.egui_ctx.clone()));

        let pal = Ml4wPalette::get_by_id(&scheme_id, Color32::from_rgb(123, 232, 232));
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
            scheme_id,
            opacity,
            hypr_gaps_on,
            hypr_auto_tile,
            outer_gap_px,
            inner_gap_px,
            blue_light_on,
            active_panel: Ml4wPanel::None,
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
            media_title: String::new(),
            media_artist: String::new(),
            media_source: String::new(),
            media_playing: false,
            media_art_key: String::new(),
            media_art_tex: None,
            fg_title: String::new(),
            running_wins: Vec::new(),
            app_dock,
            quick_flyout: QuickFlyout::default(),
            last_telem: Instant::now() - Duration::from_secs(10),
            last_gaps: Instant::now() - Duration::from_secs(10),
            last_vp_size: initial_vp,
            bar_rect: Rect::NOTHING,
            measured_left_w: 254.0,
            measured_right_w: 368.0,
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
        self.pal = Ml4wPalette::get_by_id(&self.scheme_id, Color32::from_rgb(123, 232, 232));
        self.save_extra("ml4wScheme", json!(self.scheme_id));
    }

    /// Constant full-monitor transparent viewport (1 pt shy of full height so DWM never treats it
    /// as fullscreen); `SetWindowRgn` clips strictly to the 3 floating Waybar pill islands + any
    /// open panel, so clicking bar buttons NEVER resizes the WGL surface or blinks the top bar.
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
                .map(|img| ctx.load_texture("ml4w_media_art", img, TextureOptions::LINEAR));
        }
        self.fg_title = foreground_window_title();
        self.running_wins = list_running_windows(std::process::id(), 10);
    }

    fn get_thumb(&mut self, ctx: &egui::Context, theme: &Value) -> Option<TextureHandle> {
        let id = theme.get("id").and_then(|v| v.as_str())?.to_string();
        if let Some(hit) = self.thumbs.get(&id) {
            return hit.clone();
        }
        let tex =
            themes::resolve_thumb_path(&self.resources_dir, &self.profile.themes_dir(), theme)
                .and_then(|p| decode_thumb_image(&p, 220))
                .map(|img| ctx.load_texture(format!("ml4w_{}", id), img, TextureOptions::LINEAR));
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

impl eframe::App for Ml4wShellApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Reserve top space so maximized windows never slide under the floating Waybar pill.
        self.dock.tick(true, AppBarEdge::Top, 46.0);
        self.quick_flyout.track();
        self.reclaim_memory(ctx, self.active_panel != Ml4wPanel::None);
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
            if self.active_panel != Ml4wPanel::Launcher {
                self.prev_fg_hwnd = capture_other_foreground(std::process::id());
            }
            self.toggle(Ml4wPanel::Launcher);
            if self.active_panel == Ml4wPanel::Launcher {
                activate_shell_window(sh_hwnd);
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else {
                restore_foreground_window(self.prev_fg_hwnd.take());
            }
            ctx.request_repaint();
        }
        if self.need_activate && self.active_panel == Ml4wPanel::Launcher {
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
        if self.last_gaps.elapsed() >= Duration::from_millis(600) {
            self.last_gaps = Instant::now();
            self.hypr_gaps.tick(
                self.hypr_gaps_on,
                self.hypr_auto_tile,
                self.outer_gap_px,
                self.inner_gap_px,
                48,
                if self.taskbar.is_hidden() { 0 } else { 48 },
                0,
                0,
                false,
            );
        }

        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.active_panel != Ml4wPanel::None {
            let was_launcher = self.active_panel == Ml4wPanel::Launcher;
            self.active_panel = Ml4wPanel::None;
            if was_launcher {
                restore_foreground_window(self.prev_fg_hwnd.take());
            }
        }
        self.sync_viewport_size(ctx);
        ctx.request_repaint_after(Duration::from_millis(250));

        let pal = self.pal.clone();
        let bg_bar = with_alpha(pal.bg_base, self.opacity);
        let bg_panel = with_alpha(pal.bg_elevated, (self.opacity + 0.06).min(1.0));
        let screen = ctx.screen_rect();

        // Signature ML4W 3 Separated Floating Waybar Pill Islands (Left / Center Clock / Right)
        let now = Zoned::now();
        let clock_label = format!(
            "{}  ·  {}",
            now.strftime("%H:%M"),
            now.strftime("%a, %d %b")
        );
        let clock_galley = ctx
            .fonts(|f| f.layout_no_wrap(clock_label.clone(), FontId::proportional(12.0), pal.text));
        let left_w = self
            .measured_left_w
            .clamp(210.0, (screen.width() * 0.36).max(210.0));
        let center_w = (clock_galley.size().x + 48.0).clamp(142.0, 210.0).ceil();
        let right_w = self
            .measured_right_w
            .clamp(290.0, (screen.width() * 0.40).max(290.0));

        let left_island = Rect::from_min_size(
            Pos2::new(screen.left() + ISLAND_MARGIN_X, screen.top() + ISLAND_TOP),
            Vec2::new(left_w, ISLAND_HEIGHT),
        );
        let center_island = Rect::from_min_size(
            Pos2::new(
                screen.center().x - center_w * 0.5,
                screen.top() + ISLAND_TOP,
            ),
            Vec2::new(center_w, ISLAND_HEIGHT),
        );
        let right_island = Rect::from_min_size(
            Pos2::new(
                screen.right() - ISLAND_MARGIN_X - right_w,
                screen.top() + ISLAND_TOP,
            ),
            Vec2::new(right_w, ISLAND_HEIGHT),
        );
        self.bar_rect = Rect::from_min_max(
            Pos2::new(screen.left(), screen.top()),
            Pos2::new(screen.right(), screen.top() + ISLAND_TOP + ISLAND_HEIGHT),
        );

        // Bar-only palette: chips follow the bar opacity (panels keep `pal`).
        let bar_pal = pal.with_surface_alpha(self.opacity);
        let paint_island = |p: &egui::Painter, rect: Rect| {
            p.rect_filled(rect, CornerRadius::same(ISLAND_RADIUS), bg_bar);
            p.rect_stroke(
                rect,
                CornerRadius::same(ISLAND_RADIUS),
                Stroke::new(1.0_f32, bar_pal.border.gamma_multiply(0.45)),
                StrokeKind::Inside,
            );
        };

        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                let pal = &bar_pal;
                paint_island(ui.painter(), left_island);
                paint_island(ui.painter(), center_island);
                paint_island(ui.painter(), right_island);

                // ---- ISLAND 1: LEFT (Wallpaper, Workspaces 1..5, Window Count, Apps Grid) ----
                let left_resp = ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(left_island.shrink2(Vec2::new(10.0, 0.0)))
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;

                        // Wallpaper Selector vector button
                        if icons::bar_icon_btn(
                            ui,
                            "wallpaper",
                            26.0,
                            14.5,
                            if self.active_panel == Ml4wPanel::Wallpapers {
                                pal.on_accent
                            } else {
                                pal.accent
                            },
                            pal.bg_hover,
                            (self.active_panel == Ml4wPanel::Wallpapers).then_some(pal.accent),
                            9,
                        )
                        .on_hover_text("Wallpaper Selector")
                        .clicked()
                        {
                            self.toggle(Ml4wPanel::Wallpapers);
                        }

                        // Exact symmetric Workspaces 1..5 capsule (real animated Windows Virtual Desktops!)
                        let ws_w = 5.0 * 20.0 + 4.0 * 3.0 + 10.0;
                        let (ws_cap, ws_cap_resp) =
                            ui.allocate_exact_size(Vec2::new(ws_w, 26.0), Sense::hover());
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
                        for ws in 0..5 {
                            let sel = self.ws.active() == ws;
                            let cx = ws_cap.left() + 15.0 + ws as f32 * 23.0;
                            let wr = Rect::from_center_size(
                                Pos2::new(cx, ws_cap.center().y),
                                Vec2::splat(20.0),
                            );
                            let wresp = ui
                                .interact(wr, ui.id().with(("ml4w_ws", ws)), Sense::click())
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

                        // Running window count chip
                        let win_lbl = self.running_wins.len().to_string();
                        if icons::bar_chip(
                            ui,
                            Some("window"),
                            &win_lbl,
                            24.0,
                            Color32::TRANSPARENT,
                            pal.bg_hover,
                            Color32::TRANSPARENT,
                            pal.text_muted,
                            pal.text,
                            9,
                        )
                        .on_hover_text(if self.fg_title.is_empty() {
                            "Open windows".to_string()
                        } else {
                            format!("Active: {}", self.fg_title)
                        })
                        .clicked()
                        {
                            self.toggle(Ml4wPanel::Launcher);
                        }

                        // App Launcher 3x3 grid icon
                        if icons::bar_icon_btn(
                            ui,
                            "grid_apps",
                            26.0,
                            14.0,
                            if self.active_panel == Ml4wPanel::Launcher {
                                pal.on_accent
                            } else {
                                pal.text
                            },
                            pal.bg_hover,
                            (self.active_panel == Ml4wPanel::Launcher).then_some(pal.accent),
                            9,
                        )
                        .on_hover_text("App Launcher (Win / Ctrl+Alt+Space)")
                        .clicked()
                        {
                            self.toggle(Ml4wPanel::Launcher);
                        }

                        // Open windows (like the Waybar taskbar / Ambxst): the foreground one
                        // highlighted, click to focus. The island grows to fit them.
                        if !self.running_wins.is_empty() {
                            icons::bar_separator(ui, 20.0, pal.border.gamma_multiply(0.65));
                        }
                        let win_cap = if screen.width() > 1400.0 { 2 } else { 1 };
                        for w in self.running_wins.iter().take(win_cap) {
                            let short = icons::ellipsize(&w.title, 20);
                            let (bg, border_c, fg) = if w.is_foreground {
                                (pal.bg_control, pal.accent.gamma_multiply(0.60), pal.text)
                            } else {
                                (
                                    Color32::TRANSPARENT,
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
                                9,
                            )
                            .on_hover_text(&w.title)
                            .clicked()
                            {
                                focus_window(w.hwnd);
                            }
                        }
                    },
                );
                let lw = (left_resp.response.rect.width() + 20.0).ceil();
                if lw > 180.0 && (lw - self.measured_left_w).abs() > 2.0 {
                    self.measured_left_w = lw;
                    ctx.request_repaint();
                }

                // ---- ISLAND 2: CENTER CLOCK & DATE (dead-center, exact symmetric padding!) ----
                let clk_resp = ui
                    .interact(
                        center_island,
                        ui.id().with("ml4w_clock_island"),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Calendar");
                if clk_resp.hovered() || self.active_panel == Ml4wPanel::Calendar {
                    ui.painter().rect_filled(
                        center_island.shrink(2.0),
                        CornerRadius::same(ISLAND_RADIUS - 2),
                        pal.bg_hover.gamma_multiply(0.55),
                    );
                }
                let content_w = 13.5 + 8.0 + clock_galley.size().x;
                let start_x = center_island.center().x - content_w * 0.5;
                let cal_ir = Rect::from_center_size(
                    Pos2::new(start_x + 6.75, center_island.center().y),
                    Vec2::splat(13.5),
                );
                icons::draw_icon(ui.painter(), cal_ir, "calendar", pal.accent);
                ui.painter().galley(
                    Pos2::new(
                        start_x + 21.5,
                        center_island.center().y - clock_galley.size().y * 0.5,
                    ),
                    clock_galley,
                    pal.text,
                );
                if clk_resp.clicked() {
                    self.toggle(Ml4wPanel::Calendar);
                }

                // ---- ISLAND 3: RIGHT (Bell, CPU, RAM, Volume, Wi-Fi, Control Sliders, Power, Close) ----
                let right_resp = ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(right_island.shrink2(Vec2::new(10.0, 0.0)))
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;

                        // Bell (Control Center shortcut)
                        if icons::bar_icon_btn(
                            ui,
                            "bell",
                            24.0,
                            13.5,
                            pal.text_muted,
                            pal.bg_hover,
                            None,
                            8,
                        )
                        .on_hover_text("Control Center")
                        .clicked()
                        {
                            self.toggle(Ml4wPanel::ControlCenter);
                        }

                        // CPU telemetry chip
                        let cpu_lbl = format!("{:.0}%", self.cpu_pct);
                        if icons::bar_chip(
                            ui,
                            Some("cpu"),
                            &cpu_lbl,
                            24.0,
                            Color32::TRANSPARENT,
                            pal.bg_hover,
                            Color32::TRANSPARENT,
                            pal.accent,
                            pal.text,
                            8,
                        )
                        .on_hover_text("CPU Usage")
                        .clicked()
                        {
                            self.toggle(Ml4wPanel::ControlCenter);
                        }

                        // RAM telemetry chip
                        let ram_lbl = format!("{:.0}%", self.ram_pct);
                        if icons::bar_chip(
                            ui,
                            Some("gauge"),
                            &ram_lbl,
                            24.0,
                            Color32::TRANSPARENT,
                            pal.bg_hover,
                            Color32::TRANSPARENT,
                            pal.success,
                            pal.text,
                            8,
                        )
                        .on_hover_text("Memory Usage")
                        .clicked()
                        {
                            self.toggle(Ml4wPanel::ControlCenter);
                        }

                        // Volume chip (click mute, scroll adjusts +/- 4%)
                        let vol_lbl = if self.vol_muted {
                            "0%".to_string()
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
                            8,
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

                        // Wi-Fi icon
                        if icons::bar_icon_btn(
                            ui,
                            "wifi",
                            24.0,
                            13.5,
                            pal.text_muted,
                            pal.bg_hover,
                            None,
                            8,
                        )
                        .on_hover_text("Wi-Fi")
                        .clicked()
                        {
                            self.quick_flyout.toggle(RadioKind::Wifi);
                        }

                        icons::bar_separator(ui, 20.0, pal.border.gamma_multiply(0.35));

                        // Clean tonal Control Center vector sliders pill
                        let cc_open = self.active_panel == Ml4wPanel::ControlCenter;
                        if icons::bar_icon_btn(
                            ui,
                            "sliders",
                            26.0,
                            14.5,
                            if cc_open { pal.on_accent } else { pal.accent },
                            pal.bg_hover,
                            Some(if cc_open { pal.accent } else { pal.bg_control }),
                            9,
                        )
                        .on_hover_text("ML4W Control Center")
                        .clicked()
                        {
                            self.toggle(Ml4wPanel::ControlCenter);
                        }

                        // Power session vector button
                        if icons::bar_icon_btn(
                            ui,
                            "power",
                            24.0,
                            13.5,
                            if self.active_panel == Ml4wPanel::Power {
                                pal.on_accent
                            } else {
                                pal.error
                            },
                            pal.bg_hover,
                            (self.active_panel == Ml4wPanel::Power).then_some(pal.error),
                            8,
                        )
                        .on_hover_text("Power Session")
                        .clicked()
                        {
                            self.toggle(Ml4wPanel::Power);
                        }

                        // Close ML4W Shell
                        if icons::bar_icon_btn(
                            ui,
                            "close",
                            24.0,
                            13.0,
                            pal.text_muted,
                            pal.bg_hover,
                            None,
                            8,
                        )
                        .on_hover_text("Close ML4W Shell")
                        .clicked()
                        {
                            self.save_extra("ml4wEnabled", json!(false));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    },
                );
                let rw = (right_resp.response.rect.width() + 20.0).ceil();
                if rw > 240.0 && (rw - self.measured_right_w).abs() > 2.0 {
                    self.measured_right_w = rw;
                    ctx.request_repaint();
                }
            });

        // Pop-up sidebars and centered Linux Rofi launcher modal.
        let theme = PanelTheme::ml4w(&pal, bg_panel);
        let top = self.bar_rect.bottom() + 10.0;
        let open = match self.active_panel {
            Ml4wPanel::None => None,
            Ml4wPanel::Launcher => {
                if screen.height() < 360.0 {
                    ctx.request_repaint();
                    None
                } else {
                    let rofi = panel::rofi_rect(screen, 640.0, 496.0);
                    egui::Area::new(egui::Id::new("ml4w_launcher"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(rofi.min)
                        .show(ctx, |ui| {
                            let p = ui.painter();
                            let rad = CornerRadius::same(theme.radius);
                            p.rect_filled(rofi, rad, theme.fill);
                            p.rect_stroke(
                                rofi,
                                rad,
                                Stroke::new(2.0_f32, theme.accent.gamma_multiply(0.82)),
                                StrokeKind::Inside,
                            );
                            ui.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(rofi.shrink(16.0))
                                    .layout(Layout::top_down(Align::Min)),
                                |ui| self.render_launcher(ctx, ui, &theme),
                            );
                        });
                    Some(rofi)
                }
            }
            Ml4wPanel::Wallpapers => Some(panel::floating(
                ctx,
                "ml4w_walls",
                Anchor::Left,
                top,
                460.0,
                &theme,
                |ui| self.render_wallpapers(ctx, ui, &theme),
            )),
            Ml4wPanel::ControlCenter => Some(panel::floating(
                ctx,
                "ml4w_cc",
                Anchor::Right,
                top,
                400.0,
                &theme,
                |ui| self.render_control(ui, &theme),
            )),
            Ml4wPanel::Calendar => Some(panel::floating(
                ctx,
                "ml4w_cal",
                Anchor::Center,
                top,
                330.0,
                &theme,
                |ui| self.render_calendar(ui, &theme),
            )),
            Ml4wPanel::Power => Some(panel::floating(
                ctx,
                "ml4w_power",
                Anchor::Center,
                top,
                580.0,
                &theme,
                |ui| self.render_power(ui, &theme),
            )),
        };

        // Clip Win32 window strictly to the 3 floating Waybar islands (+ open panel) -> ZERO black box!
        let mut rgn = vec![
            RegionPart::RoundRect(
                left_island.left().round() as i32,
                left_island.top().round() as i32,
                left_island.width().round() as i32,
                left_island.height().round() as i32,
                ISLAND_RADIUS as i32,
            ),
            RegionPart::RoundRect(
                center_island.left().round() as i32,
                center_island.top().round() as i32,
                center_island.width().round() as i32,
                center_island.height().round() as i32,
                ISLAND_RADIUS as i32,
            ),
            RegionPart::RoundRect(
                right_island.left().round() as i32,
                right_island.top().round() as i32,
                right_island.width().round() as i32,
                right_island.height().round() as i32,
                ISLAND_RADIUS as i32,
            ),
        ];
        if let Some(r) = open {
            rgn.push(RegionPart::RoundRect(
                r.left().round() as i32,
                r.top().round() as i32,
                r.width().round() as i32,
                r.height().round() as i32,
                theme.radius as i32,
            ));
            let focused = ctx.input(|i| i.focused);
            if focused {
                self.was_focused_open = true;
            } else if self.was_focused_open
                && self.panel_opened_at.elapsed() > Duration::from_millis(350)
            {
                self.active_panel = Ml4wPanel::None;
            }
            if panel::clicked_outside(ctx, &[r, left_island, center_island, right_island]) {
                self.active_panel = Ml4wPanel::None;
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
            rgn.push(RegionPart::RoundRect(
                r.left().floor() as i32,
                r.top().floor() as i32,
                r.width().ceil() as i32 + 1,
                r.height().ceil() as i32 + 1,
                *radius,
            ));
        }
        match dock_frame.action {
            Some(DockAction::OpenLauncher) => self.toggle(Ml4wPanel::Launcher),
            Some(DockAction::PinnedChanged(list)) => self.save_extra("ml4wPinnedApps", json!(list)),
            None => {}
        }
        self.dock.set_region(&rgn);
    }
}

impl Ml4wShellApp {
    fn toggle(&mut self, p: Ml4wPanel) {
        self.active_panel = if self.active_panel == p {
            Ml4wPanel::None
        } else {
            self.panel_opened_at = Instant::now();
            self.was_focused_open = false;
            p
        };
        if self.active_panel == Ml4wPanel::Launcher {
            self.launcher_query.clear();
            self.launcher_selected = 0;
            self.focus_search = true;
            self.need_activate = true;
        } else {
            self.focus_search = false;
            self.need_activate = false;
        }
    }

    fn render_wallpapers(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, t: &PanelTheme) {
        if panel::header(ui, "Wallpapers", "Pick a live OpenGL wallpaper", t) {
            self.active_panel = Ml4wPanel::None;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if icons::bar_chip(
                ui,
                Some("random"),
                "Random",
                28.0,
                t.control,
                t.hover,
                t.border.gamma_multiply(0.55),
                t.accent,
                t.text,
                10,
            )
            .clicked()
            {
                let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "next" }), 600);
            }
            if icons::bar_chip(
                ui,
                Some("refresh"),
                "Reload",
                28.0,
                t.control,
                t.hover,
                t.border.gamma_multiply(0.55),
                t.accent,
                t.text,
                10,
            )
            .clicked()
            {
                let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "reload" }), 600);
            }
        });
        ui.add_space(8.0);

        let themes_copy = self.all_themes.clone();
        let mut chosen: Option<String> = None;
        let gap = 10.0;
        let tile_w = ((ui.available_width() - gap) * 0.5).floor();
        let tile = Vec2::new(tile_w, (tile_w * 0.56).round());
        egui::ScrollArea::vertical()
            .id_salt("ml4w_walls")
            .max_height(ui.available_height())
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for pair in themes_copy.chunks(2) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for th in pair {
                            let id = th.get("id").and_then(|v| v.as_str()).unwrap_or("");
                            let raw = th.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                            let title = self.i18n.theme_name(id, raw);
                            let tex = self.get_thumb(ctx, th);
                            let sel = self.current_theme == id;
                            if panel::thumb_tile(ui, tex.as_ref(), &title, tile, sel, t).clicked() {
                                chosen = Some(id.to_string());
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        if let Some(tid) = chosen {
            let _ = send_ipc_request(
                &self.pipe_name,
                &json!({ "cmd": "set-theme", "theme": tid }),
                800,
            );
            self.current_theme = tid;
        }
    }

    fn render_control(&mut self, ui: &mut egui::Ui, t: &PanelTheme) {
        if panel::header(ui, "Control Center", "ML4W toggles, palette & HyprGaps", t) {
            self.active_panel = Ml4wPanel::None;
        }
        egui::ScrollArea::vertical()
            .id_salt("ml4w_cc")
            .max_height(ui.available_height())
            .auto_shrink([false, true])
            .show(ui, |ui| {
                // 2x2 Quick Toggles (iconic ML4W Control Center header grid)
                panel::section(ui, "Quick toggles", t);
                let tile_w = ((ui.available_width() - 8.0) * 0.5).floor();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if panel::toggle_tile_vec(
                        ui,
                        "sun",
                        "Blue Light",
                        self.blue_light_on,
                        tile_w,
                        t,
                    )
                    .clicked()
                    {
                        self.blue_light_on = !self.blue_light_on;
                        self.blue_light.set_enabled(self.blue_light_on);
                        self.save_extra("ml4wBlueLight", json!(self.blue_light_on));
                    }
                    let hide_tb = self.taskbar.is_hidden();
                    if panel::toggle_tile_vec(ui, "window", "Hide Taskbar", hide_tb, tile_w, t)
                        .clicked()
                    {
                        let next = !hide_tb;
                        self.taskbar.set_hidden(next);
                        self.save_extra("ml4wHideTaskbar", json!(next));
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if panel::toggle_tile_vec(
                        ui,
                        "layout",
                        "HyprGaps",
                        self.hypr_gaps_on,
                        tile_w,
                        t,
                    )
                    .clicked()
                    {
                        self.hypr_gaps_on = !self.hypr_gaps_on;
                        let v = self.hypr_gaps_on;
                        self.save_extra("ml4wHyprGaps", json!(v));
                        if !v {
                            self.hypr_gaps.restore_all();
                        }
                    }
                    if panel::toggle_tile_vec(
                        ui,
                        "widgets",
                        "Auto-Tile",
                        self.hypr_auto_tile,
                        tile_w,
                        t,
                    )
                    .clicked()
                    {
                        self.hypr_auto_tile = !self.hypr_auto_tile;
                        let v = self.hypr_auto_tile;
                        self.save_extra("ml4wHyprAutoTile", json!(v));
                    }
                });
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
                            self.save_extra("ml4wLauncherKey", json!(id));
                        }
                    }
                });

                panel::section(ui, "Media & sound", t);
                Frame::new()
                    .fill(t.control)
                    .stroke(Stroke::new(1.0_f32, t.border.gamma_multiply(0.5)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let title = if self.media_title.is_empty() {
                            "Nothing Playing".to_string()
                        } else {
                            icons::ellipsize(&self.media_title, 24)
                        };
                        let sub = if !self.media_artist.is_empty() {
                            icons::ellipsize(&self.media_artist, 26)
                        } else if !self.media_source.is_empty() {
                            icons::ellipsize(&self.media_source, 26)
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
                                ui.painter()
                                    .rect_filled(art_r, CornerRadius::same(9), t.hover);
                                icons::draw_icon(
                                    ui.painter(),
                                    Rect::from_center_size(art_r.center(), Vec2::splat(16.0)),
                                    "volume",
                                    self.pal.accent,
                                );
                            }
                            let text_w = (total_w - 36.0 - 102.0 - 16.0).max(76.0);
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
                                    self.pal.on_accent,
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
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add_space(2.0);
                    let ico = if self.vol_muted { "mute" } else { "volume" };
                    if panel::icon_btn_vec_tinted(
                        ui,
                        ico,
                        if self.vol_muted {
                            self.pal.error
                        } else {
                            self.pal.accent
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

                panel::section(ui, "Colour scheme", t);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    for &(id, name) in ML4W_SCHEMES {
                        let sample = Ml4wPalette::get_by_id(id, Color32::from_rgb(123, 232, 232));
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
                            Vec2::new(galley.size().x + 28.0, 26.0),
                            Sense::click(),
                        );
                        let fill = if !sel && resp.hovered() { t.hover } else { bg };
                        ui.painter().rect_filled(r, CornerRadius::same(13), fill);
                        ui.painter().rect_stroke(
                            r,
                            CornerRadius::same(13),
                            Stroke::new(1.0_f32, stroke_c),
                            StrokeKind::Inside,
                        );
                        let dot_c = Pos2::new(r.left() + 11.0, r.center().y);
                        if sel {
                            ui.painter().circle_filled(dot_c, 5.2, t.on_accent);
                            ui.painter().circle_filled(dot_c, 3.4, sample.accent);
                        } else {
                            ui.painter().circle_filled(dot_c, 4.5, sample.accent);
                        }
                        ui.painter().galley(
                            Pos2::new(r.left() + 21.0, r.center().y - galley.size().y * 0.5),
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
                ui.add_space(6.0);
                // Live 8-color Matugen / terminal palette dots
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    for dot in self.pal.term_dots {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 6.0, dot);
                    }
                });

                panel::section(ui, "Workspaces", t);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                    let cur_tr = self.ws.transition_style();
                    for &(id, lbl) in WS_TRANSITION_STYLES {
                        if panel::chip(ui, cur_tr == id, lbl, t).clicked() {
                            self.ws.set_transition_style(id);
                            self.save_extra("ml4wWsTransition", json!(id));
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                    let cur_hk = self.ws.hotkey_preset();
                    for &(id, lbl) in WS_HOTKEY_PRESETS {
                        if panel::chip(ui, cur_hk == id, lbl, t).clicked() {
                            self.ws.set_hotkey_preset(id);
                            self.save_extra("ml4wWsHotkey", json!(id));
                        }
                    }
                });

                panel::section(ui, "HyprGaps geometry", t);
                if panel::slider_row(
                    ui,
                    "Outer gap",
                    egui::Slider::new(&mut self.outer_gap_px, 0..=48).suffix(" px"),
                    t,
                )
                .changed()
                {
                    let v = self.outer_gap_px;
                    self.save_extra("ml4wHyprOuterGap", json!(v));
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
                    self.save_extra("ml4wHyprInnerGap", json!(v));
                }
                if panel::slider_row(
                    ui,
                    "Bar opacity",
                    egui::Slider::new(&mut self.opacity, 0.25..=1.0).fixed_decimals(2),
                    t,
                )
                .changed()
                {
                    let v = self.opacity;
                    self.save_extra("ml4wOpacity", json!(v));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    if panel::chip(ui, false, "Retile now", t).clicked() {
                        self.hypr_gaps.tick(
                            self.hypr_gaps_on,
                            self.hypr_auto_tile,
                            self.outer_gap_px,
                            self.inner_gap_px,
                            48,
                            if self.taskbar.is_hidden() { 0 } else { 48 },
                            0,
                            0,
                            true,
                        );
                    }
                    if panel::chip(ui, false, "Restore windows", t).clicked() {
                        self.hypr_gaps_on = false;
                        self.hypr_gaps.restore_all();
                        self.save_extra("ml4wHyprGaps", json!(false));
                    }
                });

                ui.add_space(8.0);
                panel::divider(ui, t);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if icons::bar_chip(
                        ui,
                        Some("settings"),
                        "DiyarDesk Settings",
                        28.0,
                        t.control,
                        t.hover,
                        t.border.gamma_multiply(0.55),
                        t.accent,
                        t.text,
                        10,
                    )
                    .clicked()
                    {
                        let _ =
                            send_ipc_request(&self.pipe_name, &json!({ "cmd": "settings" }), 500);
                    }
                    if icons::bar_chip(
                        ui,
                        Some("palette"),
                        "Theme Switcher",
                        28.0,
                        t.control,
                        t.hover,
                        t.border.gamma_multiply(0.55),
                        t.accent,
                        t.text,
                        10,
                    )
                    .clicked()
                    {
                        let _ =
                            send_ipc_request(&self.pipe_name, &json!({ "cmd": "switcher" }), 500);
                    }
                });
            });
    }

    fn render_launcher(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, t: &PanelTheme) {
        let key_down = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown));
        let key_up = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowUp));
        let key_enter = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
        let quick_f = consume_quick_fkey(ctx);

        enum MlRow {
            Calc(String),
            Wallpaper(String, String, Value),
            Win(isize, String),
            App(String, String, PathBuf),
        }

        let trimmed_pre = self.launcher_query.trim().to_string();
        let build_rows = |q_raw: &str,
                          all_themes: &[Value],
                          i18n: &I18n,
                          apps: &AppIndexer,
                          wins: &[RunningWindow]|
         -> Vec<MlRow> {
            let mut rows = Vec::new();
            let q = q_raw.trim();
            if let Some(wq_raw) = q.strip_prefix('@') {
                let wq = wq_raw.trim().to_lowercase();
                for th in all_themes {
                    let id = th.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    let raw = th.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                    let title = i18n.theme_name(id, raw);
                    if wq.is_empty()
                        || title.to_lowercase().contains(&wq)
                        || id.to_lowercase().contains(&wq)
                    {
                        rows.push(MlRow::Wallpaper(id.to_string(), title, th.clone()));
                        if rows.len() >= 16 {
                            break;
                        }
                    }
                }
            } else if let Some(win_raw) = q.strip_prefix('#') {
                let wq = win_raw.trim().to_lowercase();
                for w in wins {
                    if wq.is_empty() || w.title.to_lowercase().contains(&wq) {
                        rows.push(MlRow::Win(w.hwnd, w.title.clone()));
                    }
                }
            } else {
                if let Some(res) = eval_math(q) {
                    rows.push(MlRow::Calc(res));
                }
                for e in apps.search(q, 24) {
                    rows.push(MlRow::App(
                        e.name.clone(),
                        e.subtitle.clone(),
                        e.path.clone(),
                    ));
                }
            }
            rows
        };

        let preview_count = build_rows(
            &trimmed_pre,
            &self.all_themes,
            &self.i18n,
            &self.apps,
            &self.running_wins,
        )
        .len();

        let prev_q = self.launcher_query.clone();
        let search = panel::rofi_search_box(
            ui,
            &mut self.launcher_query,
            "ML4W",
            "Search apps, =math, @wallpaper, #windows…",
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

        // Quick Rofi mode tabs (Apps / @wall / =calc / #windows)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let tq = self.launcher_query.trim();
            let active_pfx = if tq.starts_with('@') {
                "@"
            } else if tq.starts_with('=') {
                "="
            } else if tq.starts_with('#') {
                "#"
            } else {
                ""
            };
            for &(lbl, pfx) in &[
                ("Apps", ""),
                ("@wall", "@"),
                ("=calc", "="),
                ("#windows", "#"),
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
            &self.running_wins,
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
            .id_salt("ml4w_apps")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                if rows.is_empty() {
                    ui.add_space(16.0);
                    ui.label(RichText::new("No matching applications").color(t.muted));
                }
                for (idx, row) in rows.iter().enumerate() {
                    let sel = idx == self.launcher_selected;
                    let fkey_owned = (idx < 7).then(|| format!("F{}", idx + 1));
                    let resp = match row {
                        MlRow::Calc(val) => panel::rofi_row(
                            ui,
                            RofiLead::VecIcon("sparkles"),
                            &format!("= {}", val),
                            "Press Enter or click to copy result to clipboard",
                            fkey_owned.as_deref(),
                            sel,
                            t,
                        ),
                        MlRow::Wallpaper(id, title, th_val) => {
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
                        MlRow::Win(_, title) => panel::rofi_row(
                            ui,
                            RofiLead::VecIcon("window"),
                            title,
                            "Jump to open window",
                            fkey_owned.as_deref(),
                            sel,
                            t,
                        ),
                        MlRow::App(name, sub, path) => {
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
                    MlRow::Calc(val) => ctx.copy_text(val.clone()),
                    MlRow::Wallpaper(id, _, _) => {
                        let _ = send_ipc_request(
                            &self.pipe_name,
                            &json!({ "cmd": "set-theme", "theme": id }),
                            800,
                        );
                        self.current_theme = id.clone();
                    }
                    MlRow::Win(hwnd, _) => focus_window(*hwnd),
                    MlRow::App(_, _, path) => AppIndexer::launch(path),
                }
                self.active_panel = Ml4wPanel::None;
                self.need_activate = false;
            }
        }
    }

    fn render_calendar(&mut self, ui: &mut egui::Ui, t: &PanelTheme) {
        let now = Zoned::now();
        let title = now.strftime("%B %Y").to_string();
        let sub = now.strftime("%A, %d %B · %H:%M").to_string();
        if panel::header(ui, &title, &sub, t) {
            self.active_panel = Ml4wPanel::None;
        }
        panel::month_grid(
            ui,
            now.year() as i32,
            now.month() as u32,
            now.day() as u32,
            t,
        );
    }

    fn render_power(&mut self, ui: &mut egui::Ui, t: &PanelTheme) {
        if panel::header(ui, "Session", "Lock, sleep or turn off this PC", t) {
            self.active_panel = Ml4wPanel::None;
        }
        ui.add_space(6.0);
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
                    self.active_panel = Ml4wPanel::None;
                }
            }
        });
    }
}

pub fn run_ml4w_shell(resources_dir: PathBuf) -> Result<(), String> {
    let mon = primary_monitor();
    let scale = mon.dpi_scale.max(0.5);
    let mon_w = (mon.width() as f32) / scale;
    let mon_h = ((mon.height() as f32) / scale - 1.0).max(580.0);
    let mon_left = (mon.left as f32) / scale;
    let mon_top = (mon.top as f32) / scale;

    let viewport = egui::ViewportBuilder::default()
        .with_title("DiyarDesk ML4W Shell")
        .with_position(Pos2::new(mon_left, mon_top))
        .with_inner_size([mon_w, mon_h])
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
        "DiyarDesk ML4W Shell",
        opts,
        Box::new(move |cc| Ok(Box::new(Ml4wShellApp::new(cc, resources_dir.clone())))),
    )
    .map_err(|e| format!("ML4W shell error: {}", e))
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

fn extra_i32(s: &Settings, key: &str, def: i32) -> i32 {
    s.extra
        .get(key)
        .and_then(|v| v.as_i64())
        .map(|x| x as i32)
        .unwrap_or(def)
}
