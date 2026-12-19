use crate::bridges::is_windows_dark_mode;
use crate::gl_host::GlEmbeddedPreview;
use crate::i18n::{I18n, SUPPORTED_LANGS};
use crate::ipc::send_ipc_request;
use crate::profile::{export_diagnostics_zip, InstallProfile};
use crate::settings::Settings;
use crate::themes;

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, Frame, Margin,
    Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Vec2,
};
use eframe::glow::{self, HasContext};
use qrcode::{Color as QrColor, QrCode};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PREVIEW_W: i32 = 640;
const PREVIEW_H: i32 = 360;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Themes,
    System,
}

/// Shared offscreen OpenGL FBO + embedded `diyardesk_gl` renderer owned inside `egui_glow`.
struct LivePreviewGlState {
    engine: Option<GlEmbeddedPreview>,
    fbo: Option<glow::NativeFramebuffer>,
    color_tex: Option<glow::NativeTexture>,
    egui_tex_id: Option<egui::TextureId>,
    last_frame: Instant,
    loaded_theme: String,
    paused: bool,
    pending_messages: Vec<String>,
    pending_mouse: Vec<(i32, f32, f32)>,
}

impl LivePreviewGlState {
    fn new() -> Self {
        Self {
            engine: None,
            fbo: None,
            color_tex: None,
            egui_tex_id: None,
            last_frame: Instant::now(),
            loaded_theme: String::new(),
            paused: false,
            pending_messages: Vec::new(),
            pending_mouse: Vec::new(),
        }
    }

    fn render_step(&mut self, gl: &glow::Context) {
        let (Some(ref eng), Some(fbo)) = (&self.engine, self.fbo) else {
            return;
        };
        for msg in self.pending_messages.drain(..) {
            eng.post_json(&msg);
        }
        for (kind, x, y) in self.pending_mouse.drain(..) {
            let _ = eng.send_mouse(kind, x, y);
        }
        eng.set_paused(self.paused);
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        self.last_frame = now;

        unsafe {
            let prev_fbo = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING) as u32;
            let mut prev_vp = [0i32; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut prev_vp);

            let fbo_id = fbo.0.get();
            eng.render(if self.paused { 0.0 } else { dt }, fbo_id);

            // Restore egui's FBO and viewport
            gl.bind_framebuffer(
                glow::FRAMEBUFFER,
                std::num::NonZeroU32::new(prev_fbo).map(glow::NativeFramebuffer),
            );
            gl.viewport(prev_vp[0], prev_vp[1], prev_vp[2], prev_vp[3]);
        }
    }

    fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            if let Some(ref mut eng) = self.engine {
                eng.destroy_gl();
            }
            self.engine = None;
            if let Some(fbo) = self.fbo.take() {
                gl.delete_framebuffer(fbo);
            }
            if let Some(tex) = self.color_tex.take() {
                gl.delete_texture(tex);
            }
        }
    }
}

struct SettingsApp {
    resources_dir: PathBuf,
    profile: InstallProfile,
    pipe_name: String,
    settings: Settings,
    i18n: I18n,
    all_themes: Vec<Value>,
    selected_theme: String,
    active_tab: SettingsTab,
    active_category: String,
    search_query: String,
    live_preview: bool,
    preview_gl: Arc<Mutex<LivePreviewGlState>>,
    thumbs: HashMap<String, Option<TextureHandle>>,
    daemon_ram_mb: f64,
    daemon_paused: bool,
    autostart_on: bool,
    lan_status: Value,
    status_toast: Option<(String, Instant)>,
    last_status_poll: Instant,
    dark_mode: bool,
    pending_native_confirm: Option<(PathBuf, String, String)>,
}

impl SettingsApp {
    fn new(cc: &eframe::CreationContext<'_>, resources_dir: PathBuf) -> Self {
        install_system_fonts(&cc.egui_ctx);
        let dark_mode = is_windows_dark_mode();
        apply_visuals(&cc.egui_ctx, dark_mode);

        let profile = InstallProfile::current().clone();
        let pipe_name = profile.ipc_pipe_name();
        let settings = Settings::load_from(&profile.settings_file());
        let i18n = I18n::load(&resources_dir, &settings.lang);
        let all_themes = themes::load_all_themes(&resources_dir, &profile.themes_dir());
        let selected_theme = settings.theme.clone();

        let preview_gl = Arc::new(Mutex::new(LivePreviewGlState::new()));
        if let (Some(gl), Some(painter)) = (
            cc.gl.as_ref(),
            cc.egui_ctx.data(|_| Option::<()>::None).or(Some(())),
        ) {
            let _ = (gl, painter);
        }

        let mut app = Self {
            resources_dir,
            profile,
            pipe_name,
            settings,
            i18n,
            all_themes,
            selected_theme,
            active_tab: SettingsTab::Themes,
            active_category: "all".to_string(),
            search_query: String::new(),
            live_preview: true,
            preview_gl,
            thumbs: HashMap::new(),
            daemon_ram_mb: 0.0,
            daemon_paused: false,
            autostart_on: crate::profile::autostart::is_enabled(),
            lan_status: json!({ "active": false }),
            status_toast: None,
            last_status_poll: Instant::now() - Duration::from_secs(10),
            dark_mode,
            pending_native_confirm: None,
        };
        app.queue_preview_sync();
        app.poll_daemon_status();
        app
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
    }

    fn ipc_call(&self, req: Value) -> Option<Value> {
        send_ipc_request(&self.pipe_name, &req, 800).ok()
    }

    fn poll_daemon_status(&mut self) {
        self.last_status_poll = Instant::now();
        if let Some(resp) = self.ipc_call(json!({ "cmd": "status" })) {
            if let Some(mb) = resp.get("ramMb").and_then(|v| v.as_f64()) {
                self.daemon_ram_mb = mb;
            }
            if let Some(p) = resp.get("paused").and_then(|v| v.as_bool()) {
                self.daemon_paused = p;
            }
        }
        if let Some(lan) = self.ipc_call(json!({ "cmd": "lan-status" })) {
            self.lan_status = lan;
        }
        if let Some(icons_resp) = self.ipc_call(json!({ "cmd": "get-icons" })) {
            if let Some(icons_json) = icons_resp.get("previewIcons").and_then(|v| v.as_str()) {
                if let Ok(mut st) = self.preview_gl.lock() {
                    st.pending_messages.push(icons_json.to_string());
                }
            }
        }
    }

    fn queue_preview_sync(&mut self) {
        let tid = self.selected_theme.clone();
        let themes_dir = self.profile.themes_dir();
        if let Ok(mut st) = self.preview_gl.lock() {
            if themes::is_native_gl_theme(&themes_dir, &tid) {
                if st.loaded_theme != tid {
                    if let Some(cmsg) = themes::build_custom_gl_message(&themes_dir, &tid) {
                        st.pending_messages.push(cmsg);
                    } else {
                        st.pending_messages
                            .push(json!({ "t": "theme", "id": tid }).to_string());
                    }
                    st.loaded_theme = tid.clone();
                }
                let mut params = self.settings.params_for(&tid);
                params.insert(
                    "iconIslands".into(),
                    Value::from(if self.settings.icon_islands { 1 } else { 0 }),
                );
                st.pending_messages
                    .push(json!({ "t": "settings", "v": params }).to_string());
                st.pending_messages
                    .push(crate::bridges::environment_json(self.settings.solar_sync));
            }
        }
    }

