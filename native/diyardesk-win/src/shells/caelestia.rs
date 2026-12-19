//! Pure Rust Caelestia Material You Desktop Shell (`--ui-shell caelestia`):
//! Left Vertical Bar + Material 3 Slide-Out Drawers (Dashboard, Launcher, Utilities, Session)
//! + Interactive Audio-Reactive Vector BongoCat + HyprGaps & 8 Material 3 Schemes.

use crate::bridges::{MediaBridge, SystemBridge};
use crate::i18n::I18n;
use crate::ipc::send_ipc_request;
use crate::profile::InstallProfile;
use crate::settings::Settings;
use crate::shells::palettes::{CaelestiaPalette, CAELESTIA_SCHEMES};
use crate::shells::sys::{
    primary_monitor, run_power_action, system_drive_usage_pct, AppBarEdge, AppIndexer,
    HyprGapsManager, ShellAudioController, ShellDock, ShellTaskbarController,
};
use crate::themes;
use crate::ui_settings::{decode_thumb_image, install_system_fonts};

use chrono::Local;
use eframe::egui::{
    self, Color32, CornerRadius, Frame, Key, Margin, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Vec2,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaelestiaDrawer {
    None,
    Dashboard,
    Launcher,
    Utilities,
    Session,
}

/// Interactive & audio-reactive vector BongoCat state (ported from `CaelestiaBongoCat.cs`).
struct BongoCatState {
    left_paw_down: bool,
    right_paw_down: bool,
    last_paw_left: bool,
    release_at: Option<Instant>,
    last_beat: Instant,
    tap_count: u64,
    smooth_peak: f32,
}

impl BongoCatState {
    fn new() -> Self {
        Self {
            left_paw_down: false,
            right_paw_down: false,
            last_paw_left: false,
            release_at: None,
            last_beat: Instant::now(),
            tap_count: 0,
            smooth_peak: 0.0,
        }
    }

    fn trigger_tap(&mut self, both: bool) {
        self.tap_count += 1;
        if both {
            self.left_paw_down = true;
            self.right_paw_down = true;
        } else if self.last_paw_left {
            self.left_paw_down = false;
            self.right_paw_down = true;
            self.last_paw_left = false;
        } else {
            self.left_paw_down = true;
            self.right_paw_down = false;
            self.last_paw_left = true;
        }
        self.release_at = Some(Instant::now() + Duration::from_millis(130));
    }

    fn feed_audio(&mut self, peak: f32) {
        self.smooth_peak = self.smooth_peak * 0.72 + peak * 0.28;
        if peak > 0.14 && self.last_beat.elapsed() >= Duration::from_millis(160) {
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
    }

    fn draw(&mut self, ui: &mut egui::Ui, pal: &CaelestiaPalette, size: Vec2) {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if resp.clicked() {
            self.trigger_tap(false);
        }
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(14), pal.surface_low);
        p.rect_stroke(
            rect,
            CornerRadius::same(14),
            Stroke::new(1.0_f32, pal.outline_variant),
            egui::StrokeKind::Inside,
        );

        let cx = rect.center().x;
        let base_y = rect.bottom() - 26.0;
        let bounce = (self.smooth_peak * 6.0).min(5.0);

        // Desk table line
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left() + 14.0, base_y),
                Pos2::new(rect.right() - 14.0, base_y + 10.0),
            ),
            CornerRadius::same(4),
            pal.surface_high,
        );

        // Cat ears (triangles)
        let head_c = Pos2::new(cx, base_y - 34.0 - bounce);
        let fur = Color32::from_rgb(245, 240, 244);
        let outline = Stroke::new(2.0_f32, pal.on_primary);
        let ear_l = vec![
            Pos2::new(head_c.x - 28.0, head_c.y - 12.0),
            Pos2::new(head_c.x - 22.0, head_c.y - 36.0),
            Pos2::new(head_c.x - 6.0, head_c.y - 22.0),
        ];
        let ear_r = vec![
            Pos2::new(head_c.x + 28.0, head_c.y - 12.0),
            Pos2::new(head_c.x + 22.0, head_c.y - 36.0),
            Pos2::new(head_c.x + 6.0, head_c.y - 22.0),
        ];
        p.add(egui::Shape::convex_polygon(ear_l, fur, outline));
        p.add(egui::Shape::convex_polygon(ear_r, fur, outline));

        // Cat head & body
        p.circle_filled(head_c, 28.0, fur);
        p.circle_stroke(head_c, 28.0, outline);

        // Eyes & cute "w" mouth
        p.circle_filled(
            Pos2::new(head_c.x - 10.0, head_c.y - 4.0),
            3.0,
            Color32::from_rgb(30, 24, 28),
        );
        p.circle_filled(
            Pos2::new(head_c.x + 10.0, head_c.y - 4.0),
            3.0,
            Color32::from_rgb(30, 24, 28),
        );
        p.circle_filled(Pos2::new(head_c.x - 15.0, head_c.y + 3.0), 4.0, pal.primary);
        p.circle_filled(Pos2::new(head_c.x + 15.0, head_c.y + 3.0), 4.0, pal.primary);
        p.line_segment(
            [
                Pos2::new(head_c.x - 4.0, head_c.y + 4.0),
                Pos2::new(head_c.x, head_c.y + 7.0),
            ],
            Stroke::new(1.8_f32, Color32::from_rgb(40, 30, 36)),
        );
        p.line_segment(
            [
                Pos2::new(head_c.x, head_c.y + 7.0),
                Pos2::new(head_c.x + 4.0, head_c.y + 4.0),
            ],
            Stroke::new(1.8_f32, Color32::from_rgb(40, 30, 36)),
        );

        // Left & Right Paws (up vs tapping desk with primary impact ring!)
        let lp = if self.left_paw_down {
            Pos2::new(cx - 24.0, base_y - 2.0)
        } else {
            Pos2::new(cx - 28.0, base_y - 18.0)
        };
        let rp = if self.right_paw_down {
            Pos2::new(cx + 24.0, base_y - 2.0)
        } else {
            Pos2::new(cx + 28.0, base_y - 18.0)
        };
        if self.left_paw_down {
            p.circle_stroke(lp, 13.0, Stroke::new(2.0_f32, pal.primary));
        }
        if self.right_paw_down {
            p.circle_stroke(rp, 13.0, Stroke::new(2.0_f32, pal.secondary));
        }
        p.circle_filled(lp, 9.0, fur);
        p.circle_stroke(lp, 9.0, outline);
        p.circle_filled(rp, 9.0, fur);
        p.circle_stroke(rp, 9.0, outline);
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
    active_ws: usize,
    launcher_query: String,
    all_themes: Vec<Value>,
    thumbs: HashMap<String, Option<TextureHandle>>,
    bongo: BongoCatState,

    audio: ShellAudioController,
    taskbar: ShellTaskbarController,
    /// Reserves the bar's strip of the desktop work area (Win32 AppBar).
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
    media_playing: bool,
    last_telem: Instant,
    last_gaps: Instant,
    expanded_width: bool,
}

