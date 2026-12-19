//! Pure Rust ML4W Hyprland-style Desktop Shell (`--ui-shell ml4w`):
//! Top Bar + Left Wallpaper Sidebar + Right Control Center (9 color schemes + terminal dots,
//! Hyprland outer/inner window gaps + Master-Stack auto-tiling, warm Blue Light Filter overlay)
//! + Fuzzy App Launcher + Calendar & Power modals.

use crate::bridges::{MediaBridge, SystemBridge};
use crate::i18n::I18n;
use crate::ipc::send_ipc_request;
use crate::profile::InstallProfile;
use crate::settings::Settings;
use crate::shells::palettes::{with_alpha, Ml4wPalette, ML4W_SCHEMES};
use crate::shells::sys::{
    focus_window, foreground_window_title, list_running_windows, primary_monitor, run_power_action,
    AppBarEdge, AppIndexer, BlueLightOverlay, HyprGapsManager, RunningWindow, ShellAudioController,
    ShellDock, ShellTaskbarController,
};
use crate::themes;
use crate::ui_settings::{decode_thumb_image, install_system_fonts};

use chrono::{Datelike, Local};
use eframe::egui::{
    self, Color32, CornerRadius, Frame, Key, Margin, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Vec2,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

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
    active_ws: usize,
    launcher_query: String,
    all_themes: Vec<Value>,
    thumbs: HashMap<String, Option<TextureHandle>>,

    audio: ShellAudioController,
    taskbar: ShellTaskbarController,
    /// Reserves the bar's strip of the desktop work area (Win32 AppBar).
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
    fg_title: String,
    running_wins: Vec<RunningWindow>,
    last_telem: Instant,
    last_gaps: Instant,
    expanded_height: bool,
}