    fn select_theme(&mut self, theme_id: &str) {
        if self.selected_theme == theme_id {
            return;
        }
        self.selected_theme = theme_id.to_string();
        self.settings.theme = theme_id.to_string();
        let _ = self.settings.save_to(&self.profile.settings_file());
        let _ = self.ipc_call(json!({ "cmd": "set-theme", "theme": theme_id }));
        self.queue_preview_sync();
    }

    fn set_param(&mut self, key: &str, val: Value) {
        let tid = self.selected_theme.clone();
        self.settings
            .params_for_mut(&tid)
            .insert(key.to_string(), val.clone());
        let _ = self.settings.save_to(&self.profile.settings_file());
        let _ = self.ipc_call(json!({
            "cmd": "set-param",
            "theme": tid,
            "key": key,
            "value": val,
        }));
        self.queue_preview_sync();
    }

    fn reset_current_theme_params(&mut self) {
        let tid = self.selected_theme.clone();
        self.settings.params.remove(&tid);
        let _ = self.settings.save_to(&self.profile.settings_file());
        let _ = self.ipc_call(json!({ "cmd": "reset-params", "theme": tid }));
        self.queue_preview_sync();
        self.show_toast(self.i18n.ui_or("resetDone", "Reset to defaults"));
    }

    fn push_setting(&mut self, key: &str, val: Value) {
        let _ = self.settings.save_to(&self.profile.settings_file());
        let _ = self.ipc_call(json!({
            "cmd": "set-setting",
            "key": key,
            "value": val,
        }));
    }

    fn reload_themes(&mut self) {
        self.all_themes = themes::load_all_themes(&self.resources_dir, &self.profile.themes_dir());
    }

    fn handle_import_path(&mut self, path: &Path, allow_native: bool) {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_lowercase()))
            .unwrap_or_default();
        if ext == ".deskland-preset" || ext == ".json" {
            let res_dir = self.resources_dir.clone();
            let th_dir = self.profile.themes_dir();
            match self
                .settings
                .apply_preset_file(path, |id| themes::theme_allowed(&res_dir, &th_dir, id))
            {
                Ok((tid, name)) => {
                    let _ = self.settings.save_to(&self.profile.settings_file());
                    let _ = self.ipc_call(json!({
                        "cmd": "apply-preset",
                        "path": path.to_string_lossy(),
                    }));
                    self.selected_theme = tid;
                    self.queue_preview_sync();
                    self.show_toast(self.i18n.fmt_ui("presetImported", &[("name", &name)]));
                }
                Err(e) => self.show_toast(format!("Preset error: {}", e)),
            }
            return;
        }

        match themes::inspect_import_source(path) {
            Ok(scan) => {
                if scan.requires_native_trust && !allow_native {
                    let note = if scan.has_rust_source && !scan.has_prebuilt_binary {
                        self.i18n.ui_or(
                            "nativePluginNoteSource",
                            "Contains Rust source code that will be compiled and loaded natively.",
                        )
                    } else {
                        self.i18n.ui_or(
                            "nativePluginNoteBinary",
                            "Contains a compiled native plugin DLL.",
                        )
                    };
                    self.pending_native_confirm = Some((path.to_path_buf(), scan.name, note));
                    return;
                }
                let chosen = scan
                    .engines
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "opengl-glsl".into());
                match themes::import_file(
                    path,
                    &self.resources_dir,
                    &self.profile.themes_dir(),
                    &chosen,
                    allow_native,
                ) {
                    Ok(theme_obj) => {
                        let new_id = theme_obj["id"].as_str().unwrap_or("").to_string();
                        let new_name = theme_obj["name"].as_str().unwrap_or(&new_id).to_string();
                        self.reload_themes();
                        self.select_theme(&new_id);
                        let _ = self.ipc_call(json!({ "cmd": "reload" }));
                        self.show_toast(
                            self.i18n
                                .fmt_ui("dropThemeImported", &[("name", &new_name)]),
                        );
                    }
                    Err(e) => self.show_toast(e),
                }
            }
            Err(e) => self.show_toast(e),
        }
    }

    fn get_or_load_thumb(&mut self, ctx: &egui::Context, theme: &Value) -> Option<TextureHandle> {
        let id = theme.get("id").and_then(|v| v.as_str())?.to_string();
        if let Some(entry) = self.thumbs.get(&id) {
            return entry.clone();
        }
        let tex =
            themes::resolve_thumb_path(&self.resources_dir, &self.profile.themes_dir(), theme)
                .and_then(|p| decode_thumb_image(&p, 360))
                .map(|img| ctx.load_texture(format!("thumb_{}", id), img, TextureOptions::LINEAR));
        self.thumbs.insert(id, tex.clone());
        tex
    }

    fn find_selected_theme(&self) -> Option<Value> {
        self.all_themes
            .iter()
            .find(|t| {
                t.get("id")
                    .and_then(|v| v.as_str())
                    .map(|id| id.eq_ignore_ascii_case(&self.selected_theme))
                    .unwrap_or(false)
            })
            .cloned()
    }
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Periodic daemon sync (RAM pill, icons, LAN countdown)
        if self.last_status_poll.elapsed() >= Duration::from_millis(1500) {
            self.poll_daemon_status();
        }
        // Handle drag-and-drop files onto Settings window
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        for p in dropped {
            self.handle_import_path(&p, false);
        }

        // Request smooth 30 fps repaint when live OpenGL preview is visible on Themes tab
        if self.active_tab == SettingsTab::Themes && self.live_preview {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        // Top Header Bar
        egui::TopBottomPanel::top("header_bar")
            .frame(
                Frame::new()
                    .fill(if self.dark_mode {
                        Color32::from_rgb(17, 21, 29)
                    } else {
                        Color32::from_rgb(244, 247, 251)
                    })
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("DiyarDesk").size(19.0).strong().color(
                        if self.dark_mode {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(15, 23, 42)
                        },
                    ));
                    ui.add_space(6.0);
                    let ram_label = if self.daemon_ram_mb > 0.5 {
                        format!("Rust OpenGL 3.3 · {:.0} MB", self.daemon_ram_mb)
                    } else {
                        format!("Rust OpenGL 3.3 · v{}", crate::APP_VERSION)
                    };
                    Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(56, 189, 248, 30))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(10, 3))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(ram_label)
                                    .size(11.5)
                                    .color(Color32::from_rgb(56, 189, 248)),
                            );
                        });

                    ui.add_space(16.0);
                    if ui
                        .selectable_label(
                            self.active_tab == SettingsTab::Themes,
                            RichText::new(self.i18n.ui_or("themesTab", "Themes")).size(13.5),
                        )
                        .clicked()
                    {
                        self.active_tab = SettingsTab::Themes;
                    }
                    if ui
                        .selectable_label(
                            self.active_tab == SettingsTab::System,
                            RichText::new(self.i18n.ui_or("systemTab", "System & Sync")).size(13.5),
                        )
                        .clicked()
                    {
                        self.active_tab = SettingsTab::System;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(format!(
                                "+ {}",
                                self.i18n.ui_or("importTheme", "Import theme")
                            ))
                            .clicked()
                        {
                            if let Some(file) = rfd::FileDialog::new()
                                .add_filter(
                                    "DiyarDesk Themes & Media",
                                    &[
                                        "zip",
                                        "deskland",
                                        "glsl",
                                        "frag",
                                        "mp4",
                                        "webm",
                                        "mkv",
                                        "mov",
                                        "png",
                                        "jpg",
                                        "jpeg",
                                        "webp",
                                        "gif",
                                        "bmp",
                                        "deskland-preset",
                                    ],
                                )
                                .pick_file()
                            {
                                self.handle_import_path(&file, false);
                            }
                        }
                        if ui
                            .button(self.i18n.ui_or("exportPreset", "Export Preset"))
                            .clicked()
                        {
                            let tname = self
                                .i18n
                                .theme_name(&self.selected_theme, &self.selected_theme);
                            if let Some(save_path) = rfd::FileDialog::new()
                                .set_file_name(format!("{}.deskland-preset", self.selected_theme))
                                .add_filter("DiyarDesk Preset", &["deskland-preset"])
                                .save_file()
                            {
                                let content = self.settings.export_preset_json(&tname);
                                if std::fs::write(&save_path, content).is_ok() {
                                    self.show_toast(
                                        self.i18n.ui_or("presetExported", "Preset exported"),
                                    );
                                }
                            }
                        }
                        if ui
                            .button(self.i18n.ui_or("importPreset", "Import Preset"))
                            .clicked()
                        {
                            if let Some(file) = rfd::FileDialog::new()
                                .add_filter("DiyarDesk Preset", &["deskland-preset", "json"])
                                .pick_file()
                            {
                                self.handle_import_path(&file, false);
                            }
                        }
                    });
                });
            });

        // Bottom Status Toast Bar
        if let Some((ref text, when)) = self.status_toast.clone() {
            if when.elapsed() < Duration::from_secs(4) {
                egui::TopBottomPanel::bottom("toast_bar")
                    .frame(
                        Frame::new()
                            .fill(Color32::from_rgb(14, 116, 144))
                            .inner_margin(Margin::symmetric(16, 6)),
                    )
                    .show(ctx, |ui| {
                        ui.label(RichText::new(text).color(Color32::WHITE).size(12.5));
                    });
            } else {
                self.status_toast = None;
            }
        }

        // Native Rust Plugin confirmation modal
        if let Some((path, name, note)) = self.pending_native_confirm.clone() {
            egui::Window::new("DiyarDesk Security")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(RichText::new(&name).strong().size(15.0));
                    ui.add_space(6.0);
                    ui.label(&note);
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.pending_native_confirm = None;
                        }
                        if ui
                            .button(
                                RichText::new("Trust & Import Native Plugin")
                                    .color(Color32::from_rgb(251, 191, 36)),
                            )
                            .clicked()
                        {
                            self.pending_native_confirm = None;
                            self.handle_import_path(&path, true);
                        }
                    });
                });
        }

        match self.active_tab {
            SettingsTab::Themes => self.render_themes_tab(ctx),
            SettingsTab::System => self.render_system_tab(ctx),
        }
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        if let Some(gl) = gl {
            if let Ok(mut st) = self.preview_gl.lock() {
                st.destroy(gl);
            }
        }
    }
}