impl CaelestiaShellApp {
    fn new(cc: &eframe::CreationContext<'_>, resources_dir: PathBuf) -> Self {
        install_system_fonts(&cc.egui_ctx);
        let profile = InstallProfile::current().clone();
        let pipe_name = profile.ipc_pipe_name();
        let settings = Settings::load_from(&profile.settings_file());
        let i18n = I18n::load(&resources_dir, &settings.lang);

        let scheme_id = extra_str(&settings, "caelestiaScheme", "caelestia");
        let hypr_gaps_on = extra_bool(&settings, "caelestiaHyprGaps", false);
        let hypr_auto_tile = extra_bool(&settings, "caelestiaHyprAutoTile", false);
        let outer_gap_px = extra_i32(&settings, "caelestiaHyprOuterGap", 14).clamp(0, 48);
        let inner_gap_px = extra_i32(&settings, "caelestiaHyprInnerGap", 10).clamp(0, 32);
        let hide_tb = extra_bool(&settings, "caelestiaHideTaskbar", false);

        let pal = CaelestiaPalette::get_by_id(&scheme_id, Color32::from_rgb(255, 176, 202));
        let mut taskbar = ShellTaskbarController::new();
        taskbar.set_hidden(hide_tb);

        let all_themes = themes::load_all_themes(&resources_dir, &profile.themes_dir());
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
            active_ws: 0,
            launcher_query: String::new(),
            all_themes,
            thumbs: HashMap::new(),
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
            media_playing: false,
            last_telem: Instant::now() - Duration::from_secs(10),
            last_gaps: Instant::now() - Duration::from_secs(10),
            expanded_width: false,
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

    fn sync_viewport_size(&mut self, ctx: &egui::Context) {
        let want_expanded = self.active_drawer != CaelestiaDrawer::None;
        if want_expanded != self.expanded_width {
            self.expanded_width = want_expanded;
            let mon = primary_monitor();
            let h = (mon.height() as f32) / mon.dpi_scale.max(0.5);
            let w = if want_expanded { 480.0 } else { 54.0 };
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(w, h)));
        }
    }

    fn poll_telemetry(&mut self) {
        let peak = self.sys_bridge.sample_audio_peak();
        self.bongo.feed_audio(peak);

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
        self.disk_pct = system_drive_usage_pct();
        if let Some(mjson) = self.media_bridge.poll_state_json() {
            if let Ok(mv) = serde_json::from_str::<Value>(&mjson) {
                self.media_playing = mv["playing"].as_bool().unwrap_or(false);
                self.media_title = mv["title"].as_str().unwrap_or("").to_string();
                self.media_artist = mv["artist"].as_str().unwrap_or("").to_string();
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
                .and_then(|p| decode_thumb_image(&p, 200))
                .map(|img| ctx.load_texture(format!("cae_{}", id), img, TextureOptions::LINEAR));
        self.thumbs.insert(id, tex.clone());
        tex
    }
}

impl eframe::App for CaelestiaShellApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.dock.tick(true, AppBarEdge::Left, 54.0);
        self.poll_telemetry();
        if self.last_gaps.elapsed() >= Duration::from_millis(650) {
            self.last_gaps = Instant::now();
            self.hypr_gaps.tick(
                self.hypr_gaps_on,
                self.hypr_auto_tile,
                self.outer_gap_px,
                self.inner_gap_px,
                0,
                if self.taskbar.is_hidden() { 0 } else { 48 },
                56,
                0,
                false,
            );
        }

        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.active_drawer != CaelestiaDrawer::None
        {
            self.active_drawer = CaelestiaDrawer::None;
        }
        self.sync_viewport_size(ctx);
        let interval = if self.active_drawer == CaelestiaDrawer::Dashboard {
            Duration::from_millis(50)
        } else {
            Duration::from_millis(250)
        };
        ctx.request_repaint_after(interval);

        let pal = self.pal.clone();

        // Left Vertical Material 3 Bar
        egui::SidePanel::left("caelestia_vbar")
            .exact_width(52.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0_f32, pal.outline_variant))
                    .inner_margin(Margin::symmetric(6, 10)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    let dash_btn = egui::Button::new(RichText::new("✿").size(18.0).color(
                        if self.active_drawer == CaelestiaDrawer::Dashboard {
                            pal.on_primary
                        } else {
                            pal.primary
                        },
                    ))
                    .fill(if self.active_drawer == CaelestiaDrawer::Dashboard {
                        pal.primary
                    } else {
                        pal.surface_container
                    })
                    .corner_radius(CornerRadius::same(12));
                    if ui
                        .add(dash_btn)
                        .on_hover_text("Dashboard & BongoCat")
                        .clicked()
                    {
                        self.active_drawer = if self.active_drawer == CaelestiaDrawer::Dashboard {
                            CaelestiaDrawer::None
                        } else {
                            CaelestiaDrawer::Dashboard
                        };
                    }

                    ui.add_space(10.0);
                    if ui
                        .button(RichText::new("🔍").size(15.0).color(pal.on_surface))
                        .on_hover_text("App & Theme Launcher")
                        .clicked()
                    {
                        self.active_drawer = if self.active_drawer == CaelestiaDrawer::Launcher {
                            CaelestiaDrawer::None
                        } else {
                            CaelestiaDrawer::Launcher
                        };
                    }

                    ui.add_space(14.0);
                    for ws in 0..5 {
                        let sel = self.active_ws == ws;
                        let btn = egui::Button::new(
                            RichText::new(format!("{}", ws + 1))
                                .size(11.0)
                                .color(if sel {
                                    pal.on_primary
                                } else {
                                    pal.on_surface_variant
                                }),
                        )
                        .fill(if sel { pal.primary } else { pal.surface_low })
                        .corner_radius(CornerRadius::same(10));
                        if ui.add(btn).clicked() {
                            self.active_ws = ws;
                        }
                        ui.add_space(3.0);
                    }

                    ui.add_space(16.0);
                    let now = Local::now();
                    ui.label(
                        RichText::new(now.format("%H").to_string())
                            .strong()
                            .size(15.0)
                            .color(pal.primary),
                    );
                    ui.label(
                        RichText::new(now.format("%M").to_string())
                            .strong()
                            .size(15.0)
                            .color(pal.on_surface),
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(format!("{:.0}%", self.cpu_pct))
                            .size(10.0)
                            .color(pal.tertiary),
                    );
                    ui.label(
                        RichText::new(format!("{:.0}%", self.vol_scalar * 100.0))
                            .size(10.0)
                            .color(pal.secondary),
                    );

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                        if ui
                            .button(RichText::new("✕").color(pal.on_surface_variant))
                            .on_hover_text("Close Caelestia Shell")
                            .clicked()
                        {
                            self.save_extra("caelestiaEnabled", json!(false));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.add_space(4.0);
                        if ui
                            .button(RichText::new("⏻").size(15.0).color(pal.error))
                            .on_hover_text("Session & Power")
                            .clicked()
                        {
                            self.active_drawer = if self.active_drawer == CaelestiaDrawer::Session {
                                CaelestiaDrawer::None
                            } else {
                                CaelestiaDrawer::Session
                            };
                        }
                        ui.add_space(4.0);
                        if ui
                            .button(RichText::new("⚙").size(15.0).color(pal.on_surface))
                            .on_hover_text("Utilities & Schemes")
                            .clicked()
                        {
                            self.active_drawer = if self.active_drawer == CaelestiaDrawer::Utilities
                            {
                                CaelestiaDrawer::None
                            } else {
                                CaelestiaDrawer::Utilities
                            };
                        }
                    });
                });
            });

        // Slide-Out Material 3 Drawer
        if self.active_drawer != CaelestiaDrawer::None {
            egui::CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(pal.surface_lowest)
                        .stroke(Stroke::new(1.0_f32, pal.outline_variant))
                        .corner_radius(CornerRadius::same(16))
                        .inner_margin(Margin::same(16)),
                )
                .show(ctx, |ui| match self.active_drawer {
                    CaelestiaDrawer::Dashboard => self.render_dashboard(ui, &pal),
                    CaelestiaDrawer::Launcher => self.render_launcher(ctx, ui, &pal),
                    CaelestiaDrawer::Utilities => self.render_utilities(ui, &pal),
                    CaelestiaDrawer::Session => self.render_session(ui, &pal),
                    CaelestiaDrawer::None => {}
                });
        }
    }
}

