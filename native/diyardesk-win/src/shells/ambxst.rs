//! Pure Rust Ambxst Desktop Shell (`--ui-shell ambxst`):
//! Edge status bar + Dynamic 5-tab Top Notch (Home/Pomodoro/SolarArc, Themes/11 presets,
//! System/HyprGaps/BlueLight, App Launcher, Power) + Floating Dock.

use crate::bridges::{MediaBridge, SystemBridge};
use crate::i18n::I18n;
use crate::ipc::send_ipc_request;
use crate::profile::InstallProfile;
use crate::settings::Settings;
use crate::shells::palettes::{with_alpha, AmbxstPalette, AMBXST_PRESETS};
use crate::shells::sys::{
    focus_window, list_running_windows, primary_monitor, run_power_action, system_drive_usage_pct,
    AppBarEdge, AppIndexer, BlueLightOverlay, HyprGapsManager, RunningWindow, ShellAudioController,
    ShellDock, ShellTaskbarController,
};
use crate::themes;
use crate::ui_settings::{decode_thumb_image, install_system_fonts};

use chrono::{Datelike, Local, Timelike};
use eframe::egui::{
    self, Color32, CornerRadius, Frame, Key, Margin, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Vec2,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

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
    dnd: bool,
    game_mode: bool,
    hypr_gaps_on: bool,
    hypr_auto_tile: bool,
    blue_light_on: bool,

    active_tab: NotchTab,
    active_ws: usize,
    launcher_query: String,
    all_themes: Vec<Value>,
    thumbs: HashMap<String, Option<TextureHandle>>,

    // Live hardware/OS controllers
    audio: ShellAudioController,
    taskbar: ShellTaskbarController,
    /// Reserves the bar's strip of the desktop work area (Win32 AppBar).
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
    media_playing: bool,
    running_wins: Vec<RunningWindow>,
    last_telem: Instant,
    last_gaps: Instant,

    // Pomodoro timer (25 min default)
    pomo_running: bool,
    pomo_remaining_secs: u32,
    pomo_last_tick: Instant,
    expanded_height: bool,
}

impl AmbxstShellApp {
    fn new(cc: &eframe::CreationContext<'_>, resources_dir: PathBuf) -> Self {
        install_system_fonts(&cc.egui_ctx);
        let profile = InstallProfile::current().clone();
        let pipe_name = profile.ipc_pipe_name();
        let settings = Settings::load_from(&profile.settings_file());
        let i18n = I18n::load(&resources_dir, &settings.lang);

        let preset_id = extra_str(&settings, "ambxstPreset", "ambxst");
        let opacity = extra_f32(&settings, "ambxstOpacity", 0.94).clamp(0.45, 1.0);
        let oled = extra_bool(&settings, "ambxstOled", false);
        let light_mode = extra_bool(&settings, "ambxstLightMode", false);
        let use_12h = extra_bool(&settings, "ambxstUse12h", false);
        let bar_pos = extra_str(&settings, "ambxstBarPos", "top");
        let hypr_gaps_on = extra_bool(&settings, "ambxstHyprGaps", false);
        let hypr_auto_tile = extra_bool(&settings, "ambxstHyprAutoTile", false);
        let blue_light_on = extra_bool(&settings, "ambxstBlueLight", false);
        let hide_tb = extra_bool(&settings, "ambxstHideTaskbar", false);

        let pal = AmbxstPalette::resolve(
            &preset_id,
            Color32::from_rgb(244, 168, 150),
            oled,
            light_mode,
        );
        let mut taskbar = ShellTaskbarController::new();
        taskbar.set_hidden(hide_tb);
        let mut blue_light = BlueLightOverlay::new();
        blue_light.set_enabled(blue_light_on);

        let all_themes = themes::load_all_themes(&resources_dir, &profile.themes_dir());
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
            dnd: false,
            game_mode: false,
            hypr_gaps_on,
            hypr_auto_tile,
            blue_light_on,
            active_tab: NotchTab::None,
            active_ws: 0,
            launcher_query: String::new(),
            all_themes,
            thumbs: HashMap::new(),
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
            media_playing: false,
            running_wins: Vec::new(),
            last_telem: Instant::now() - Duration::from_secs(10),
            last_gaps: Instant::now() - Duration::from_secs(10),
            pomo_running: false,
            pomo_remaining_secs: 25 * 60,
            pomo_last_tick: Instant::now(),
            expanded_height: false,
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
        self.save_extra("ambxstPreset", json!(self.preset_id));
    }