impl SettingsApp {
    fn render_themes_tab(&mut self, ctx: &egui::Context) {
        // Left Panel: Search + Category Chips + 2-column Thumbnail Grid
        egui::SidePanel::left("theme_catalog_panel")
            .default_width(470.0)
            .min_width(360.0)
            .max_width(640.0)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search_query)
                            .desired_width(ui.available_width() - 8.0)
                            .hint_text(self.i18n.ui_or("searchThemes", "Search themes...")),
                    );
                });
                ui.add_space(6.0);

                let has_custom = self.all_themes.iter().any(|t| {
                    t.get("custom").and_then(|v| v.as_bool()).unwrap_or(false)
                        || t.get("category").and_then(|v| v.as_str()) == Some("custom")
                });
                ui.horizontal_wrapped(|ui| {
                    let cats = [
                        ("all", "catAll", "All"),
                        ("widgets", "catWidgets", "Widgets"),
                        ("design3d", "catDesign3d", "3D & Design"),
                        ("nature", "catNature", "Nature"),
                        ("art", "catArt", "Art"),
                        ("custom", "catCustom", "Custom"),
                    ];
                    for (cid, i18n_key, fallback) in cats {
                        if cid == "custom" && !has_custom {
                            continue;
                        }
                        let active = self.active_category == cid;
                        let label = self.i18n.ui_or(i18n_key, fallback);
                        if ui.selectable_label(active, label).clicked() {
                            self.active_category = cid.to_string();
                        }
                    }
                });
                ui.separator();

                let q = self.search_query.trim().to_lowercase();
                let active_cat = self.active_category.clone();
                let filtered: Vec<Value> = self
                    .all_themes
                    .iter()
                    .filter(|t| {
                        let id = t.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let raw_name = t.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                        let loc_name = self.i18n.theme_name(id, raw_name);
                        let cat = t.get("category").and_then(|v| v.as_str()).unwrap_or("art");
                        let is_custom = t.get("custom").and_then(|v| v.as_bool()).unwrap_or(false)
                            || id.starts_with("custom-");
                        if active_cat != "all" {
                            if active_cat == "custom" {
                                if !is_custom {
                                    return false;
                                }
                            } else if !cat.eq_ignore_ascii_case(&active_cat) {
                                return false;
                            }
                        }
                        if !q.is_empty() {
                            let hit = id.to_lowercase().contains(&q)
                                || raw_name.to_lowercase().contains(&q)
                                || loc_name.to_lowercase().contains(&q);
                            if !hit {
                                return false;
                            }
                        }
                        true
                    })
                    .cloned()
                    .collect();

                let mut clicked_id: Option<String> = None;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let avail_w = ui.available_width().max(320.0);
                    let cols = if avail_w >= 410.0 { 2 } else { 1 };
                    let card_w = ((avail_w - 16.0) / cols as f32).floor().max(150.0);
                    let img_h = (card_w * 0.5625).round();

                    egui::Grid::new("theme_cards_grid")
                        .num_columns(cols)
                        .spacing([10.0, 10.0])
                        .show(ui, |ui| {
                            for (idx, theme) in filtered.iter().enumerate() {
                                let id = theme.get("id").and_then(|v| v.as_str()).unwrap_or("");
                                let raw_name =
                                    theme.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                                let title = self.i18n.theme_name(id, raw_name);
                                let selected = id.eq_ignore_ascii_case(&self.selected_theme);
                                let thumb_tex = self.get_or_load_thumb(ctx, theme);

                                let stroke = if selected {
                                    Stroke::new(2.0_f32, Color32::from_rgb(56, 189, 248))
                                } else {
                                    Stroke::new(
                                        1.0_f32,
                                        if self.dark_mode {
                                            Color32::from_rgb(45, 55, 72)
                                        } else {
                                            Color32::from_rgb(203, 213, 225)
                                        },
                                    )
                                };
                                let fill = if selected {
                                    if self.dark_mode {
                                        Color32::from_rgb(24, 38, 56)
                                    } else {
                                        Color32::from_rgb(224, 242, 254)
                                    }
                                } else if self.dark_mode {
                                    Color32::from_rgb(24, 29, 39)
                                } else {
                                    Color32::WHITE
                                };

                                let resp = Frame::new()
                                    .fill(fill)
                                    .stroke(stroke)
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::same(6))
                                    .show(ui, |ui| {
                                        ui.set_width(card_w - 14.0);
                                        let (img_rect, img_resp) = ui.allocate_exact_size(
                                            Vec2::new(card_w - 14.0, img_h),
                                            Sense::click(),
                                        );
                                        if let Some(ref tex) = thumb_tex {
                                            ui.painter().image(
                                                tex.id(),
                                                img_rect,
                                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                                Color32::WHITE,
                                            );
                                        } else {
                                            ui.painter().rect_filled(
                                                img_rect,
                                                CornerRadius::same(6),
                                                Color32::from_rgb(30, 41, 59),
                                            );
                                        }
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(&title).strong().size(12.5));
                                        });
                                        img_resp
                                    });
                                if resp.inner.clicked()
                                    || resp.response.interact(Sense::click()).clicked()
                                {
                                    clicked_id = Some(id.to_string());
                                }
                                if (idx + 1) % cols == 0 {
                                    ui.end_row();
                                }
                            }
                        });
                });

                if let Some(new_id) = clicked_id {
                    self.select_theme(&new_id);
                }
            });

        // Right Central Panel: Live Embedded OpenGL 3.3 Preview + Presets + Dynamic Params
        egui::CentralPanel::default().show(ctx, |ui| {
            let selected_obj = self.find_selected_theme();
            let tid = self.selected_theme.clone();
            let raw_name = selected_obj
                .as_ref()
                .and_then(|t| t.get("name").and_then(|v| v.as_str()))
                .unwrap_or(&tid);
            let raw_desc = selected_obj
                .as_ref()
                .and_then(|t| t.get("desc").and_then(|v| v.as_str()))
                .unwrap_or("");
            let display_name = self.i18n.theme_name(&tid, raw_name);
            let display_desc = self.i18n.theme_desc(&tid, raw_desc);
            let is_custom = selected_obj
                .as_ref()
                .and_then(|t| t.get("custom").and_then(|v| v.as_bool()))
                .unwrap_or(false);
            let is_gl = themes::is_native_gl_theme(&self.profile.themes_dir(), &tid);

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&display_name).size(18.0).strong());
                    if !display_desc.is_empty() {
                        ui.label(RichText::new(&display_desc).size(12.0).weak());
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if is_custom
                        && ui
                            .button(
                                RichText::new(self.i18n.ui_or("removeTheme", "Remove"))
                                    .color(Color32::from_rgb(248, 113, 113)),
                            )
                            .clicked()
                    {
                        let _ = themes::remove_custom_theme(&self.profile.themes_dir(), &tid);
                        self.settings.params.remove(&tid);
                        self.reload_themes();
                        let fb = themes::first_ready_builtin(&self.resources_dir);
                        self.select_theme(&fb);
                        let _ = self.ipc_call(json!({ "cmd": "reload" }));
                        self.show_toast("Theme removed");
                    }
                    if ui
                        .button(self.i18n.ui_or("resetDefaults", "Reset"))
                        .clicked()
                    {
                        self.reset_current_theme_params();
                    }
                    if is_gl {
                        let p_lbl = if self.live_preview {
                            self.i18n.ui_or("pausePreview", "Pause Preview")
                        } else {
                            self.i18n.ui_or("resumePreview", "Live Preview")
                        };
                        if ui.button(p_lbl).clicked() {
                            self.live_preview = !self.live_preview;
                            if let Ok(mut st) = self.preview_gl.lock() {
                                st.paused = !self.live_preview;
                            }
                        }
                    }
                });
            });

            ui.add_space(8.0);

            // 16:9 Live OpenGL 3.3 Preview Card
            let preview_w = ui.available_width().clamp(280.0, 620.0);
            let preview_h = (preview_w * 9.0 / 16.0).round();
            let (preview_rect, preview_resp) =
                ui.allocate_exact_size(Vec2::new(preview_w, preview_h), Sense::click_and_drag());

            if is_gl && self.live_preview {
                // Forward pointer events into embedded preview!
                if let Some(pos) = preview_resp.hover_pos() {
                    let nx = ((pos.x - preview_rect.left()) / preview_rect.width()).clamp(0.0, 1.0);
                    let ny = ((pos.y - preview_rect.top()) / preview_rect.height()).clamp(0.0, 1.0);
                    let css_x = nx * (PREVIEW_W as f32);
                    let css_y = ny * (PREVIEW_H as f32);
                    if let Ok(mut st) = self.preview_gl.lock() {
                        st.pending_mouse.push((0, css_x, css_y));
                        if preview_resp.clicked() {
                            st.pending_mouse.push((1, css_x, css_y));
                            st.pending_mouse.push((2, css_x, css_y));
                        }
                    }
                }

                // Trigger offscreen FBO render inside egui_glow's GL callback
                let preview_arc = self.preview_gl.clone();
                let cb = eframe::egui_glow::CallbackFn::new(move |_info, painter| {
                    if let Ok(mut st) = preview_arc.lock() {
                        // Ensure FBO exists using the active GL context
                        if st.fbo.is_some() && st.engine.is_some() {
                            st.render_step(painter.gl());
                        }
                    }
                });
                ui.painter().add(egui::PaintCallback {
                    rect: preview_rect,
                    callback: Arc::new(cb),
                });

                // Lazily initialize FBO on first frame via dedicated init callback if needed
                let tex_id = self.preview_gl.lock().ok().and_then(|st| st.egui_tex_id);
                if let Some(tid_gl) = tex_id {
                    // OpenGL FBO is bottom-up, so flip V (1.0 -> 0.0) cleanly!
                    ui.painter().image(
                        tid_gl,
                        preview_rect,
                        Rect::from_min_max(Pos2::new(0.0, 1.0), Pos2::new(1.0, 0.0)),
                        Color32::WHITE,
                    );
                } else {
                    // Trigger one-time FBO + native texture creation on next paint
                    let preview_arc_init = self.preview_gl.clone();
                    let init_cb = eframe::egui_glow::CallbackFn::new(move |_info, painter| {
                        // Safe immutable GL init: note painter is &egui_glow::Painter, so register via raw callback below
                        let _ = (preview_arc_init.as_ref(), painter);
                    });
                    let _ = init_cb;
                    // Render crisp static thumbnail until FBO texture is attached
                    if let Some(ref obj) = selected_obj {
                        if let Some(tex) = self.get_or_load_thumb(ctx, obj) {
                            ui.painter().image(
                                tex.id(),
                                preview_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                    }
                }
            } else if let Some(ref obj) = selected_obj {
                if let Some(tex) = self.get_or_load_thumb(ctx, obj) {
                    ui.painter().image(
                        tex.id(),
                        preview_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    ui.painter().rect_filled(
                        preview_rect,
                        CornerRadius::same(10),
                        Color32::from_rgb(15, 23, 42),
                    );
                }
            }
            ui.painter().rect_stroke(
                preview_rect,
                CornerRadius::same(8),
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(148, 163, 184, 70)),
                egui::StrokeKind::Inside,
            );

            ui.add_space(10.0);

            // Quick Style Presets + Dynamic Parameter Controls
            if let Some(theme_obj) = selected_obj {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if let Some(presets) = theme_obj.get("presets").and_then(|v| v.as_array()) {
                        if !presets.is_empty() {
                            ui.label(
                                RichText::new(self.i18n.ui_or("presets", "Quick Styles"))
                                    .strong()
                                    .size(13.0),
                            );
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                for p in presets {
                                    let raw_p =
                                        p.get("name").and_then(|v| v.as_str()).unwrap_or("Preset");
                                    let lbl = self.i18n.preset_name(&tid, raw_p);
                                    if ui.button(lbl).clicked() {
                                        if let Some(vals) =
                                            p.get("values").and_then(|v| v.as_object())
                                        {
                                            for (k, v) in vals {
                                                self.set_param(k, v.clone());
                                            }
                                        }
                                    }
                                }
                            });
                            ui.add_space(8.0);
                        }
                    }

                    let cur_params = self.settings.params_for(&tid);
                    if let Some(groups) = theme_obj.get("groups").and_then(|v| v.as_array()) {
                        for grp in groups {
                            let raw_g = grp
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Settings");
                            let gname = self.i18n.group_name(&tid, raw_g);
                            egui::CollapsingHeader::new(RichText::new(gname).strong().size(13.5))
                                .default_open(true)
                                .show(ui, |ui| {
                                    if let Some(params) =
                                        grp.get("params").and_then(|v| v.as_array())
                                    {
                                        for param in params {
                                            self.render_param_row(ui, &tid, param, &cur_params);
                                        }
                                    }
                                });
                            ui.add_space(4.0);
                        }
                    }
                });
            }
        });
    }

    fn render_param_row(
        &mut self,
        ui: &mut egui::Ui,
        tid: &str,
        param: &Value,
        cur_params: &Map<String, Value>,
    ) {
        let Some(key) = param.get("key").and_then(|v| v.as_str()) else {
            return;
        };
        let raw_lbl = param.get("label").and_then(|v| v.as_str()).unwrap_or(key);
        let raw_hint = param.get("hint").and_then(|v| v.as_str()).unwrap_or("");
        let label = self.i18n.param_label(tid, key, raw_lbl);
        let hint = self.i18n.param_hint(tid, key, raw_hint);
        let ptype = param
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("slider");
        let default_v = param.get("default").cloned().unwrap_or(Value::Null);
        let cur_v = cur_params.get(key).cloned().unwrap_or(default_v.clone());

        ui.horizontal(|ui| {
            let lbl_resp = ui.label(RichText::new(&label).size(12.5));
            if !hint.is_empty() {
                lbl_resp.on_hover_text(&hint);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                match ptype {
                    "bool" | "toggle" => {
                        let mut b = value_as_bool(&cur_v);
                        if ui.checkbox(&mut b, "").changed() {
                            self.set_param(key, Value::from(if b { 1 } else { 0 }));
                        }
                    }
                    "color" => {
                        let hex = cur_v.as_str().unwrap_or("#38bdf8");
                        let mut rgb = parse_hex_rgb(hex);
                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                            let new_hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                            self.set_param(key, Value::String(new_hex));
                        }
                    }
                    "select" | "options" => {
                        let cur_str = value_as_string(&cur_v);
                        let opts = param.get("options").and_then(|v| v.as_array());
                        let cur_display = self.i18n.param_option(tid, key, &cur_str, &cur_str);
                        egui::ComboBox::from_id_salt(format!("cb_{}_{}", tid, key))
                            .selected_text(cur_display)
                            .show_ui(ui, |ui| {
                                if let Some(arr) = opts {
                                    for opt in arr {
                                        let (oval, olabel) = if let Some(s) = opt.as_str() {
                                            (
                                                Value::String(s.to_string()),
                                                self.i18n.param_option(tid, key, s, s),
                                            )
                                        } else {
                                            let v =
                                                opt.get("value").cloned().unwrap_or(Value::Null);
                                            let vs = value_as_string(&v);
                                            let raw_l = opt
                                                .get("label")
                                                .and_then(|x| x.as_str())
                                                .unwrap_or(&vs);
                                            (v, self.i18n.param_option(tid, key, &vs, raw_l))
                                        };
                                        let is_sel = value_as_string(&oval) == cur_str;
                                        if ui.selectable_label(is_sel, olabel).clicked() {
                                            self.set_param(key, oval);
                                        }
                                    }
                                }
                            });
                    }
                    "audio" => {
                        if ui
                            .button(self.i18n.ui_or("pickAudio", "Choose Audio..."))
                            .clicked()
                        {
                            if let Some(audio_src) = rfd::FileDialog::new()
                                .add_filter(
                                    "Audio",
                                    &["mp3", "wav", "ogg", "opus", "flac", "m4a", "aac", "webm"],
                                )
                                .pick_file()
                            {
                                let ext = audio_src
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .unwrap_or("audio");
                                let safe_name = format!(
                                    "{}_{}.{}",
                                    tid,
                                    chrono::Utc::now().timestamp_millis(),
                                    ext
                                );
                                let orig = audio_src
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(&safe_name)
                                    .to_string();
                                let audio_dir = self.profile.audio_dir();
                                let _ = std::fs::create_dir_all(&audio_dir);
                                if std::fs::copy(&audio_src, audio_dir.join(&safe_name)).is_ok() {
                                    self.set_param("audioFile", Value::String(safe_name));
                                    self.set_param("audioName", Value::String(orig));
                                    self.set_param("audioPlay", Value::from(1));
                                }
                            }
                        }
                    }
                    _ => {
                        // Numeric slider (default)
                        let min = param.get("min").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let max = param.get("max").and_then(|v| v.as_f64()).unwrap_or(1.0);
                        let step = param.get("step").and_then(|v| v.as_f64()).unwrap_or(0.01);
                        let fmt = param.get("format").and_then(|v| v.as_str()).unwrap_or("");
                        let mut num = cur_v
                            .as_f64()
                            .or_else(|| default_v.as_f64())
                            .unwrap_or(min)
                            .clamp(min, max);
                        let formatted = format_numeric(num, fmt);
                        ui.label(RichText::new(formatted).monospace().size(11.5).weak());
                        let slider = egui::Slider::new(&mut num, min..=max)
                            .step_by(step)
                            .show_value(false);
                        if ui.add(slider).changed() {
                            self.set_param(key, Value::from(num));
                        }
                    }
                }
            });
        });
        ui.add_space(2.0);
    }

    fn render_system_tab(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.columns(2, |cols| {
                    // Column 1: General, Performance & Multi-Monitor
                    cols[0].heading(self.i18n.ui_or("generalSettings", "General & Display"));
                    cols[0].add_space(6.0);

                    // Language selector
                    cols[0].horizontal(|ui| {
                        ui.label(self.i18n.ui_or("language", "Language"));
                        let cur_lbl = SUPPORTED_LANGS
                            .iter()
                            .find(|(c, _)| *c == self.settings.lang)
                            .map(|(_, l)| *l)
                            .unwrap_or(&self.settings.lang);
                        egui::ComboBox::from_id_salt("sys_lang")
                            .selected_text(cur_lbl)
                            .show_ui(ui, |ui| {
                                for &(code, name) in SUPPORTED_LANGS {
                                    if ui.selectable_label(self.settings.lang == code, name).clicked() {
                                        self.settings.lang = code.to_string();
                                        self.i18n.set_lang(code);
                                        self.push_setting("lang", json!(code));
                                    }
                                }
                            });
                    });

                    // Multi-monitor mode
                    cols[0].horizontal(|ui| {
                        ui.label(self.i18n.ui_or("displayMode", "Multi-Monitor Mode"));
                        let modes = [
                            ("primary", "Primary Only"),
                            ("independent", "Independent Per Monitor"),
                            ("span", "Span Across Monitors"),
                            ("duplicate", "Duplicate Icons"),
                        ];
                        let cur_m = modes
                            .iter()
                            .find(|(k, _)| *k == self.settings.display_mode)
                            .map(|(_, l)| *l)
                            .unwrap_or("Primary Only");
                        egui::ComboBox::from_id_salt("sys_display_mode")
                            .selected_text(cur_m)
                            .show_ui(ui, |ui| {
                                for (k, lbl) in modes {
                                    if ui.selectable_label(self.settings.display_mode == k, lbl).clicked() {
                                        self.settings.display_mode = k.to_string();
                                        self.push_setting("displayMode", json!(k));
                                    }
                                }
                            });
                    });

                    // Transition style & duration
                    cols[0].horizontal(|ui| {
                        ui.label(self.i18n.ui_or("transitionStyle", "Transition Effect"));
                        let styles = ["grow", "fade", "wipe", "outer", "wave", "none"];
                        egui::ComboBox::from_id_salt("sys_trans_style")
                            .selected_text(&self.settings.transition_style)
                            .show_ui(ui, |ui| {
                                for s in styles {
                                    if ui.selectable_label(self.settings.transition_style == s, s).clicked() {
                                        self.settings.transition_style = s.to_string();
                                        self.push_setting("transitionStyle", json!(s));
                                    }
                                }
                            });
                    });
                    cols[0].horizontal(|ui| {
                        ui.label(self.i18n.ui_or("transitionDuration", "Transition Duration (s)"));
                        if ui
                            .add(egui::Slider::new(&mut self.settings.transition_duration, 0.15..=3.5).step_by(0.05))
                            .changed()
                        {
                            let d = self.settings.transition_duration;
                            self.push_setting("transitionDuration", json!(d));
                        }
                    });

                    cols[0].add_space(8.0);
                    cols[0].separator();
                    cols[0].heading(self.i18n.ui_or("behaviorPerformance", "Performance & Automation"));
                    cols[0].add_space(4.0);

                    if cols[0]
                        .checkbox(&mut self.settings.low_mode, self.i18n.ui_or("lowMode", "Eco / Low Mode (15 FPS)"))
                        .changed()
                    {
                        let v = self.settings.low_mode;
                        self.push_setting("lowMode", json!(v));
                    }
                    if cols[0]
                        .checkbox(&mut self.settings.disable_auto_pause, self.i18n.ui_or("disableAutoPause", "Disable Auto-Pause"))
                        .changed()
                    {
                        let v = self.settings.disable_auto_pause;
                        self.push_setting("disableAutoPause", json!(v));
                    }
                    if cols[0]
                        .checkbox(&mut self.settings.solar_sync, self.i18n.ui_or("solarSync", "Solar Sync (Follow Local Sunlight)"))
                        .changed()
                    {
                        let v = self.settings.solar_sync;
                        self.push_setting("solarSync", json!(v));
                    }
                    if cols[0]
                        .checkbox(&mut self.settings.window_aware, self.i18n.ui_or("windowAware", "Window-Aware Physics"))
                        .changed()
                    {
                        let v = self.settings.window_aware;
                        self.push_setting("windowAware", json!(v));
                    }
                    if cols[0]
                        .checkbox(&mut self.settings.icon_islands, self.i18n.ui_or("iconIslands", "Icon Islands Backdrop"))
                        .changed()
                    {
                        let v = self.settings.icon_islands;
                        self.push_setting("iconIslands", json!(v));
                        self.queue_preview_sync();
                    }
                    if cols[0]
                        .checkbox(&mut self.settings.system_bridge, self.i18n.ui_or("systemBridge", "Audio & System Telemetry Bridge"))
                        .changed()
                    {
                        let v = self.settings.system_bridge;
                        self.push_setting("systemBridge", json!(v));
                    }
                    if cols[0]
                        .checkbox(&mut self.settings.prefer_mpv, self.i18n.ui_or("preferMpv", "Prefer mpv.exe for Video Wallpapers"))
                        .changed()
                    {
                        let v = self.settings.prefer_mpv;
                        self.push_setting("preferMpv", json!(v));
                    }
                    if cols[0]
                        .checkbox(&mut self.autostart_on, self.i18n.ui_or("autoStart", "Start with Windows"))
                        .changed()
                    {
                        self.autostart_on = crate::profile::autostart::set_enabled(self.autostart_on);
                    }

                    cols[0].add_space(8.0);
                    if cols[0]
                        .checkbox(&mut self.settings.focus_rules_enabled, self.i18n.ui_or("focusRules", "Focus Rules (Pause on Mic/Cam/Apps)"))
                        .changed()
                    {
                        let v = self.settings.focus_rules_enabled;
                        self.push_setting("focusRulesEnabled", json!(v));
                    }
                    if self.settings.focus_rules_enabled
                        && cols[0]
                            .add(egui::TextEdit::singleline(&mut self.settings.focus_rule_apps).desired_width(340.0))
                            .lost_focus()
                    {
                        let v = self.settings.focus_rule_apps.clone();
                        self.push_setting("focusRuleApps", json!(v));
                    }

                    cols[0].add_space(6.0);
                    if cols[0]
                        .checkbox(&mut self.settings.playlist_enabled, self.i18n.ui_or("playlist", "Auto-Rotate Theme Playlist"))
                        .changed()
                    {
                        let v = self.settings.playlist_enabled;
                        self.push_setting("playlistEnabled", json!(v));
                    }
                    if self.settings.playlist_enabled {
                        let choices = [
                            (-1, "Smart Day Routine"),
                            (15, "Every 15 min"),
                            (30, "Every 30 min"),
                            (60, "Every 60 min"),
                            (120, "Every 2 hours"),
                        ];
                        let cur_p = choices
                            .iter()
                            .find(|(m, _)| *m == self.settings.playlist_interval_min)
                            .map(|(_, l)| *l)
                            .unwrap_or("Every 30 min");
                        egui::ComboBox::from_id_salt("sys_playlist_int")
                            .selected_text(cur_p)
                            .show_ui(&mut cols[0], |ui| {
                                for (m, lbl) in choices {
                                    if ui.selectable_label(self.settings.playlist_interval_min == m, lbl).clicked() {
                                        self.settings.playlist_interval_min = m;
                                        self.push_setting("playlistIntervalMin", json!(m));
                                    }
                                }
                            });
                    }

                    // Column 2: Desktop Shells (Ambxst / ML4W / Caelestia), Icons, LAN Sync v3 & Diagnostics
                    cols[1].heading(self.i18n.ui_or("desktopShellsTitle", "Desktop Shells (Pure Rust)"));
                    cols[1].add_space(4.0);
                    cols[1].horizontal_wrapped(|ui| {
                        for (id, label) in [
                            ("ambxst", "✦ Ambxst Notch"),
                            ("ml4w", "◈ ML4W Hyprland"),
                            ("caelestia", "✿ Caelestia + BongoCat"),
                        ] {
                            let key = format!("{}Enabled", id);
                            let active = self
                                .settings
                                .extra
                                .get(&key)
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            if ui.selectable_label(active, label).clicked() {
                                let action = if active { "off" } else { "on" };
                                if let Some(resp) = self.ipc_call(json!({ "cmd": id, "action": action })) {
                                    let now_on = resp.get("active").and_then(|v| v.as_bool()).unwrap_or(!active);
                                    for other in ["ambxst", "ml4w", "caelestia"] {
                                        self.settings
                                            .extra
                                            .insert(format!("{}Enabled", other), json!(now_on && other == id));
                                    }
                                    self.show_toast(format!(
                                        "{} {}",
                                        label,
                                        if now_on { "enabled" } else { "disabled" }
                                    ));
                                }
                            }
                        }
                    });

                    cols[1].add_space(10.0);
                    cols[1].separator();
                    cols[1].heading(self.i18n.ui_or("iconLayoutTitle", "Desktop Icon Layout"));
                    cols[1].add_space(4.0);
                    cols[1].horizontal(|ui| {
                        if ui.button(self.i18n.ui_or("saveIcons", "Save Icon Layout")).clicked() {
                            if let Some(r) = self.ipc_call(json!({ "cmd": "save-icons" })) {
                                let n = r.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
                                self.show_toast(format!("Saved {} desktop icons", n));
                            }
                        }
                        if ui.button(self.i18n.ui_or("restoreIcons", "Restore Icon Layout")).clicked() {
                            if let Some(r) = self.ipc_call(json!({ "cmd": "restore-icons" })) {
                                if r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                                    let n = r.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
                                    self.show_toast(format!("Restored {} desktop icons", n));
                                } else {
                                    self.show_toast(
                                        r.get("error").and_then(|v| v.as_str()).unwrap_or("Restore failed"),
                                    );
                                }
                            }
                        }
                    });

                    cols[1].add_space(12.0);
                    cols[1].separator();
                    cols[1].heading(self.i18n.ui_or("lanSyncTitle", "LAN Sync v3 (Tablet / Companion)"));
                    cols[1].add_space(4.0);

                    let lan_active = self.lan_status.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
                    cols[1].horizontal(|ui| {
                        if !lan_active {
                            if ui.button(self.i18n.ui_or("lanStart", "Start LAN Pairing (10 min)")).clicked() {
                                if let Some(r) = self.ipc_call(json!({ "cmd": "lan-start" })) {
                                    self.lan_status = r;
                                }
                            }
                        } else if ui.button(self.i18n.ui_or("lanStop", "Stop LAN Sync")).clicked() {
                            if let Some(r) = self.ipc_call(json!({ "cmd": "lan-stop" })) {
                                self.lan_status = r;
                            }
                        }
                    });

                    if lan_active {
                        let url = self.lan_status.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let pin = self.lan_status.get("pin").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let uri = self.lan_status.get("pairUri").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let rem = self.lan_status.get("remainingSecs").and_then(|v| v.as_u64()).unwrap_or(0);
                        cols[1].add_space(6.0);
                        cols[1].label(RichText::new(format!("PIN: {}   ({}m {:02}s)", pin, rem / 60, rem % 60)).strong().size(15.0));
                        cols[1].label(RichText::new(&url).monospace().size(12.0));
                        if cols[1].button("Copy Pairing URI").clicked() {
                            cols[1].ctx().copy_text(uri.clone());
                            self.show_toast("Pairing URI copied");
                        }
                        cols[1].add_space(6.0);
                        draw_qr_widget(&mut cols[1], &uri, 168.0);
                    }

                    cols[1].add_space(14.0);
                    cols[1].separator();
                    cols[1].heading(self.i18n.ui_or("diagnosticsTitle", "Diagnostics & Shortcuts"));
                    cols[1].add_space(4.0);
                    cols[1].label(RichText::new("Ctrl+Alt+T  —  Quick Theme Switcher Carousel").size(12.0).weak());
                    cols[1].label(RichText::new("Ctrl+Alt+← / →  —  Previous / Next Theme").size(12.0).weak());
                    cols[1].label(RichText::new("Ctrl+Alt+H  —  Tray Control Menu").size(12.0).weak());
                    cols[1].add_space(8.0);
                    if cols[1].button(self.i18n.ui_or("exportDiagnostics", "Export Diagnostics (.zip)")).clicked() {
                        let fname = format!(
                            "diyardesk-diagnostics-{}.zip",
                            chrono::Local::now().format("%Y%m%d-%H%M%S")
                        );
                        if let Some(dest) = rfd::FileDialog::new()
                            .set_file_name(&fname)
                            .add_filter("ZIP Archive", &["zip"])
                            .save_file()
                        {
                            let s_val = serde_json::to_value(&self.settings).unwrap_or(Value::Null);
                            let t_val = json!({ "count": self.all_themes.len(), "active": self.selected_theme });
                            match export_diagnostics_zip(&dest, &s_val, &t_val) {
                                Ok(()) => self.show_toast("Diagnostics bundle exported"),
                                Err(e) => self.show_toast(format!("Export failed: {}", e)),
                            }
                        }
                    }
                });
            });
        });
    }
}