impl CaelestiaShellApp {
    fn render_dashboard(&mut self, ui: &mut egui::Ui, pal: &CaelestiaPalette) {
        let now = Local::now();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Caelestia Dashboard")
                    .strong()
                    .size(16.0)
                    .color(pal.primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.active_drawer = CaelestiaDrawer::None;
                }
            });
        });
        ui.label(
            RichText::new(now.format("%A, %d %B · %H:%M:%S").to_string())
                .size(12.5)
                .color(pal.on_surface_variant),
        );
        ui.add_space(10.0);

        self.bongo
            .draw(ui, pal, Vec2::new(ui.available_width(), 126.0));
        ui.label(
            RichText::new(format!(
                "BongoCat · Click to tap or play music! (Taps: {})",
                self.bongo.tap_count
            ))
            .size(11.0)
            .color(pal.on_surface_variant),
        );
        ui.add_space(10.0);

        Frame::new()
            .fill(pal.surface_container)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                let track = if self.media_title.is_empty() {
                    "No media playing".to_string()
                } else {
                    format!("{} — {}", self.media_title, self.media_artist)
                };
                ui.label(RichText::new(track).strong().color(pal.on_surface));
                ui.horizontal(|ui| {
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
            });

        ui.add_space(10.0);
        for (lbl, pct, col) in [
            ("CPU", self.cpu_pct, pal.primary),
            ("RAM", self.ram_pct, pal.secondary),
            ("Disk C:", self.disk_pct, pal.tertiary),
        ] {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{:<8} {:5.1}%", lbl, pct))
                        .monospace()
                        .color(pal.on_surface),
                );
                ui.add(
                    egui::ProgressBar::new((pct / 100.0).clamp(0.0, 1.0))
                        .fill(col)
                        .desired_width(240.0),
                );
            });
        }
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("⏸ Pause/Resume Wallpaper").clicked() {
                let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "toggle-pause" }), 500);
            }
            if ui.button("⚙ DiyarDesk Settings").clicked() {
                let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "settings" }), 500);
            }
        });
    }

    fn render_launcher(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, pal: &CaelestiaPalette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Launcher & Wallpapers")
                    .strong()
                    .size(16.0)
                    .color(pal.primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.active_drawer = CaelestiaDrawer::None;
                }
            });
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.launcher_query)
                .desired_width(ui.available_width())
                .hint_text("Search apps or themes..."),
        );
        ui.add_space(6.0);
        let hits: Vec<(String, PathBuf)> = self
            .apps
            .search(&self.launcher_query, 10)
            .into_iter()
            .map(|e| (e.name.clone(), e.path.clone()))
            .collect();
        ui.label(
            RichText::new("Applications")
                .size(12.0)
                .color(pal.secondary),
        );
        egui::ScrollArea::vertical()
            .id_salt("cae_apps")
            .max_height(200.0)
            .show(ui, |ui| {
                for (name, path) in hits {
                    if ui
                        .selectable_label(false, RichText::new(&name).color(pal.on_surface))
                        .clicked()
                    {
                        AppIndexer::launch(&path);
                        self.active_drawer = CaelestiaDrawer::None;
                    }
                }
            });
        ui.separator();
        ui.label(
            RichText::new("Live Wallpapers")
                .size(12.0)
                .color(pal.secondary),
        );
        let themes_copy = self.all_themes.clone();
        let mut pick: Option<String> = None;
        egui::ScrollArea::vertical()
            .id_salt("cae_walls")
            .max_height(260.0)
            .show(ui, |ui| {
                egui::Grid::new("cae_wall_grid")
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
                                    ui.allocate_exact_size(Vec2::new(178.0, 98.0), Sense::click());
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
                                        CornerRadius::same(8),
                                        pal.surface_container,
                                    );
                                }
                                ui.label(RichText::new(title).size(11.0).color(pal.on_surface));
                                if resp.clicked() {
                                    pick = Some(id.to_string());
                                }
                            });
                            if (idx + 1) % 2 == 0 {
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

    fn render_utilities(&mut self, ui: &mut egui::Ui, pal: &CaelestiaPalette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Caelestia Utilities")
                    .strong()
                    .size(16.0)
                    .color(pal.primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.active_drawer = CaelestiaDrawer::None;
                }
            });
        });
        ui.separator();
        ui.label(
            RichText::new("Material 3 Color Scheme (8)")
                .strong()
                .color(pal.secondary),
        );
        ui.horizontal_wrapped(|ui| {
            for &(id, name) in CAELESTIA_SCHEMES {
                if ui.selectable_label(self.scheme_id == id, name).clicked() {
                    self.set_scheme(id);
                }
            }
        });
        ui.add_space(10.0);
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
        ui.add_space(10.0);
        ui.separator();
        ui.label(
            RichText::new("Hyprland Gaps & Taskbar")
                .strong()
                .color(pal.secondary),
        );
        if ui
            .checkbox(&mut self.hypr_gaps_on, "Enable Window Gaps")
            .changed()
        {
            let v = self.hypr_gaps_on;
            self.save_extra("caelestiaHyprGaps", json!(v));
            if !v {
                self.hypr_gaps.restore_all();
            }
        }
        if ui
            .checkbox(&mut self.hypr_auto_tile, "Master-Stack Auto-Tile")
            .changed()
        {
            let v = self.hypr_auto_tile;
            self.save_extra("caelestiaHyprAutoTile", json!(v));
        }
        if ui
            .add(egui::Slider::new(&mut self.outer_gap_px, 0..=48).text("Outer Gap"))
            .changed()
        {
            let v = self.outer_gap_px;
            self.save_extra("caelestiaHyprOuterGap", json!(v));
        }
        if ui
            .add(egui::Slider::new(&mut self.inner_gap_px, 0..=32).text("Inner Gap"))
            .changed()
        {
            let v = self.inner_gap_px;
            self.save_extra("caelestiaHyprInnerGap", json!(v));
        }
        let mut hide_tb = self.taskbar.is_hidden();
        if ui.checkbox(&mut hide_tb, "Hide Windows Taskbar").changed() {
            self.taskbar.set_hidden(hide_tb);
            self.save_extra("caelestiaHideTaskbar", json!(hide_tb));
        }
    }

    fn render_session(&mut self, ui: &mut egui::Ui, pal: &CaelestiaPalette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Session & Power")
                    .strong()
                    .size(16.0)
                    .color(pal.primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.active_drawer = CaelestiaDrawer::None;
                }
            });
        });
        ui.add_space(12.0);
        for (act, lbl, col) in [
            ("lock", "🔒 Lock Screen", pal.primary),
            ("sleep", "🌙 Sleep", pal.tertiary),
            ("signout", "🚪 Sign Out", pal.on_surface),
            ("restart", "⟳ Restart", pal.tertiary),
            ("shutdown", "⏻ Shut Down", pal.error),
        ] {
            if ui
                .add(
                    egui::Button::new(RichText::new(lbl).strong().size(14.0).color(col))
                        .min_size(Vec2::new(ui.available_width(), 44.0))
                        .fill(pal.surface_container),
                )
                .clicked()
            {
                run_power_action(act);
                self.active_drawer = CaelestiaDrawer::None;
            }
            ui.add_space(6.0);
        }
    }
}

pub fn run_caelestia_shell(resources_dir: PathBuf) -> Result<(), String> {
    let mon = primary_monitor();
    let h = (mon.height() as f32) / mon.dpi_scale.max(0.5);
    let viewport = egui::ViewportBuilder::default()
        .with_title("DiyarDesk Caelestia Shell")
        .with_position(Pos2::new(mon.left as f32, mon.top as f32))
        .with_inner_size([54.0, h])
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