    fn sync_viewport_size(&mut self, ctx: &egui::Context) {
        let want_expanded = self.active_tab != NotchTab::None;
        if want_expanded != self.expanded_height {
            self.expanded_height = want_expanded;
            let mon = primary_monitor();
            let w = (mon.width() as f32) / mon.dpi_scale.max(0.5);
            let h = if want_expanded { 460.0 } else { 44.0 };
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(w, h)));
        }
    }

    fn poll_telemetry(&mut self) {
        if self.last_telem.elapsed() < Duration::from_millis(1000) {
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
        if let Some(mjson) = self.media_bridge.poll_state_json() {
            if let Ok(mv) = serde_json::from_str::<Value>(&mjson) {
                self.media_playing = mv["playing"].as_bool().unwrap_or(false);
                self.media_title = mv["title"].as_str().unwrap_or("").to_string();
                self.media_artist = mv["artist"].as_str().unwrap_or("").to_string();
            }
        }
        self.running_wins = list_running_windows(std::process::id(), 8);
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
}

impl eframe::App for AmbxstShellApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.dock.tick(true, AppBarEdge::Top, 44.0);
        self.poll_telemetry();
        self.tick_pomodoro();
        if self.last_gaps.elapsed() >= Duration::from_millis(650) {
            self.last_gaps = Instant::now();
            self.hypr_gaps.tick(
                self.hypr_gaps_on,
                self.hypr_auto_tile,
                12,
                10,
                46,
                if self.taskbar.is_hidden() { 0 } else { 48 },
                0,
                0,
                false,
            );
        }

        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.active_tab != NotchTab::None {
            self.active_tab = NotchTab::None;
        }
        self.sync_viewport_size(ctx);
        ctx.request_repaint_after(Duration::from_millis(250));

        let pal = self.pal.clone();
        let bg_bar = with_alpha(pal.bg_base, self.opacity);
        let bg_panel = with_alpha(pal.bg_elevated, (self.opacity + 0.04).min(1.0));
        let radius = CornerRadius::same(pal.corner_radius as u8);

        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                // Top Edge Bar (40 px)
                Frame::new()
                    .fill(bg_bar)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(if pal.corner_radius > 0.0 {
                        10
                    } else {
                        0
                    }))
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.set_height(28.0);
                        ui.horizontal(|ui| {
                            // Brand + Launcher
                            if ui
                                .button(RichText::new("✦ Ambxst").strong().color(pal.accent))
                                .clicked()
                            {
                                self.active_tab = if self.active_tab == NotchTab::Launcher {
                                    NotchTab::None
                                } else {
                                    NotchTab::Launcher
                                };
                            }

                            ui.add_space(6.0);
                            // 5 Workspace Pills
                            for ws in 0..5 {
                                let sel = self.active_ws == ws;
                                let txt = RichText::new(format!("{}", ws + 1))
                                    .size(11.5)
                                    .color(if sel { pal.on_accent } else { pal.text_muted });
                                let btn = egui::Button::new(txt)
                                    .fill(if sel { pal.accent } else { pal.bg_control })
                                    .corner_radius(CornerRadius::same(8));
                                if ui.add(btn).clicked() {
                                    self.active_ws = ws;
                                }
                            }

                            ui.add_space(8.0);
                            // Active Window Pills
                            for w in self.running_wins.iter().take(3) {
                                let short: String = w.title.chars().take(18).collect();
                                let btn = egui::Button::new(RichText::new(short).size(11.0).color(
                                    if w.is_foreground {
                                        pal.accent
                                    } else {
                                        pal.text_muted
                                    },
                                ))
                                .fill(pal.bg_control)
                                .corner_radius(CornerRadius::same(8));
                                if ui.add(btn).clicked() {
                                    focus_window(w.hwnd);
                                }
                            }

                            // Center Dynamic Notch Pill
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .button(RichText::new("⏻").color(pal.error))
                                        .on_hover_text("Power")
                                        .clicked()
                                    {
                                        self.active_tab = if self.active_tab == NotchTab::Power {
                                            NotchTab::None
                                        } else {
                                            NotchTab::Power
                                        };
                                    }
                                    if ui
                                        .button(RichText::new("✕").color(pal.text_muted))
                                        .on_hover_text("Close Ambxst Shell")
                                        .clicked()
                                    {
                                        self.save_extra("ambxstEnabled", json!(false));
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                    if ui
                                        .button(RichText::new("⚙").color(pal.text))
                                        .on_hover_text("System & Shell Controls")
                                        .clicked()
                                    {
                                        self.active_tab = if self.active_tab == NotchTab::System {
                                            NotchTab::None
                                        } else {
                                            NotchTab::System
                                        };
                                    }
                                    if ui
                                        .button(RichText::new("🎨").color(pal.accent))
                                        .on_hover_text("Themes & Presets")
                                        .clicked()
                                    {
                                        self.active_tab = if self.active_tab == NotchTab::Themes {
                                            NotchTab::None
                                        } else {
                                            NotchTab::Themes
                                        };
                                    }

                                    let now = Local::now();
                                    let time_str = if self.use_12h {
                                        now.format("%I:%M %p").to_string()
                                    } else {
                                        now.format("%H:%M").to_string()
                                    };
                                    let notch_lbl = if !self.media_title.is_empty() {
                                        let short: String =
                                            self.media_title.chars().take(20).collect();
                                        format!("♪ {} · {}", short, time_str)
                                    } else if self.pomo_running {
                                        format!(
                                            "⏱ {:02}:{:02} · {}",
                                            self.pomo_remaining_secs / 60,
                                            self.pomo_remaining_secs % 60,
                                            time_str
                                        )
                                    } else {
                                        format!(
                                            "{} · CPU {:.0}% · Vol {:.0}%",
                                            time_str,
                                            self.cpu_pct,
                                            self.vol_scalar * 100.0
                                        )
                                    };
                                    let notch_btn = egui::Button::new(
                                        RichText::new(notch_lbl)
                                            .strong()
                                            .size(12.0)
                                            .color(pal.text),
                                    )
                                    .fill(if self.active_tab == NotchTab::Home {
                                        pal.bg_hover
                                    } else {
                                        pal.bg_control
                                    })
                                    .corner_radius(CornerRadius::same(12));
                                    if ui.add(notch_btn).clicked() {
                                        self.active_tab = if self.active_tab == NotchTab::Home {
                                            NotchTab::None
                                        } else {
                                            NotchTab::Home
                                        };
                                    }
                                },
                            );
                        });
                    });

                // Expanded Dynamic Notch Panel
                if self.active_tab != NotchTab::None {
                    ui.add_space(6.0);
                    let avail_w = ui.available_width();
                    let panel_w = 720.0_f32.min(avail_w - 24.0);
                    ui.horizontal(|ui| {
                        ui.add_space(((avail_w - panel_w) * 0.5).max(8.0));
                        Frame::new()
                            .fill(bg_panel)
                            .stroke(Stroke::new(1.2_f32, pal.border))
                            .corner_radius(radius)
                            .inner_margin(Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_width(panel_w);
                                ui.set_min_height(370.0);

                                // Notch Tab Strip
                                ui.horizontal(|ui| {
                                    for (tab, lbl) in [
                                        (NotchTab::Home, "Home"),
                                        (NotchTab::Themes, "Themes"),
                                        (NotchTab::System, "System"),
                                        (NotchTab::Launcher, "Launcher"),
                                        (NotchTab::Power, "Power"),
                                    ] {
                                        let active = self.active_tab == tab;
                                        let btn =
                                            egui::Button::new(RichText::new(lbl).strong().color(
                                                if active { pal.on_accent } else { pal.text },
                                            ))
                                            .fill(if active { pal.accent } else { pal.bg_control });
                                        if ui.add(btn).clicked() {
                                            self.active_tab = tab;
                                        }
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.button("Collapse ▲").clicked() {
                                                self.active_tab = NotchTab::None;
                                            }
                                            if ui.button("DiyarDesk Settings").clicked() {
                                                let _ = send_ipc_request(
                                                    &self.pipe_name,
                                                    &json!({ "cmd": "settings" }),
                                                    500,
                                                );
                                            }
                                        },
                                    );
                                });
                                ui.separator();

                                match self.active_tab {
                                    NotchTab::Home => self.render_home_tab(ui, &pal),
                                    NotchTab::Themes => self.render_themes_tab(ctx, ui, &pal),
                                    NotchTab::System => self.render_system_tab(ui, &pal),
                                    NotchTab::Launcher => self.render_launcher_tab(ui, &pal),
                                    NotchTab::Power => self.render_power_tab(ui, &pal),
                                    NotchTab::None => {}
                                }
                            });
                    });
                }
            });
    }
}