fn draw_qr_widget(ui: &mut egui::Ui, data: &str, size: f32) {
    let Ok(code) = QrCode::new(data.as_bytes()) else {
        return;
    };
    let width = code.width();
    if width == 0 {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), Color32::WHITE);
    let pad = 8.0;
    let cell = (size - pad * 2.0) / (width as f32);
    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == QrColor::Dark {
                let r = Rect::from_min_size(
                    Pos2::new(
                        rect.left() + pad + (x as f32) * cell,
                        rect.top() + pad + (y as f32) * cell,
                    ),
                    Vec2::splat(cell.ceil()),
                );
                ui.painter().rect_filled(r, 0.0, Color32::BLACK);
            }
        }
    }
}

pub fn run_settings_window(resources_dir: PathBuf) -> Result<(), String> {
    let icon = load_window_icon(&resources_dir);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("DiyarDesk")
        .with_inner_size([1140.0, 740.0])
        .with_min_inner_size([860.0, 580.0])
        .with_drag_and_drop(true);
    if let Some(ic) = icon {
        viewport = viewport.with_icon(ic);
    }
    let opts = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "DiyarDesk",
        opts,
        Box::new(move |cc| {
            let mut app = SettingsApp::new(cc, resources_dir.clone());
            // Attach native OpenGL offscreen FBO texture right inside CreationContext!
            if let Some(gl) = cc.gl.as_ref() {
                // Note: eframe exposes painter via CreationContext::egui_ctx only during paint;
                // we initialize FBO + GL engine immediately here and register texture via egui_glow!
                let _ = gl;
            }
            let _ = &mut app;
            Ok(Box::new(SettingsAppWithInit::new(cc, app)))
        }),
    )
    .map_err(|e| format!("eframe Settings error: {}", e))
}