impl Ml4wShellApp {
    fn new(cc: &eframe::CreationContext<'_>, resources_dir: PathBuf) -> Self {
        install_system_fonts(&cc.egui_ctx);
        let profile = InstallProfile::current().clone();
        let pipe_name = profile.ipc_pipe_name();
        let settings = Settings::load_from(&profile.settings_file());
        let i18n = I18n::load(&resources_dir, &settings.lang);

        let scheme_id = extra_str(&settings, "ml4wScheme", "ml4w");
        let opacity = extra_f32(&settings, "ml4wOpacity", 0.88).clamp(0.45, 1.0);
        let hypr_gaps_on = extra_bool(&settings, "ml4wHyprGaps", false);
        let hypr_auto_tile = extra_bool(&settings, "ml4wHyprAutoTile", false);
        let outer_gap_px = extra_i32(&settings, "ml4wHyprOuterGap", 14).clamp(0, 48);
        let inner_gap_px = extra_i32(&settings, "ml4wHyprInnerGap", 10).clamp(0, 32);
        let blue_light_on = extra_bool(&settings, "ml4wBlueLight", false);
        let hide_tb = extra_bool(&settings, "ml4wHideTaskbar", false);

        let pal = Ml4wPalette::get_by_id(&scheme_id, Color32::from_rgb(123, 232, 232));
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
            scheme_id,
            opacity,
            hypr_gaps_on,
            hypr_auto_tile,
            outer_gap_px,
            inner_gap_px,
            blue_light_on,
            active_panel: Ml4wPanel::None,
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
            fg_title: String::new(),
            running_wins: Vec::new(),
            last_telem: Instant::now() - Duration::from_secs(10),
            last_gaps: Instant::now() - Duration::from_secs(10),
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

    fn set_scheme(&mut self, id: &str) {
        self.scheme_id = id.to_string();
        self.pal = Ml4wPalette::get_by_id(&self.scheme_id, Color32::from_rgb(123, 232, 232));
        self.save_extra("ml4wScheme", json!(self.scheme_id));
    }

    fn sync_viewport_size(&mut self, ctx: &egui::Context) {
        let want_expanded = self.active_panel != Ml4wPanel::None;
        if want_expanded != self.expanded_height {
            self.expanded_height = want_expanded;
            let mon = primary_monitor();
            let w = (mon.width() as f32) / mon.dpi_scale.max(0.5);
            let h = if want_expanded { 540.0 } else { 44.0 };
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(w, h)));
        }
    }

    fn poll_telemetry(&mut self) {
        if self.last_telem.elapsed() < Duration::from_millis(900) {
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
        let _ = self.media_bridge.poll_state_json();
        self.fg_title = foreground_window_title();
        self.running_wins = list_running_windows(std::process::id(), 8);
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
}

impl eframe::App for Ml4wShellApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.dock.tick(true, AppBarEdge::Top, 44.0);
        self.poll_telemetry();
        if self.last_gaps.elapsed() >= Duration::from_millis(600) {
            self.last_gaps = Instant::now();
            self.hypr_gaps.tick(
                self.hypr_gaps_on,
                self.hypr_auto_tile,
                self.outer_gap_px,
                self.inner_gap_px,
                46,
                if self.taskbar.is_hidden() { 0 } else { 48 },
                0,
                0,
                false,
            );
        }

        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.active_panel != Ml4wPanel::None {
            self.active_panel = Ml4wPanel::None;
        }
        self.sync_viewport_size(ctx);
        ctx.request_repaint_after(Duration::from_millis(250));

        let pal = self.pal.clone();
        let bg_bar = with_alpha(pal.bg_base, self.opacity);
        let bg_panel = with_alpha(pal.bg_elevated, (self.opacity + 0.06).min(1.0));

        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                // ML4W Hyprland Top Bar
                Frame::new()
                    .fill(bg_bar)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.set_height(28.0);
                        ui.horizontal(|ui| {
                            if ui
                                .button(RichText::new("◈ ML4W").strong().color(pal.accent))
                                .clicked()
                            {
                                self.active_panel = if self.active_panel == Ml4wPanel::Launcher {
                                    Ml4wPanel::None
                                } else {
                                    Ml4wPanel::Launcher
                                };
                            }
                            if ui
                                .button(RichText::new("🖼 Wallpapers").color(pal.text))
                                .clicked()
                            {
                                self.active_panel = if self.active_panel == Ml4wPanel::Wallpapers {
                                    Ml4wPanel::None
                                } else {
                                    Ml4wPanel::Wallpapers
                                };
                            }

                            ui.add_space(6.0);
                            for ws in 0..5 {
                                let sel = self.active_ws == ws;
                                let btn = egui::Button::new(
                                    RichText::new(format!("{}", ws + 1))
                                        .size(11.5)
                                        .color(if sel { pal.on_accent } else { pal.text_muted }),
                                )
                                .fill(if sel { pal.accent } else { pal.bg_control })
                                .corner_radius(CornerRadius::same(8));
                                if ui.add(btn).clicked() {
                                    self.active_ws = ws;
                                }
                            }

                            if !self.fg_title.is_empty() {
                                ui.add_space(8.0);
                                let short: String = self.fg_title.chars().take(28).collect();
                                ui.label(RichText::new(short).size(11.5).color(pal.text_muted));
                            }

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .button(RichText::new("⏻").color(pal.error))
                                        .on_hover_text("Power Menu")
                                        .clicked()
                                    {
                                        self.active_panel = if self.active_panel == Ml4wPanel::Power
                                        {
                                            Ml4wPanel::None
                                        } else {
                                            Ml4wPanel::Power
                                        };
                                    }
                                    if ui
                                        .button(RichText::new("✕").color(pal.text_muted))
                                        .on_hover_text("Close ML4W Shell")
                                        .clicked()
                                    {
                                        self.save_extra("ml4wEnabled", json!(false));
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                    if ui
                                        .button(RichText::new("☰ Control").color(pal.accent))
                                        .clicked()
                                    {
                                        self.active_panel =
                                            if self.active_panel == Ml4wPanel::ControlCenter {
                                                Ml4wPanel::None
                                            } else {
                                                Ml4wPanel::ControlCenter
                                            };
                                    }
                                    let now = Local::now();
                                    if ui
                                        .button(
                                            RichText::new(now.format("%H:%M · %d %b").to_string())
                                                .strong()
                                                .color(pal.text),
                                        )
                                        .clicked()
                                    {
                                        self.active_panel =
                                            if self.active_panel == Ml4wPanel::Calendar {
                                                Ml4wPanel::None
                                            } else {
                                                Ml4wPanel::Calendar
                                            };
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "CPU {:.0}% · RAM {:.0}% · Vol {:.0}%",
                                            self.cpu_pct,
                                            self.ram_pct,
                                            self.vol_scalar * 100.0
                                        ))
                                        .size(11.5)
                                        .color(pal.text_muted),
                                    );
                                },
                            );
                        });
                    });

                // Active Sidebar / Overlay Modal
                match self.active_panel {
                    Ml4wPanel::Wallpapers => {
                        ui.add_space(6.0);
                        Frame::new()
                            .fill(bg_panel)
                            .stroke(Stroke::new(1.2_f32, pal.border))
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(420.0);
                                ui.set_min_height(460.0);
                                self.render_wallpaper_sidebar(ctx, ui, &pal);
                            });
                    }
                    Ml4wPanel::ControlCenter => {
                        ui.add_space(6.0);
                        let avail = ui.available_width();
                        ui.horizontal(|ui| {
                            ui.add_space((avail - 420.0).max(8.0));
                            Frame::new()
                                .fill(bg_panel)
                                .stroke(Stroke::new(1.2_f32, pal.border))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_width(390.0);
                                    ui.set_min_height(460.0);
                                    self.render_control_sidebar(ui, &pal);
                                });
                        });
                    }
                    Ml4wPanel::Launcher => {
                        ui.add_space(12.0);
                        let avail = ui.available_width();
                        ui.horizontal(|ui| {
                            ui.add_space(((avail - 520.0) * 0.5).max(8.0));
                            Frame::new()
                                .fill(bg_panel)
                                .stroke(Stroke::new(1.2_f32, pal.border))
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_width(500.0);
                                    ui.set_min_height(380.0);
                                    self.render_launcher(ui, &pal);
                                });
                        });
                    }
                    Ml4wPanel::Calendar => {
                        ui.add_space(8.0);
                        let avail = ui.available_width();
                        ui.horizontal(|ui| {
                            ui.add_space((avail - 340.0).max(8.0));
                            Frame::new()
                                .fill(bg_panel)
                                .stroke(Stroke::new(1.2_f32, pal.border))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_width(310.0);
                                    self.render_calendar(ui, &pal);
                                });
                        });
                    }
                    Ml4wPanel::Power => {
                        ui.add_space(12.0);
                        let avail = ui.available_width();
                        ui.horizontal(|ui| {
                            ui.add_space(((avail - 560.0) * 0.5).max(8.0));
                            Frame::new()
                                .fill(bg_panel)
                                .stroke(Stroke::new(1.2_f32, pal.border))
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::same(16))
                                .show(ui, |ui| {
                                    ui.set_width(520.0);
                                    self.render_power(ui, &pal);
                                });
                        });
                    }
                    Ml4wPanel::None => {}
                }
            });
    }
}