impl AmbxstShellApp {
    fn render_home_tab(&mut self, ui: &mut egui::Ui, pal: &AmbxstPalette) {
        ui.columns(2, |cols| {
            // Left: Media Player + Volume + Quick Toggles
            cols[0].label(RichText::new("Media & Audio").strong().color(pal.accent));
            let track = if self.media_title.is_empty() {
                "No active media".to_string()
            } else if self.media_artist.is_empty() {
                self.media_title.clone()
            } else {
                format!("{} — {}", self.media_title, self.media_artist)
            };
            cols[0].label(RichText::new(track).color(pal.text));
            cols[0].horizontal(|ui| {
                if ui.button("⏮").clicked() {
                    MediaBridge::send_media_command("prev");
                }
                if ui
                    .button(if self.media_playing {
                        "⏸ Pause"
                    } else {
                        "▶ Play"
                    })
                    .clicked()
                {
                    MediaBridge::send_media_command("playPause");
                }
                if ui.button("⏭").clicked() {
                    MediaBridge::send_media_command("next");
                }
            });
            cols[0].add_space(6.0);
            cols[0].horizontal(|ui| {
                if ui
                    .button(if self.vol_muted { "🔇" } else { "🔊" })
                    .clicked()
                {
                    self.vol_muted = !self.vol_muted;
                    self.audio.set_mute(self.vol_muted);
                }
                let mut v = self.vol_scalar * 100.0;
                if ui
                    .add(egui::Slider::new(&mut v, 0.0..=100.0).suffix("%"))
                    .changed()
                {
                    self.vol_scalar = v / 100.0;
                    self.audio.set_volume(self.vol_scalar);
                }
            });

            cols[0].add_space(10.0);
            cols[0].label(RichText::new("Quick Toggles").strong().color(pal.accent));
            cols[0].horizontal_wrapped(|ui| {
                if ui.selectable_label(self.dnd, "🔕 DND").clicked() {
                    self.dnd = !self.dnd;
                }
                if ui
                    .selectable_label(self.game_mode, "🎮 Game Mode")
                    .clicked()
                {
                    self.game_mode = !self.game_mode;
                    let _ = send_ipc_request(
                        &self.pipe_name,
                        &json!({ "cmd": if self.game_mode { "pause" } else { "resume" } }),
                        500,
                    );
                }
                if ui
                    .selectable_label(self.blue_light_on, "🌙 Blue Light")
                    .clicked()
                {
                    self.blue_light_on = !self.blue_light_on;
                    self.blue_light.set_enabled(self.blue_light_on);
                    self.save_extra("ambxstBlueLight", json!(self.blue_light_on));
                }
            });

            // Right: Pomodoro Timer + Solar Arc + Week Calendar Strip
            cols[1].label(RichText::new("Pomodoro & Day").strong().color(pal.accent));
            let mins = self.pomo_remaining_secs / 60;
            let secs = self.pomo_remaining_secs % 60;
            cols[1].label(
                RichText::new(format!("{:02}:{:02}", mins, secs))
                    .size(28.0)
                    .strong()
                    .color(pal.text),
            );
            cols[1].horizontal(|ui| {
                if ui
                    .button(if self.pomo_running {
                        "Pause"
                    } else {
                        "Start Focus"
                    })
                    .clicked()
                {
                    self.pomo_running = !self.pomo_running;
                    self.pomo_last_tick = Instant::now();
                }
                if ui.button("Reset 25m").clicked() {
                    self.pomo_running = false;
                    self.pomo_remaining_secs = 25 * 60;
                }
            });

            cols[1].add_space(10.0);
            // Solar Arc visualization
            let now = Local::now();
            let hour = now.hour() as f32 + now.minute() as f32 / 60.0;
            let prog = ((hour - 6.0) / 12.0).clamp(0.0, 1.0);
            let (arc_rect, _) = cols[1].allocate_exact_size(Vec2::new(260.0, 52.0), Sense::hover());
            let painter = cols[1].painter();
            painter.rect_filled(arc_rect, CornerRadius::same(8), pal.bg_control);
            let mut prev = None;
            for i in 0..=24 {
                let t = i as f32 / 24.0;
                let x = arc_rect.left() + 14.0 + t * (arc_rect.width() - 28.0);
                let y = arc_rect.bottom() - 10.0 - (t * std::f32::consts::PI).sin() * 30.0;
                let pt = Pos2::new(x, y);
                if let Some(p0) = prev {
                    painter.line_segment([p0, pt], Stroke::new(1.5_f32, pal.border));
                }
                prev = Some(pt);
            }
            let sx = arc_rect.left() + 14.0 + prog * (arc_rect.width() - 28.0);
            let sy = arc_rect.bottom() - 10.0 - (prog * std::f32::consts::PI).sin() * 30.0;
            painter.circle_filled(Pos2::new(sx, sy), 6.0, pal.warn);

            cols[1].add_space(6.0);
            cols[1].label(
                RichText::new(format!(
                    "{} · {:02}/{:02}/{}",
                    now.format("%A"),
                    now.day(),
                    now.month(),
                    now.year()
                ))
                .color(pal.text_muted),
            );
        });
    }