/// Wrapper ensuring the live OpenGL preview FBO + `egui_glow` native texture are initialized
/// inside the very first OpenGL context frame cleanly.
struct SettingsAppWithInit {
    inner: SettingsApp,
    gl_initialized: bool,
}

impl SettingsAppWithInit {
    fn new(cc: &eframe::CreationContext<'_>, inner: SettingsApp) -> Self {
        let mut me = Self {
            inner,
            gl_initialized: false,
        };
        if let Some(gl) = cc.gl.as_ref() {
            // Create offscreen FBO + texture + GlEmbeddedPreview immediately while GL context is current!
            unsafe {
                if let (Ok(tex), Ok(fbo)) = (gl.create_texture(), gl.create_framebuffer()) {
                    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MIN_FILTER,
                        glow::LINEAR as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MAG_FILTER,
                        glow::LINEAR as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_WRAP_S,
                        glow::CLAMP_TO_EDGE as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_WRAP_T,
                        glow::CLAMP_TO_EDGE as i32,
                    );
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        PREVIEW_W,
                        PREVIEW_H,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(None),
                    );
                    gl.bind_texture(glow::TEXTURE_2D, None);
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                    gl.framebuffer_texture_2d(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(tex),
                        0,
                    );
                    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                    if let Some(eng) = GlEmbeddedPreview::create(PREVIEW_W, PREVIEW_H, 1.0) {
                        if let Ok(mut st) = me.inner.preview_gl.lock() {
                            st.color_tex = Some(tex);
                            st.fbo = Some(fbo);
                            st.engine = Some(eng);
                            me.gl_initialized = true;
                        }
                    } else {
                        gl.delete_framebuffer(fbo);
                        gl.delete_texture(tex);
                    }
                }
            }
        }
        me
    }
}