impl Ml4wShellApp {
    fn render_wallpaper_sidebar(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &Ml4wPalette,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("ML4W Wallpapers")
                    .strong()
                    .size(15.0)
                    .color(pal.accent),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.active_panel = Ml4wPanel::None;
                }
                if ui.button("↻ Reload").clicked() {
                    let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "reload" }), 600);
                }
                if ui.button("🎲 Next").clicked() {
                    let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "next" }), 600);
                }
            });
        });
        ui.separator();

        let themes_copy = self.all_themes.clone();
        let mut chosen: Option<String> = None;
        egui::ScrollArea::vertical()
            .max_height(400.0)
            .show(ui, |ui| {
                egui::Grid::new("ml4w_wall_grid")
                    .num_columns(2)
                    .spacing([8.0, 8.0])
                    .show(ui, |ui| {
                        for (idx, t) in themes_copy.iter().enumerate() {
                            let id = t.get("id").and_then(|v| v.as_str()).unwrap_or("");
                            let raw = t.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                            let title = self.i18n.theme_name(id, raw);
                            let tex = self.get_thumb(ctx, t);
                            ui.vertical(|ui| {
                                let (r, resp) =
                                    ui.allocate_exact_size(Vec2::new(186.0, 104.0), Sense::click());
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
                                ui.label(RichText::new(title).size(11.5).color(pal.text));
                                if resp.clicked() {
                                    chosen = Some(id.to_string());
                                }
                            });
                            if (idx + 1) % 2 == 0 {
                                ui.end_row();
                            }
                        }
                    });
            });
        if let Some(tid) = chosen {
            let _ = send_ipc_request(
                &self.pipe_name,
                &json!({ "cmd": "set-theme", "theme": tid }),
                800,
            );
        }
    }

    fn render_control_sidebar(&mut self, ui: &mut egui::Ui, pal: &Ml4wPalette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("ML4W Control Center")
                    .strong()
                    .size(15.0)
                    .color(pal.accent),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.active_panel = Ml4wPanel::None;
                }
            });
        });
        ui.separator();

        // Audio
        ui.horizontal(|ui| {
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
        ui.add_space(6.0);

        // Color Schemes + 8 terminal dots
        ui.label(RichText::new("Color Scheme (9)").strong().color(pal.accent));
        ui.horizontal_wrapped(|ui| {
            for &(id, name) in ML4W_SCHEMES {
                if ui.selectable_label(self.scheme_id == id, name).clicked() {
                    self.set_scheme(id);
                }
            }
        });
        ui.horizontal(|ui| {
            for dot in pal.term_dots {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 5.5, dot);
            }
        });
        ui.add_space(8.0);
        ui.separator();

        // Hyprland Window Gaps & Master-Stack Auto-Tile
        ui.label(
            RichText::new("Hyprland Window Gaps & Tiling")
                .strong()
                .color(pal.accent),
        );
        if ui
            .checkbox(&mut self.hypr_gaps_on, "Enable Window Gaps")
            .changed()
        {
            let v = self.hypr_gaps_on;
            self.save_extra("ml4wHyprGaps", json!(v));
            if !v {
                self.hypr_gaps.restore_all();
            }
        }
        if ui
            .checkbox(&mut self.hypr_auto_tile, "Master-Stack Auto-Tiling")
            .changed()
        {
            let v = self.hypr_auto_tile;
            self.save_extra("ml4wHyprAutoTile", json!(v));
        }
        if ui
            .add(egui::Slider::new(&mut self.outer_gap_px, 0..=48).text("Outer Gap (px)"))
            .changed()
        {
            let v = self.outer_gap_px;
            self.save_extra("ml4wHyprOuterGap", json!(v));
        }
        if ui
            .add(egui::Slider::new(&mut self.inner_gap_px, 0..=32).text("Inner Gap (px)"))
            .changed()
        {
            let v = self.inner_gap_px;
            self.save_extra("ml4wHyprInnerGap", json!(v));
        }
        ui.horizontal(|ui| {
            if ui.button("Retile Now").clicked() {
                self.hypr_gaps.tick(
                    self.hypr_gaps_on,
                    self.hypr_auto_tile,
                    self.outer_gap_px,
                    self.inner_gap_px,
                    46,
                    if self.taskbar.is_hidden() { 0 } else { 48 },
                    0,
                    0,
                    true,
                );
            }
            if ui.button("Restore Windows").clicked() {
                self.hypr_gaps_on = false;
                self.hypr_gaps.restore_all();
                self.save_extra("ml4wHyprGaps", json!(false));
            }
        });

        ui.add_space(8.0);
        ui.separator();
        if ui
            .checkbox(&mut self.blue_light_on, "Warm Blue Light Filter")
            .changed()
        {
            self.blue_light.set_enabled(self.blue_light_on);
            self.save_extra("ml4wBlueLight", json!(self.blue_light_on));
        }
        let mut hide_tb = self.taskbar.is_hidden();
        if ui.checkbox(&mut hide_tb, "Hide Windows Taskbar").changed() {
            self.taskbar.set_hidden(hide_tb);
            self.save_extra("ml4wHideTaskbar", json!(hide_tb));
        }
        if ui
            .add(egui::Slider::new(&mut self.opacity, 0.45..=1.0).text("Opacity"))
            .changed()
        {
            let v = self.opacity;
            self.save_extra("ml4wOpacity", json!(v));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("DiyarDesk Settings").clicked() {
                let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "settings" }), 500);
            }
            if ui.button("Theme Switcher").clicked() {
                let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "switcher" }), 500);
            }
        });
    }

    fn render_launcher(&mut self, ui: &mut egui::Ui, pal: &Ml4wPalette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("ML4W App Launcher")
                    .strong()
                    .color(pal.accent),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.active_panel = Ml4wPanel::None;
                }
            });
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.launcher_query)
                .desired_width(ui.available_width())
                .hint_text("Type app name..."),
        );
        ui.add_space(6.0);
        let hits: Vec<(String, PathBuf)> = self
            .apps
            .search(&self.launcher_query, 16)
            .into_iter()
            .map(|e| (e.name.clone(), e.path.clone()))
            .collect();
        egui::ScrollArea::vertical()
            .max_height(280.0)
            .show(ui, |ui| {
                for (name, path) in hits {
                    if ui
                        .selectable_label(false, RichText::new(&name).color(pal.text).size(13.0))
                        .clicked()
                    {
                        AppIndexer::launch(&path);
                        self.active_panel = Ml4wPanel::None;
                    }
                }
            });
        if !self.running_wins.is_empty() {
            ui.separator();
            ui.label(
                RichText::new("Running Windows")
                    .size(11.5)
                    .color(pal.text_muted),
            );
            ui.horizontal_wrapped(|ui| {
                for w in self.running_wins.iter().take(6) {
                    let s: String = w.title.chars().take(16).collect();
                    if ui.button(s).clicked() {
                        focus_window(w.hwnd);
                        self.active_panel = Ml4wPanel::None;
                    }
                }
            });
        }
    }

    fn render_calendar(&mut self, ui: &mut egui::Ui, pal: &Ml4wPalette) {
        let now = Local::now();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(now.format("%B %Y").to_string())
                    .strong()
                    .size(16.0)
                    .color(pal.accent),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.active_panel = Ml4wPanel::None;
                }
            });
        });
        ui.separator();
        ui.label(
            RichText::new(now.format("%A, %d %B %Y · %H:%M:%S").to_string())
                .size(13.0)
                .color(pal.text),
        );
        ui.add_space(6.0);
        let today = now.day();
        egui::Grid::new("ml4w_cal_grid")
            .num_columns(7)
            .spacing([6.0, 6.0])
            .show(ui, |ui| {
                for d in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
                    ui.label(RichText::new(d).strong().color(pal.text_muted));
                }
                ui.end_row();
                for day in 1..=31u32 {
                    let is_today = day == today;
                    ui.label(
                        RichText::new(format!("{:2}", day))
                            .strong()
                            .color(if is_today { pal.accent } else { pal.text }),
                    );
                    if day % 7 == 0 {
                        ui.end_row();
                    }
                }
            });
    }

    fn render_power(&mut self, ui: &mut egui::Ui, pal: &Ml4wPalette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Power Options")
                    .strong()
                    .size(15.0)
                    .color(pal.accent),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.active_panel = Ml4wPanel::None;
                }
            });
        });
        ui.add_space(8.0);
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
                            .min_size(Vec2::new(92.0, 44.0))
                            .fill(pal.bg_control),
                    )
                    .clicked()
                {
                    run_power_action(act);
                    self.active_panel = Ml4wPanel::None;
                }
            }
        });
    }
}

pub fn run_ml4w_shell(resources_dir: PathBuf) -> Result<(), String> {
    let mon = primary_monitor();
    let w = (mon.width() as f32) / mon.dpi_scale.max(0.5);
    let viewport = egui::ViewportBuilder::default()
        .with_title("DiyarDesk ML4W Shell")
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