    fn render_themes_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, pal: &AmbxstPalette) {
        ui.label(
            RichText::new("Ambxst Shell Presets (11)")
                .strong()
                .color(pal.accent),
        );
        ui.horizontal_wrapped(|ui| {
            for &(id, name) in AMBXST_PRESETS {
                let active = self.preset_id == id;
                if ui.selectable_label(active, name).clicked() {
                    self.apply_preset(id);
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.oled, "OLED Pitch Black").changed() {
                let v = self.oled;
                self.save_extra("ambxstOled", json!(v));
                self.apply_preset(&self.preset_id.clone());
            }
            if ui
                .checkbox(&mut self.light_mode, "Light Override")
                .changed()
            {
                let v = self.light_mode;
                self.save_extra("ambxstLightMode", json!(v));
                self.apply_preset(&self.preset_id.clone());
            }
            if ui.checkbox(&mut self.use_12h, "12h Clock").changed() {
                let v = self.use_12h;
                self.save_extra("ambxstUse12h", json!(v));
            }
        });
        ui.separator();
        ui.label(
            RichText::new("Live Wallpapers (OpenGL 3.3)")
                .strong()
                .color(pal.accent),
        );
        let themes_copy = self.all_themes.clone();
        let mut pick: Option<String> = None;
        egui::ScrollArea::vertical()
            .max_height(210.0)
            .show(ui, |ui| {
                egui::Grid::new("amb_themes_grid")
                    .num_columns(4)
                    .spacing([8.0, 8.0])
                    .show(ui, |ui| {
                        for (idx, t) in themes_copy.iter().enumerate() {
                            let id = t.get("id").and_then(|v| v.as_str()).unwrap_or("");
                            let raw = t.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                            let lbl = self.i18n.theme_name(id, raw);
                            let tex = self.get_thumb(ctx, t);
                            ui.vertical(|ui| {
                                let (r, resp) =
                                    ui.allocate_exact_size(Vec2::new(152.0, 86.0), Sense::click());
                                if let Some(ref tx) = tex {
                                    ui.painter().image(
                                        tx.id(),
                                        r,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                } else {
                                    ui.painter().rect_filled(
                                        r,
                                        CornerRadius::same(6),
                                        pal.bg_control,
                                    );
                                }
                                ui.label(RichText::new(lbl).size(11.0).color(pal.text));
                                if resp.clicked() {
                                    pick = Some(id.to_string());
                                }
                            });
                            if (idx + 1) % 4 == 0 {
                                ui.end_row();
                            }
                        }
                    });
            });
        if let Some(tid) = pick {
            let _ = send_ipc_request(
                &self.pipe_name,
                &json!({ "cmd": "set-theme", "theme": tid }),
                800,
            );
        }
    }

    fn render_system_tab(&mut self, ui: &mut egui::Ui, pal: &AmbxstPalette) {
        ui.label(
            RichText::new("Live Hardware Telemetry")
                .strong()
                .color(pal.accent),
        );
        for (lbl, pct, col) in [
            ("CPU", self.cpu_pct, pal.accent),
            ("RAM", self.ram_pct, pal.success),
            ("Disk C:", self.disk_pct, pal.warn),
        ] {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{:<8} {:5.1}%", lbl, pct))
                        .monospace()
                        .color(pal.text),
                );
                ui.add(
                    egui::ProgressBar::new((pct / 100.0).clamp(0.0, 1.0))
                        .fill(col)
                        .desired_width(360.0),
                );
            });
        }
        ui.add_space(10.0);
        ui.separator();
        ui.label(
            RichText::new("Window Manager & Shell")
                .strong()
                .color(pal.accent),
        );
        if ui
            .checkbox(&mut self.hypr_gaps_on, "Hyprland Outer/Inner Window Gaps")
            .changed()
        {
            let v = self.hypr_gaps_on;
            self.save_extra("ambxstHyprGaps", json!(v));
            if !v {
                self.hypr_gaps.restore_all();
            }
        }
        if ui
            .checkbox(&mut self.hypr_auto_tile, "Master-Stack Auto-Tiling")
            .changed()
        {
            let v = self.hypr_auto_tile;
            self.save_extra("ambxstHyprAutoTile", json!(v));
        }
        let mut hide_tb = self.taskbar.is_hidden();
        if ui
            .checkbox(&mut hide_tb, "Hide Windows Taskbar (auto-restored on exit)")
            .changed()
        {
            self.taskbar.set_hidden(hide_tb);
            self.save_extra("ambxstHideTaskbar", json!(hide_tb));
        }
        ui.horizontal(|ui| {
            ui.label("Shell Opacity:");
            if ui
                .add(egui::Slider::new(&mut self.opacity, 0.45..=1.0).step_by(0.02))
                .changed()
            {
                let v = self.opacity;
                self.save_extra("ambxstOpacity", json!(v));
            }
        });
        let _ = &self.bar_pos;
    }

    fn render_launcher_tab(&mut self, ui: &mut egui::Ui, pal: &AmbxstPalette) {
        ui.add(
            egui::TextEdit::singleline(&mut self.launcher_query)
                .desired_width(ui.available_width())
                .hint_text("Search Windows Start Menu apps..."),
        );
        ui.add_space(6.0);
        let hits: Vec<(String, PathBuf)> = self
            .apps
            .search(&self.launcher_query, 18)
            .into_iter()
            .map(|e| (e.name.clone(), e.path.clone()))
            .collect();
        egui::ScrollArea::vertical()
            .max_height(260.0)
            .show(ui, |ui| {
                for (name, path) in hits {
                    if ui
                        .selectable_label(false, RichText::new(&name).color(pal.text).size(13.0))
                        .clicked()
                    {
                        AppIndexer::launch(&path);
                        self.active_tab = NotchTab::None;
                    }
                }
            });
    }

    fn render_power_tab(&mut self, ui: &mut egui::Ui, pal: &AmbxstPalette) {
        ui.label(RichText::new("Session & Power").strong().color(pal.accent));
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            for (act, lbl, col) in [
                ("lock", "🔒 Lock", pal.accent),
                ("sleep", "🌙 Sleep", pal.warn),
                ("signout", "🚪 Sign Out", pal.text),
                ("restart", "⟳ Restart", pal.warn),
                ("shutdown", "⏻ Shutdown", pal.error),
            ] {
                if ui
                    .add(
                        egui::Button::new(RichText::new(lbl).strong().color(col))
                            .min_size(Vec2::new(120.0, 46.0))
                            .fill(pal.bg_control),
                    )
                    .clicked()
                {
                    run_power_action(act);
                    self.active_tab = NotchTab::None;
                }
            }
        });
    }
}

pub fn run_ambxst_shell(resources_dir: PathBuf) -> Result<(), String> {
    let mon = primary_monitor();
    let w = (mon.width() as f32) / mon.dpi_scale.max(0.5);
    let viewport = egui::ViewportBuilder::default()
        .with_title("DiyarDesk Ambxst Shell")
        .with_position(Pos2::new(mon.left as f32, mon.top as f32))
        .with_inner_size([w, 44.0])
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