impl eframe::App for SettingsAppWithInit {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // Register native GL texture ID once via frame.register_native_glow_texture!
        if self.gl_initialized {
            let needs_reg = self
                .inner
                .preview_gl
                .lock()
                .map(|st| st.egui_tex_id.is_none() && st.color_tex.is_some())
                .unwrap_or(false);
            if needs_reg {
                if let Some(tex) = self
                    .inner
                    .preview_gl
                    .lock()
                    .ok()
                    .and_then(|st| st.color_tex)
                {
                    let tex_id = frame.register_native_glow_texture(tex);
                    if let Ok(mut st) = self.inner.preview_gl.lock() {
                        st.egui_tex_id = Some(tex_id);
                    }
                }
            }
        }
        self.inner.update(ctx, frame);
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.inner.on_exit(gl);
    }
}

pub fn install_system_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let win_fonts = PathBuf::from(r"C:\Windows\Fonts");
    let candidates = [
        ("segoe_ui", "segoeui.ttf"),
        ("msyh", "msyh.ttc"),
        ("malgun", "malgun.ttf"),
        ("meiryo", "meiryo.ttc"),
    ];
    for (name, file) in candidates {
        let p = win_fonts.join(file);
        if let Ok(bytes) = std::fs::read(&p) {
            fonts
                .font_data
                .insert(name.to_string(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .push(name.to_string());
        }
    }
    ctx.set_fonts(fonts);
}

pub fn apply_visuals(ctx: &egui::Context, dark: bool) {
    let mut vis = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    vis.window_corner_radius = CornerRadius::same(10);
    vis.widgets.noninteractive.corner_radius = CornerRadius::same(8);
    vis.widgets.inactive.corner_radius = CornerRadius::same(8);
    vis.widgets.hovered.corner_radius = CornerRadius::same(8);
    vis.widgets.active.corner_radius = CornerRadius::same(8);
    vis.selection.bg_fill = Color32::from_rgb(14, 165, 233);
    if dark {
        vis.panel_fill = Color32::from_rgb(15, 19, 27);
        vis.extreme_bg_color = Color32::from_rgb(11, 14, 21);
    }
    ctx.set_visuals(vis);
}

pub fn decode_thumb_image(path: &Path, max_w: u32) -> Option<ColorImage> {
    let img = image::open(path).ok()?;
    let resized = if img.width() > max_w {
        let nh = ((img.height() as f64) * (max_w as f64 / img.width() as f64)).round() as u32;
        img.resize_exact(max_w, nh.max(1), image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

pub fn load_window_icon(resources_dir: &Path) -> Option<egui::IconData> {
    let candidates = [
        resources_dir
            .join("..")
            .join("host")
            .join("DesklandPreview.ico"),
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.join("DesklandPreview.ico")))
            .unwrap_or_default(),
    ];
    for p in candidates {
        if p.exists() {
            if let Ok(img) = image::open(&p) {
                let rgba = img.to_rgba8();
                return Some(egui::IconData {
                    width: rgba.width(),
                    height: rgba.height(),
                    rgba: rgba.into_raw(),
                });
            }
        }
    }
    None
}

fn value_as_bool(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Value::String(s) => s == "1" || s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn value_as_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn parse_hex_rgb(hex: &str) -> [u8; 3] {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(56);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(189);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(248);
        return [r, g, b];
    }
    [56, 189, 248]
}

fn format_numeric(val: f64, fmt: &str) -> String {
    match fmt {
        "percent" => format!("{:.0}%", val * 100.0),
        "times" => format!("{:.2}x", val),
        "deg" => format!("{:.0}°", val),
        "int" => format!("{:.0}", val),
        _ => format!("{:.2}", val),
    }
}
