use crate::bridges::is_windows_dark_mode;
use crate::gl_host::GlEmbeddedPreview;
use crate::i18n::{resolve_lang, I18n, SUPPORTED_LANGS};
use crate::ipc::send_ipc_request;
use crate::profile::{export_diagnostics_zip, InstallProfile};
use crate::settings::Settings;
use crate::themes;

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame,
    Margin, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Vec2,
};
use eframe::glow::{self, HasContext};
use qrcode::{Color as QrColor, QrCode};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod shell_cards;
use shell_cards::SHELLS;

/// Initial offscreen preview size; the FBO is resized to the on-screen physical size later.
const PREVIEW_W: i32 = 640;
const PREVIEW_H: i32 = 360;
/// Upper bound for the preview FBO width (physical pixels) to cap GPU memory.
const PREVIEW_MAX_W: i32 = 1600;
/// Debounce for writing `settings.json` while a slider is dragged.
const SETTINGS_SAVE_DEBOUNCE: Duration = Duration::from_millis(450);
const STATUS_POLL_INTERVAL: Duration = Duration::from_millis(1500);

/// One card in the Themes catalog grid: a theme (index into `catalog`) or a desktop shell
/// (index into `SHELLS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardRef {
    Theme(usize),
    Shell(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Themes,
    System,
}

/// Primary-monitor geometry and desktop icon rects (monitor-relative physical pixels) reported
/// by the daemon, so the preview can render a faithful miniature of the real desktop.
#[derive(Clone, Debug, PartialEq)]
struct PreviewMonitor {
    w: f32,
    h: f32,
    dpi: f32,
    vis: bool,
    rects: Vec<[i32; 4]>,
}

impl PreviewMonitor {
    fn from_json(v: &Value) -> Option<Self> {
        let w = v.get("w")?.as_f64()? as f32;
        let h = v.get("h")?.as_f64()? as f32;
        if w < 64.0 || h < 64.0 {
            return None;
        }
        let dpi = v.get("dpi").and_then(|d| d.as_f64()).unwrap_or(1.0) as f32;
        let vis = v.get("vis").and_then(|d| d.as_bool()).unwrap_or(true);
        let rects = v
            .get("r")
            .and_then(|r| r.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|r| {
                        let a = r.as_array()?;
                        if a.len() < 4 {
                            return None;
                        }
                        Some([
                            a[0].as_i64()? as i32,
                            a[1].as_i64()? as i32,
                            a[2].as_i64()? as i32,
                            a[3].as_i64()? as i32,
                        ])
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            w,
            h,
            dpi: dpi.max(0.5),
            vis,
            rects,
        })
    }

    fn aspect(&self) -> f32 {
        (self.w / self.h).clamp(0.8, 4.0)
    }
}

/// DPI scale for a preview `fbo_w` pixels wide so theme elements keep the same proportions
/// relative to the icons as on the real monitor (engine limits: dpi >= 0.5, css width >= 320).
fn preview_dpi(fbo_w: i32, mon: Option<&PreviewMonitor>) -> f32 {
    let w = fbo_w.max(64) as f32;
    let (mw, md) = mon.map(|m| (m.w, m.dpi)).unwrap_or((1920.0, 1.0));
    let max_dpi = (w / 320.0).max(0.5);
    (md * w / mw.max(64.0)).clamp(0.5, max_dpi)
}

/// Builds the engine `icons` message for an FBO of `w x h` pixels.
fn preview_icons_message(w: i32, h: i32, mon: &PreviewMonitor) -> String {
    let sx = w as f32 / mon.w;
    let sy = h as f32 / mon.h;
    let r: Vec<[i32; 4]> = mon
        .rects
        .iter()
        .map(|r| {
            [
                (r[0] as f32 * sx).round() as i32,
                (r[1] as f32 * sy).round() as i32,
                (r[2] as f32 * sx).round() as i32,
                (r[3] as f32 * sy).round() as i32,
            ]
        })
        .collect();
    json!({ "t": "icons", "vis": mon.vis, "r": r }).to_string()
}

/// Shared offscreen OpenGL FBO + embedded `diyardesk_gl` renderer owned inside `egui_glow`.
struct LivePreviewGlState {
    engine: Option<GlEmbeddedPreview>,
    fbo: Option<glow::NativeFramebuffer>,
    color_tex: Option<glow::NativeTexture>,
    egui_tex_id: Option<egui::TextureId>,
    /// Currently allocated texture size (physical pixels).
    tex_size: (i32, i32),
    /// Size requested by the UI for the next paint (physical pixels).
    want_size: (i32, i32),
    dpi: f32,
    monitor: Option<PreviewMonitor>,
    icons_dirty: bool,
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
            tex_size: (PREVIEW_W, PREVIEW_H),
            want_size: (PREVIEW_W, PREVIEW_H),
            dpi: preview_dpi(PREVIEW_W, None),
            monitor: None,
            icons_dirty: true,
            last_frame: Instant::now(),
            loaded_theme: String::new(),
            paused: false,
            pending_messages: Vec::new(),
            pending_mouse: Vec::new(),
        }
    }

    /// CSS-space size of the preview (what the engine expects for pointer coordinates).
    fn css_size(&self) -> (f32, f32) {
        let d = self.dpi.max(0.5);
        (self.tex_size.0 as f32 / d, self.tex_size.1 as f32 / d)
    }

    fn render_step(&mut self, gl: &glow::Context) {
        let (Some(eng), Some(fbo)) = (self.engine.as_ref(), self.fbo) else {
            return;
        };
        for msg in self.pending_messages.drain(..) {
            eng.post_json(&msg);
        }

        // Resize the color attachment + engine viewport to the on-screen physical size.
        let (ww, wh) = self.want_size;
        if (ww, wh) != self.tex_size && ww >= 64 && wh >= 64 {
            if let Some(tex) = self.color_tex {
                unsafe { alloc_preview_texture(gl, tex, ww, wh) };
            }
            self.tex_size = (ww, wh);
            self.dpi = preview_dpi(ww, self.monitor.as_ref());
            eng.resize(ww, wh, self.dpi);
            self.icons_dirty = true;
        }
        if self.icons_dirty {
            if let Some(ref mon) = self.monitor {
                eng.post_json(&preview_icons_message(
                    self.tex_size.0,
                    self.tex_size.1,
                    mon,
                ));
            }
            self.icons_dirty = false;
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

            eng.render(if self.paused { 0.0 } else { dt }, fbo.0.get());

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

/// (Re)allocates RGBA8 storage for the preview color texture.
///
/// # Safety
/// Must be called with the owning OpenGL context current.
unsafe fn alloc_preview_texture(gl: &glow::Context, tex: glow::NativeTexture, w: i32, h: i32) {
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
        w,
        h,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelUnpackData::Slice(None),
    );
    gl.bind_texture(glow::TEXTURE_2D, None);
}

/// Daemon state polled in the background so the UI thread never blocks on the named pipe.
#[derive(Default)]
struct DaemonStatus {
    rev: u64,
    connected: bool,
    ram_mb: f64,
    paused: bool,
    lan: Option<Value>,
    monitor: Option<PreviewMonitor>,
    /// Desktop shell the daemon is running right now ("ambxst" / "ml4w" / "caelestia").
    shell: Option<String>,
}

/// Single background worker that serializes fire-and-forget IPC writes (slider drags never
/// stall a frame) and polls `status` / `lan-status` / `get-icons` every 1.5 s.
struct IpcWorker {
    tx: Option<mpsc::Sender<Value>>,
    status: Arc<Mutex<DaemonStatus>>,
    done: mpsc::Receiver<()>,
}

impl IpcWorker {
    fn spawn(pipe_name: String, ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel::<Value>();
        let status = Arc::new(Mutex::new(DaemonStatus::default()));
        let shared = status.clone();
        let (done_tx, done) = mpsc::channel::<()>();
        let _ = std::thread::Builder::new()
            .name("settings-ipc".into())
            .spawn(move || {
                let mut next_poll = Instant::now();
                loop {
                    let wait = next_poll.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(wait) {
                        Ok(req) => {
                            let _ = send_ipc_request(&pipe_name, &req, 1500);
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    next_poll = Instant::now() + STATUS_POLL_INTERVAL;
                    let st = send_ipc_request(&pipe_name, &json!({ "cmd": "status" }), 800).ok();
                    let connected = st.is_some();
                    let lan = if connected {
                        send_ipc_request(&pipe_name, &json!({ "cmd": "lan-status" }), 800).ok()
                    } else {
                        None
                    };
                    let mon = if connected {
                        send_ipc_request(&pipe_name, &json!({ "cmd": "get-icons" }), 800)
                            .ok()
                            .and_then(|r| r.get("preview").and_then(PreviewMonitor::from_json))
                    } else {
                        None
                    };
                    if let Ok(mut s) = shared.lock() {
                        s.rev = s.rev.wrapping_add(1);
                        s.connected = connected;
                        if let Some(ref v) = st {
                            s.ram_mb = v.get("ramMb").and_then(|x| x.as_f64()).unwrap_or(0.0);
                            s.paused = v.get("paused").and_then(|x| x.as_bool()).unwrap_or(false);
                            s.shell = v.get("shell").and_then(|x| x.as_str()).map(String::from);
                        }
                        s.lan = lan;
                        if mon.is_some() {
                            s.monitor = mon;
                        }
                    }
                    ctx.request_repaint();
                }
                let _ = done_tx.send(());
            });
        Self {
            tx: Some(tx),
            status,
            done,
        }
    }

    fn fire(&self, req: Value) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(req);
        }
    }

    /// Delivers every request still queued (a change made just before the window closed),
    /// then stops the worker. Bounded so a hung daemon cannot block shutdown.
    fn finish(&mut self, timeout: Duration) {
        drop(self.tx.take());
        let _ = self.done.recv_timeout(timeout);
    }
}

/// Pre-localized theme catalog entry (rebuilt only when themes or the language change).
struct CatalogEntry {
    id: String,
    title: String,
    category: String,
    is_custom: bool,
    search: String,
}

struct SettingsApp {
    resources_dir: PathBuf,
    profile: InstallProfile,
    pipe_name: String,
    settings: Settings,
    i18n: I18n,
    all_themes: Vec<Value>,
    catalog: Vec<CatalogEntry>,
    selected_theme: String,
    active_tab: SettingsTab,
    active_category: String,
    search_query: String,
    live_preview: bool,
    preview_gl: Arc<Mutex<LivePreviewGlState>>,
    preview_hover: Option<Pos2>,
    thumbs: HashMap<String, Option<TextureHandle>>,
    ipc: IpcWorker,
    status_rev: u64,
    daemon_connected: bool,
    daemon_ram_mb: f64,
    /// Wallpaper animation paused by hand (tray, Ctrl+Alt+P, this window), per `status.paused`.
    daemon_paused: bool,
    autostart_on: bool,
    lan_status: Value,
    status_toast: Option<(String, Instant)>,
    save_due: Option<Instant>,
    dark_mode: bool,
    fonts_lang: String,
    fonts_all_cjk: bool,
    pending_native_confirm: Option<(PathBuf, String, String)>,
    /// Shell reported running by the daemon (`status.shell`).
    active_shell: Option<String>,
    /// Shell card selected in the Themes catalog (shows its panel instead of a theme).
    selected_shell: Option<&'static str>,
    /// Debounced relaunch of the running shell after its options changed.
    shell_restart_due: Option<(&'static str, Instant)>,
}

impl SettingsApp {
    fn new(cc: &eframe::CreationContext<'_>, resources_dir: PathBuf) -> Self {
        let dark_mode = is_windows_dark_mode();
        apply_visuals(&cc.egui_ctx, dark_mode);

        let profile = InstallProfile::current().clone();
        let pipe_name = profile.ipc_pipe_name();
        let settings = Settings::load_from(&profile.settings_file());
        let i18n = I18n::load(&resources_dir, &settings.lang);
        let fonts_lang = i18n.lang().to_string();
        install_fonts_for_lang(&cc.egui_ctx, &fonts_lang, false);
        let all_themes = themes::load_all_themes(&resources_dir, &profile.themes_dir());
        let selected_theme = settings.theme.clone();
        let ipc = IpcWorker::spawn(pipe_name.clone(), cc.egui_ctx.clone());

        let mut app = Self {
            resources_dir,
            profile,
            pipe_name,
            settings,
            i18n,
            all_themes,
            catalog: Vec::new(),
            selected_theme,
            active_tab: SettingsTab::Themes,
            active_category: "all".to_string(),
            search_query: String::new(),
            live_preview: true,
            preview_gl: Arc::new(Mutex::new(LivePreviewGlState::new())),
            preview_hover: None,
            thumbs: HashMap::new(),
            ipc,
            status_rev: 0,
            daemon_connected: false,
            daemon_ram_mb: 0.0,
            daemon_paused: false,
            autostart_on: crate::profile::autostart::is_enabled(),
            lan_status: json!({ "active": false }),
            status_toast: None,
            save_due: None,
            dark_mode,
            fonts_lang,
            fonts_all_cjk: false,
            pending_native_confirm: None,
            active_shell: None,
            selected_shell: None,
            shell_restart_due: None,
        };
        app.rebuild_catalog();
        app.queue_preview_sync();
        app
    }

    fn rebuild_catalog(&mut self) {
        self.catalog = self
            .all_themes
            .iter()
            .filter_map(|t| {
                let id = t.get("id").and_then(|v| v.as_str())?.to_string();
                let raw = t.get("name").and_then(|v| v.as_str()).unwrap_or(&id);
                let title = self.i18n.theme_name(&id, raw);
                let category = t
                    .get("category")
                    .and_then(|v| v.as_str())
                    .unwrap_or("art")
                    .to_lowercase();
                let is_custom = t.get("custom").and_then(|v| v.as_bool()).unwrap_or(false)
                    || category == "custom"
                    || id.starts_with("custom-");
                let search = format!("{} {} {}", id, raw, title).to_lowercase();
                Some(CatalogEntry {
                    id,
                    title,
                    category,
                    is_custom,
                    search,
                })
            })
            .collect();
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
    }

    /// Synchronous request for actions whose reply is shown to the user.
    fn ipc_call(&self, req: Value) -> Option<Value> {
        send_ipc_request(&self.pipe_name, &req, 1500).ok()
    }

    fn mark_settings_dirty(&mut self) {
        self.save_due = Some(Instant::now() + SETTINGS_SAVE_DEBOUNCE);
    }

    /// While the daemon runs it is the only writer of `settings.json`: every change made here
    /// is also sent to it over IPC and persisted there. Writing this window's copy, loaded
    /// when it opened, would undo whatever the daemon changed meanwhile (a shell switched on
    /// from the tray, a theme picked with the hotkey). Only write it when the daemon is gone.
    fn flush_settings(&mut self) {
        if self.save_due.take().is_some() && !self.daemon_connected {
            let _ = self.settings.save_to(&self.profile.settings_file());
        }
    }

    fn sync_daemon_status(&mut self) {
        let Ok(st) = self.ipc.status.lock() else {
            return;
        };
        if st.rev == self.status_rev {
            return;
        }
        self.status_rev = st.rev;
        self.daemon_connected = st.connected;
        self.daemon_ram_mb = if st.connected { st.ram_mb } else { 0.0 };
        self.daemon_paused = st.connected && st.paused;
        if let Some(ref lan) = st.lan {
            self.lan_status = lan.clone();
        }
        if st.connected {
            self.active_shell = st.shell.clone();
        }
        let mon = st.monitor.clone();
        drop(st);
        if let (Some(mon), Ok(mut pv)) = (mon, self.preview_gl.lock()) {
            if pv.monitor.as_ref() != Some(&mon) {
                pv.monitor = Some(mon);
                pv.icons_dirty = true;
            }
        }
    }

    fn queue_preview_sync(&mut self) {
        let tid = self.selected_theme.clone();
        let themes_dir = self.profile.themes_dir();
        if !themes::is_native_gl_theme(&themes_dir, &tid) {
            return;
        }
        let mut params = self.settings.params_for(&tid);
        params.insert(
            "iconIslands".into(),
            Value::from(if self.settings.icon_islands { 1 } else { 0 }),
        );
        let env = crate::bridges::environment_json(self.settings.solar_sync);
        if let Ok(mut st) = self.preview_gl.lock() {
            if st.loaded_theme != tid {
                let msg = themes::build_custom_gl_message(&themes_dir, &tid)
                    .unwrap_or_else(|| json!({ "t": "theme", "id": tid }).to_string());
                st.pending_messages.push(msg);
                st.loaded_theme = tid.clone();
                st.icons_dirty = true;
            }
            // Coalesce: only the latest settings snapshot matters.
            st.pending_messages
                .retain(|m| !m.starts_with("{\"t\":\"settings\""));
            st.pending_messages
                .push(json!({ "t": "settings", "v": params }).to_string());
            st.pending_messages.push(env);
        }
    }

    fn select_theme(&mut self, theme_id: &str) {
        if self.selected_theme == theme_id {
            return;
        }
        self.selected_theme = theme_id.to_string();
        self.settings.theme = theme_id.to_string();
        self.mark_settings_dirty();
        self.ipc
            .fire(json!({ "cmd": "set-theme", "theme": theme_id }));
        self.queue_preview_sync();
    }

    fn set_param(&mut self, key: &str, val: Value) {
        let tid = self.selected_theme.clone();
        self.settings
            .params_for_mut(&tid)
            .insert(key.to_string(), val.clone());
        self.mark_settings_dirty();
        self.ipc.fire(json!({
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
        self.mark_settings_dirty();
        self.ipc
            .fire(json!({ "cmd": "reset-params", "theme": tid }));
        self.queue_preview_sync();
        self.show_toast(self.i18n.ui_or("resetDone", "Reset to defaults"));
    }

    fn push_setting(&mut self, key: &str, val: Value) {
        self.mark_settings_dirty();
        self.ipc.fire(json!({
            "cmd": "set-setting",
            "key": key,
            "value": val,
        }));
    }

    fn reload_themes(&mut self) {
        self.all_themes = themes::load_all_themes(&self.resources_dir, &self.profile.themes_dir());
        self.rebuild_catalog();
    }

    fn set_language(&mut self, ctx: &egui::Context, code: &str) {
        self.settings.lang = code.to_string();
        self.i18n.set_lang(code);
        self.push_setting("lang", json!(code));
        self.rebuild_catalog();
        let resolved = self.i18n.lang().to_string();
        if resolved != self.fonts_lang {
            self.fonts_lang = resolved;
            install_fonts_for_lang(ctx, &self.fonts_lang, self.fonts_all_cjk);
        }
    }

    /// Loads every CJK fallback font on demand (e.g. when the language list is opened) instead
    /// of keeping ~50 MB of font data resident for Latin-script users.
    fn ensure_all_cjk_fonts(&mut self, ctx: &egui::Context) {
        if !self.fonts_all_cjk {
            self.fonts_all_cjk = true;
            install_fonts_for_lang(ctx, &self.fonts_lang, true);
        }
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
                    // The daemon applies and saves the same preset file itself.
                    if !self.daemon_connected {
                        let _ = self.settings.save_to(&self.profile.settings_file());
                    }
                    self.ipc.fire(json!({
                        "cmd": "apply-preset",
                        "path": path.to_string_lossy(),
                    }));
                    self.selected_theme = tid;
                    if let Ok(mut st) = self.preview_gl.lock() {
                        st.loaded_theme.clear();
                    }
                    self.queue_preview_sync();
                    self.show_toast(self.i18n.fmt_ui("presetImported", &[("name", &name)]));
                }
                Err(e) => {
                    let msg = self.i18n.fmt_ui("presetImportError", &[("msg", &e)]);
                    self.show_toast(msg);
                }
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
                        self.ipc.fire(json!({ "cmd": "reload" }));
                        self.show_toast(
                            self.i18n
                                .fmt_ui("dropThemeImported", &[("name", &new_name)]),
                        );
                    }
                    Err(e) => {
                        let msg = self.i18n.fmt_ui("importError", &[("msg", &e)]);
                        self.show_toast(msg);
                    }
                }
            }
            Err(e) => {
                let msg = self.i18n.fmt_ui("importError", &[("msg", &e)]);
                self.show_toast(msg);
            }
        }
    }

    fn get_or_load_thumb(&mut self, ctx: &egui::Context, id: &str) -> Option<TextureHandle> {
        if let Some(entry) = self.thumbs.get(id) {
            return entry.clone();
        }
        let theme = self
            .all_themes
            .iter()
            .find(|t| t.get("id").and_then(|v| v.as_str()) == Some(id))?;
        let tex =
            themes::resolve_thumb_path(&self.resources_dir, &self.profile.themes_dir(), theme)
                .and_then(|p| decode_thumb_image(&p, 400))
                .map(|img| ctx.load_texture(format!("thumb_{}", id), img, TextureOptions::LINEAR));
        self.thumbs.insert(id.to_string(), tex.clone());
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

    fn accent(&self) -> Color32 {
        Color32::from_rgb(56, 189, 248)
    }

    fn muted_text(&self) -> Color32 {
        if self.dark_mode {
            Color32::from_rgb(148, 163, 184)
        } else {
            Color32::from_rgb(71, 85, 105)
        }
    }
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_daemon_status();
        if self.save_due.map(|t| Instant::now() >= t).unwrap_or(false) {
            self.flush_settings();
        }
        self.tick_shell_restart(ctx);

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
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty());

        // 30 fps only while the live OpenGL preview is actually visible; otherwise idle
        // (egui still repaints immediately on input, and the IPC worker wakes us on new status).
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.active_tab == SettingsTab::Themes
            && self.selected_shell.is_none()
            && self.live_preview
            && !minimized
        {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else if let Some(due) = self.save_due {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
        }

        self.render_header(ctx);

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
                ctx.request_repaint_after(Duration::from_millis(250));
            } else {
                self.status_toast = None;
            }
        }

        // Native Rust Plugin confirmation modal
        if let Some((path, name, note)) = self.pending_native_confirm.clone() {
            let prompt = self
                .i18n
                .fmt_host("nativePluginPrompt", &[("name", &name), ("note", &note)]);
            egui::Window::new("DiyarDesk")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.add(egui::Label::new(RichText::new(prompt).size(13.5)).wrap());
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button(self.i18n.ui_or("cancel", "Cancel")).clicked() {
                            self.pending_native_confirm = None;
                        }
                        if ui
                            .button(
                                RichText::new(self.i18n.ui_or("trustAndImport", "Trust & import"))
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

        if hovering_files {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("drop_overlay"),
            ));
            let rect = ctx.screen_rect();
            painter.rect_filled(rect, 0.0, Color32::from_black_alpha(170));
            painter.rect_stroke(
                rect.shrink(14.0),
                CornerRadius::same(14),
                Stroke::new(2.0_f32, self.accent()),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                self.i18n
                    .ui_or("dropOverlayHint", "Drop a file to import it"),
                FontId::proportional(18.0),
                Color32::WHITE,
            );
        }
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.ipc.finish(Duration::from_secs(3));
        self.flush_settings();
        if let Some(gl) = gl {
            if let Ok(mut st) = self.preview_gl.lock() {
                st.destroy(gl);
            }
        }
    }
}

impl SettingsApp {
    /// Pause / resume the running wallpaper. Shows the daemon's state, so a pause made from
    /// the tray or with Ctrl+Alt+P is reflected here within one status poll.
    fn render_pause_button(&mut self, ui: &mut egui::Ui) {
        let paused = self.daemon_paused;
        let (label, fill, fg) = if paused {
            (
                format!("▶ {}", self.i18n.ui_or("wallpaperResume", "Resume")),
                Color32::from_rgb(234, 88, 12),
                Color32::WHITE,
            )
        } else {
            (
                format!("⏸ {}", self.i18n.ui_or("wallpaperPause", "Pause")),
                self.accent().gamma_multiply(0.14),
                self.accent(),
            )
        };
        let clicked = ui
            .add(
                egui::Button::new(RichText::new(label).size(11.5).color(fg))
                    .fill(fill)
                    .corner_radius(CornerRadius::same(12)),
            )
            .on_hover_text(self.i18n.ui_or(
                "wallpaperPauseTitle",
                "Pause or resume the wallpaper animation (Ctrl+Alt+P)",
            ))
            .clicked();
        if !clicked {
            return;
        }
        let cmd = if paused { "resume" } else { "pause" };
        match self.ipc_call(json!({ "cmd": cmd })) {
            Some(resp) => {
                self.daemon_paused = resp
                    .get("paused")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(!paused);
                let (key, fb) = if self.daemon_paused {
                    ("wallpaperPausedOsd", "Wallpaper paused")
                } else {
                    ("wallpaperResumedOsd", "Wallpaper resumed")
                };
                self.show_toast(self.i18n.ui_or(key, fb));
            }
            None => self.show_toast(self.i18n.ui_or("daemonOffline", "DiyarDesk is not running")),
        }
    }

    fn render_header(&mut self, ctx: &egui::Context) {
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
                    let (pill_text, pill_color) = if !self.daemon_connected {
                        (
                            format!("v{} · offline", crate::APP_VERSION),
                            Color32::from_rgb(251, 146, 60),
                        )
                    } else if self.daemon_ram_mb > 0.5 {
                        (
                            format!("Rust OpenGL · {:.0} MB", self.daemon_ram_mb),
                            self.accent(),
                        )
                    } else {
                        (
                            format!("Rust OpenGL · v{}", crate::APP_VERSION),
                            self.accent(),
                        )
                    };
                    Frame::new()
                        .fill(pill_color.gamma_multiply(0.14))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(10, 3))
                        .show(ui, |ui| {
                            ui.label(RichText::new(pill_text).size(11.5).color(pill_color));
                        })
                        .response
                        .on_hover_text(self.i18n.ui_or("rustOpenGlTitle", "Rust OpenGL"));

                    if self.daemon_connected {
                        ui.add_space(6.0);
                        self.render_pause_button(ui);
                    }

                    ui.add_space(16.0);
                    let tabs = [
                        (SettingsTab::Themes, self.i18n.ui_or("themes", "Themes")),
                        (
                            SettingsTab::System,
                            self.i18n.ui_or("systemTab", "System & Sync"),
                        ),
                    ];
                    for (tab, label) in tabs {
                        if ui
                            .selectable_label(
                                self.active_tab == tab,
                                RichText::new(label).size(13.5),
                            )
                            .clicked()
                        {
                            self.active_tab = tab;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(self.i18n.ui_or("importTheme", "Import theme…"))
                            .on_hover_text(self.i18n.ui_or("importThemeTitle", ""))
                            .clicked()
                        {
                            if let Some(file) = rfd::FileDialog::new()
                                .add_filter(
                                    "DiyarDesk",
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
                            .button(self.i18n.ui_or("exportPreset", "Export preset"))
                            .on_hover_text(self.i18n.ui_or("exportPresetTitle", ""))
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
                            .button(self.i18n.ui_or("importPreset", "Import preset"))
                            .on_hover_text(self.i18n.ui_or("importPresetTitle", ""))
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
    }

    fn render_themes_tab(&mut self, ctx: &egui::Context) {
        // Left Panel: Search + Category Chips + responsive thumbnail grid
        egui::SidePanel::left("theme_catalog_panel")
            .resizable(true)
            .default_width(440.0)
            .width_range(300.0..=620.0)
            .show(ctx, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let has_q = !self.search_query.is_empty();
                    let w = ui.available_width() - if has_q { 30.0 } else { 0.0 };
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search_query)
                            .desired_width(w.max(80.0))
                            .hint_text(
                                self.i18n.ui_or("searchThemesPlaceholder", "Search themes…"),
                            ),
                    );
                    if has_q
                        && ui
                            .small_button("✕")
                            .on_hover_text(self.i18n.ui_or("searchThemesClear", "Clear"))
                            .clicked()
                    {
                        self.search_query.clear();
                    }
                });
                ui.add_space(6.0);

                let has_custom = self.catalog.iter().any(|t| t.is_custom);
                ui.horizontal_wrapped(|ui| {
                    let cats = [
                        ("all", "catAll", "All"),
                        ("shells", "desktopShellsTitle", "Desktop Shells"),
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
                ui.add_space(4.0);
                ui.separator();

                let q = self.search_query.trim().to_lowercase();
                let cat = self.active_category.as_str();
                // Desktop shells lead "All" and have their own chip; they are not themes.
                let mut filtered: Vec<CardRef> = Vec::new();
                if matches!(cat, "all" | "shells") {
                    for (si, spec) in SHELLS.iter().enumerate() {
                        if q.is_empty() || self.shell_search_text(spec).contains(&q) {
                            filtered.push(CardRef::Shell(si));
                        }
                    }
                }
                filtered.extend(
                    self.catalog
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| match cat {
                            "all" => true,
                            "shells" => false,
                            "custom" => t.is_custom,
                            c => t.category == c,
                        })
                        .filter(|(_, t)| q.is_empty() || t.search.contains(&q))
                        .map(|(i, _)| CardRef::Theme(i)),
                );

                if filtered.is_empty() {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(
                                self.i18n.fmt_ui(
                                    "searchThemesEmpty",
                                    &[("q", self.search_query.trim())],
                                ),
                            )
                            .color(self.muted_text()),
                        );
                    });
                    return;
                }

                let mut clicked_id: Option<String> = None;
                let mut clicked_shell: Option<&'static str> = None;
                // A double click turns the shell on without the "Turn on" button.
                let mut activate_shell: Option<usize> = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(4.0);
                        let gap = 10.0;
                        let avail_w = ui.available_width() - 4.0;
                        let cols = ((avail_w + gap) / (180.0 + gap)).floor().clamp(1.0, 4.0);
                        let card_w = ((avail_w - gap * (cols - 1.0)) / cols).floor();
                        let img_h = (card_w * 9.0 / 16.0).round();
                        let card_h = img_h + 34.0;
                        ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                        for row in filtered.chunks(cols as usize) {
                            ui.horizontal(|ui| {
                                for &card in row {
                                    let (rect, resp) = ui.allocate_exact_size(
                                        Vec2::new(card_w, card_h),
                                        Sense::click(),
                                    );
                                    if !ui.is_rect_visible(rect) {
                                        continue;
                                    }
                                    let idx = match card {
                                        CardRef::Theme(i) => i,
                                        CardRef::Shell(si) => {
                                            let spec = &SHELLS[si];
                                            let selected = self.selected_shell == Some(spec.id);
                                            self.paint_shell_card(
                                                ui,
                                                rect,
                                                img_h,
                                                spec,
                                                selected,
                                                resp.hovered(),
                                            );
                                            let resp = resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text(self.i18n.ui_or(
                                                    "shellDoubleClickHint",
                                                    "Double-click to turn on",
                                                ));
                                            if resp.clicked() {
                                                clicked_shell = Some(spec.id);
                                            }
                                            if resp.double_clicked() {
                                                activate_shell = Some(si);
                                            }
                                            continue;
                                        }
                                    };
                                    let (id, title) = {
                                        let e = &self.catalog[idx];
                                        (e.id.clone(), e.title.clone())
                                    };
                                    let selected = self.selected_shell.is_none()
                                        && id.eq_ignore_ascii_case(&self.selected_theme);
                                    let thumb = self.get_or_load_thumb(ctx, &id);
                                    self.paint_theme_card(
                                        ui,
                                        rect,
                                        img_h,
                                        &title,
                                        thumb.as_ref(),
                                        selected,
                                        resp.hovered(),
                                    );
                                    if resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        clicked_id = Some(id);
                                    }
                                }
                            });
                        }
                        ui.add_space(8.0);
                    });

                if let Some(new_id) = clicked_id {
                    self.selected_shell = None;
                    self.select_theme(&new_id);
                }
                if let Some(sid) = clicked_shell {
                    self.selected_shell = Some(sid);
                }
                if let Some(si) = activate_shell {
                    let spec = &SHELLS[si];
                    self.selected_shell = Some(spec.id);
                    if !self.shell_is_active(spec.id) {
                        self.set_shell_enabled(spec, true);
                    }
                }
            });

        // Right Central Panel: Live Embedded OpenGL 3.3 Preview + Presets + Dynamic Params
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(sid) = self.selected_shell {
                if let Some(spec) = SHELLS.iter().find(|s| s.id == sid) {
                    self.render_shell_panel(ui, spec);
                    return;
                }
            }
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

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if is_custom
                        && ui
                            .button(
                                RichText::new(self.i18n.ui_or("removeTheme", "Remove"))
                                    .color(Color32::from_rgb(248, 113, 113)),
                            )
                            .on_hover_text(self.i18n.ui_or("removeThemeTitle", ""))
                            .clicked()
                    {
                        let _ = themes::remove_custom_theme(&self.profile.themes_dir(), &tid);
                        self.settings.params.remove(&tid);
                        self.thumbs.remove(&tid);
                        self.reload_themes();
                        let fb = themes::first_ready_builtin(&self.resources_dir);
                        self.select_theme(&fb);
                        self.ipc.fire(json!({ "cmd": "reload" }));
                        self.show_toast(self.i18n.ui_or("themeRemoved", "Theme removed"));
                    }
                    if ui
                        .button(self.i18n.ui_or("resetAll", "Reset all"))
                        .on_hover_text(self.i18n.ui_or("resetAllTitle", ""))
                        .clicked()
                    {
                        self.reset_current_theme_params();
                    }
                    if is_gl {
                        let p_lbl = if self.live_preview {
                            self.i18n.ui_or("previewHide", "Disable preview")
                        } else {
                            self.i18n.ui_or("previewShow", "Enable preview")
                        };
                        if ui
                            .button(p_lbl)
                            .on_hover_text(self.i18n.ui_or("previewToggleTitle", ""))
                            .clicked()
                        {
                            self.live_preview = !self.live_preview;
                            if let Ok(mut st) = self.preview_gl.lock() {
                                st.paused = !self.live_preview;
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&display_name).size(19.0).strong())
                                .truncate(),
                        );
                    });
                });
            });
            if !display_desc.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(&display_desc)
                            .size(12.5)
                            .color(self.muted_text()),
                    )
                    .wrap(),
                );
            }
            ui.add_space(8.0);

            self.render_preview(ui, ctx, selected_obj.as_ref(), is_gl);

            ui.add_space(10.0);

            // Quick Style Presets + Dynamic Parameter Controls
            if let Some(theme_obj) = selected_obj {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(presets) = theme_obj.get("presets").and_then(|v| v.as_array()) {
                            if !presets.is_empty() {
                                ui.label(
                                    RichText::new(self.i18n.ui_or("quickPresets", "Quick styles"))
                                        .strong()
                                        .size(13.0),
                                );
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    for p in presets {
                                        let raw_p = p
                                            .get("name")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("Preset");
                                        let pid =
                                            p.get("id").and_then(|v| v.as_str()).unwrap_or(raw_p);
                                        let lbl = self.i18n.preset_name(&tid, pid, raw_p);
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
                        let mut any_param = false;
                        if let Some(groups) = theme_obj.get("groups").and_then(|v| v.as_array()) {
                            for (gi, grp) in groups.iter().enumerate() {
                                let raw_g = grp
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Settings");
                                let gname = self.i18n.group_name(&tid, gi, raw_g);
                                egui::CollapsingHeader::new(
                                    RichText::new(gname).strong().size(13.5),
                                )
                                .id_salt(format!("grp_{}_{}", tid, raw_g))
                                .default_open(true)
                                .show(ui, |ui| {
                                    if let Some(params) =
                                        grp.get("params").and_then(|v| v.as_array())
                                    {
                                        for param in params {
                                            any_param = true;
                                            self.render_param_row(ui, &tid, param, &cur_params);
                                        }
                                    }
                                });
                                ui.add_space(4.0);
                            }
                        }
                        if !any_param {
                            ui.label(
                                RichText::new(
                                    self.i18n
                                        .ui_or("noParams", "This theme has no settings yet"),
                                )
                                .color(self.muted_text()),
                            );
                        }
                    });
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_theme_card(
        &self,
        ui: &egui::Ui,
        rect: Rect,
        img_h: f32,
        title: &str,
        thumb: Option<&TextureHandle>,
        selected: bool,
        hovered: bool,
    ) {
        let painter = ui.painter_at(rect.expand(2.0));
        let (fill, stroke) = match (selected, self.dark_mode) {
            (true, true) => (
                Color32::from_rgb(22, 38, 56),
                Stroke::new(2.0_f32, self.accent()),
            ),
            (true, false) => (
                Color32::from_rgb(224, 242, 254),
                Stroke::new(2.0_f32, self.accent()),
            ),
            (false, true) => (
                Color32::from_rgb(24, 29, 39),
                Stroke::new(
                    1.0_f32,
                    if hovered {
                        Color32::from_rgb(71, 85, 105)
                    } else {
                        Color32::from_rgb(40, 48, 62)
                    },
                ),
            ),
            (false, false) => (
                Color32::WHITE,
                Stroke::new(
                    1.0_f32,
                    if hovered {
                        Color32::from_rgb(148, 163, 184)
                    } else {
                        Color32::from_rgb(214, 222, 232)
                    },
                ),
            ),
        };
        painter.rect_filled(rect, CornerRadius::same(10), fill);

        let img_rect = Rect::from_min_size(
            rect.min + Vec2::splat(5.0),
            Vec2::new(rect.width() - 10.0, img_h - 5.0),
        );
        if let Some(tex) = thumb {
            painter.image(
                tex.id(),
                img_rect,
                cover_uv(tex.size_vec2(), img_rect.size()),
                Color32::WHITE,
            );
        } else {
            painter.rect_filled(
                img_rect,
                CornerRadius::same(6),
                Color32::from_rgb(30, 41, 59),
            );
        }
        if hovered && !selected {
            painter.rect_filled(img_rect, 0.0, Color32::from_white_alpha(14));
        }

        let text_color = if self.dark_mode {
            Color32::from_rgb(226, 232, 240)
        } else {
            Color32::from_rgb(15, 23, 42)
        };
        let max_w = rect.width() - 16.0;
        let mut job = egui::text::LayoutJob::single_section(
            title.to_string(),
            egui::TextFormat {
                font_id: FontId::proportional(13.0),
                color: text_color,
                ..Default::default()
            },
        );
        job.wrap = egui::text::TextWrapping {
            max_width: max_w,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let galley = ui.fonts(|f| f.layout_job(job));
        let text_y =
            img_rect.bottom() + (rect.bottom() - img_rect.bottom() - galley.size().y) * 0.5;
        painter.galley(Pos2::new(rect.left() + 8.0, text_y), galley, text_color);

        if selected {
            let c = Pos2::new(img_rect.right() - 13.0, img_rect.top() + 13.0);
            painter.circle_filled(c, 9.0, self.accent());
            painter.text(
                c,
                egui::Align2::CENTER_CENTER,
                "✓",
                FontId::proportional(12.0),
                Color32::from_rgb(8, 47, 73),
            );
        }
        painter.rect_stroke(
            rect,
            CornerRadius::same(10),
            stroke,
            egui::StrokeKind::Inside,
        );
    }

    fn render_preview(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        selected_obj: Option<&Value>,
        is_gl: bool,
    ) {
        let (aspect, icon_count, icons_vis) = self
            .preview_gl
            .lock()
            .ok()
            .and_then(|st| {
                st.monitor
                    .as_ref()
                    .map(|m| (m.aspect(), m.rects.len(), m.vis))
            })
            .unwrap_or((16.0 / 9.0, 0, true));

        // Fit the preview to the panel while leaving room for the parameter list.
        let avail = ui.available_size();
        let max_h = (avail.y * 0.55).max(150.0);
        let mut pw = avail.x.min(980.0);
        let mut ph = pw / aspect;
        if ph > max_h {
            ph = max_h;
            pw = ph * aspect;
        }
        let pw = pw.floor().max(120.0);
        let ph = ph.floor().max(68.0);
        let (row_rect, _) = ui.allocate_exact_size(Vec2::new(avail.x, ph), Sense::hover());
        let preview_rect =
            Rect::from_center_size(row_rect.center(), Vec2::new(pw.min(avail.x), ph));
        let preview_resp = ui.interact(
            preview_rect,
            ui.id().with("live_preview"),
            Sense::click_and_drag(),
        );
        let painter = ui.painter_at(preview_rect);
        painter.rect_filled(
            preview_rect,
            CornerRadius::same(8),
            Color32::from_rgb(10, 13, 20),
        );

        let live = is_gl && self.live_preview;
        let mut drew_live = false;
        if live {
            let ppp = ctx.pixels_per_point();
            let want_w = ((preview_rect.width() * ppp).round() as i32).clamp(64, PREVIEW_MAX_W);
            let want_h =
                ((want_w as f32) / (preview_rect.width() / preview_rect.height())).round() as i32;
            let tex_id = if let Ok(mut st) = self.preview_gl.lock() {
                st.want_size = (want_w, want_h.max(64));
                // Forward pointer events (in engine CSS space) into the embedded preview.
                let hover = preview_resp.hover_pos();
                let (css_w, css_h) = st.css_size();
                if let Some(pos) = hover {
                    let nx = ((pos.x - preview_rect.left()) / preview_rect.width()).clamp(0.0, 1.0);
                    let ny = ((pos.y - preview_rect.top()) / preview_rect.height()).clamp(0.0, 1.0);
                    let (cx, cy) = (nx * css_w, ny * css_h);
                    if self.preview_hover != Some(pos) {
                        st.pending_mouse.push((0, cx, cy));
                    }
                    if preview_resp.clicked() {
                        st.pending_mouse.push((1, cx, cy));
                        st.pending_mouse.push((2, cx, cy));
                    }
                } else if self.preview_hover.is_some() {
                    st.pending_mouse.push((3, 0.0, 0.0));
                }
                self.preview_hover = hover;
                if st.engine.is_some() {
                    st.egui_tex_id
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(tex_id) = tex_id {
                // Render into the offscreen FBO inside egui_glow's paint pass, then draw it.
                let preview_arc = self.preview_gl.clone();
                let cb = eframe::egui_glow::CallbackFn::new(move |_info, painter| {
                    if let Ok(mut st) = preview_arc.lock() {
                        st.render_step(painter.gl());
                    }
                });
                painter.add(egui::PaintCallback {
                    rect: preview_rect,
                    callback: Arc::new(cb),
                });
                // OpenGL FBO is bottom-up, so flip V.
                painter.image(
                    tex_id,
                    preview_rect,
                    Rect::from_min_max(Pos2::new(0.0, 1.0), Pos2::new(1.0, 0.0)),
                    Color32::WHITE,
                );
                drew_live = true;
            }
        }
        if !drew_live {
            let thumb = selected_obj
                .and_then(|o| o.get("id").and_then(|v| v.as_str()))
                .map(|s| s.to_string())
                .and_then(|id| self.get_or_load_thumb(ctx, &id));
            if let Some(tex) = thumb {
                painter.image(
                    tex.id(),
                    preview_rect,
                    cover_uv(tex.size_vec2(), preview_rect.size()),
                    Color32::WHITE,
                );
            }
        }
        painter.rect_stroke(
            preview_rect,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(148, 163, 184, 70)),
            egui::StrokeKind::Inside,
        );

        // Status caption under the preview
        let caption = if !live {
            if is_gl {
                self.i18n.ui_or("previewOffBadge", "Preview off")
            } else {
                String::new()
            }
        } else if !icons_vis {
            self.i18n
                .ui_or("previewNoIcons", "Live preview · desktop icons are hidden")
        } else if icon_count > 0 {
            self.i18n
                .fmt_ui("previewIcons", &[("n", &icon_count.to_string())])
        } else {
            self.i18n.ui_or("livePreview", "Live preview")
        };
        if !caption.is_empty() {
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(caption).size(11.5).color(self.muted_text()));
            });
        }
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
        let has_options = param
            .get("options")
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false);
        let ptype = match param.get("type").and_then(|v| v.as_str()) {
            Some(t) => t,
            None if has_options => "options",
            None => "slider",
        };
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
                        let choices = param_choices(param);
                        let localized: Vec<String> = choices
                            .iter()
                            .enumerate()
                            .map(|(i, (v, raw))| {
                                self.i18n
                                    .param_option(tid, key, i, &value_as_string(v), raw)
                            })
                            .collect();
                        let cur_idx = choices.iter().position(|(v, _)| values_equal(v, &cur_v));
                        let mut picked: Option<usize> = None;
                        if choices.len() <= 3 {
                            // Compact segmented control (right-to-left parent => reverse order).
                            for i in (0..choices.len()).rev() {
                                if ui
                                    .selectable_label(cur_idx == Some(i), &localized[i])
                                    .clicked()
                                {
                                    picked = Some(i);
                                }
                            }
                        } else {
                            let cur_display = cur_idx
                                .map(|i| localized[i].clone())
                                .unwrap_or_else(|| value_as_string(&cur_v));
                            egui::ComboBox::from_id_salt(format!("cb_{}_{}", tid, key))
                                .selected_text(cur_display)
                                .show_ui(ui, |ui| {
                                    for (i, lbl) in localized.iter().enumerate() {
                                        if ui.selectable_label(cur_idx == Some(i), lbl).clicked() {
                                            picked = Some(i);
                                        }
                                    }
                                });
                        }
                        if let Some(i) = picked {
                            if cur_idx != Some(i) {
                                self.set_param(key, choices[i].0.clone());
                            }
                        }
                    }
                    "audio" => {
                        if ui
                            .button(self.i18n.ui_or("audioPick", "Choose audio…"))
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
                                    jiff::Timestamp::now().as_millisecond(),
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

    fn section_heading(&self, ui: &mut egui::Ui, text: String) {
        ui.add_space(6.0);
        ui.label(RichText::new(text).strong().size(15.0));
        ui.add_space(4.0);
    }

    fn render_system_tab(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.columns(2, |cols| {
                        // `columns` defaults to a justified layout, which stretches buttons
                        // to the full column width; use a plain top-down layout instead.
                        let plain = egui::Layout::top_down(egui::Align::Min);
                        cols[0].with_layout(plain, |ui| self.render_system_left(ui, ctx));
                        cols[1].with_layout(plain, |ui| self.render_system_right(ui));
                    });
                });
        });
    }

    fn render_system_left(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.section_heading(ui, self.i18n.ui_or("generalSettings", "General & Display"));

        egui::Grid::new("sys_general_grid")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                // Language selector
                ui.label(self.i18n.ui_or("language", "Language"));
                let cur_lbl = if self.settings.lang == "auto" {
                    self.i18n.ui_or("langAuto", "System default")
                } else {
                    SUPPORTED_LANGS
                        .iter()
                        .find(|(c, _)| *c == self.settings.lang)
                        .map(|(_, l)| l.to_string())
                        .unwrap_or_else(|| self.settings.lang.clone())
                };
                let mut chosen: Option<&str> = None;
                let combo = egui::ComboBox::from_id_salt("sys_lang")
                    .selected_text(cur_lbl)
                    .show_ui(ui, |ui| {
                        for &(code, name) in SUPPORTED_LANGS {
                            let label = if code == "auto" {
                                self.i18n.ui_or("langAuto", name)
                            } else {
                                name.to_string()
                            };
                            if ui
                                .selectable_label(self.settings.lang == code, label)
                                .clicked()
                            {
                                chosen = Some(code);
                            }
                        }
                    });
                if combo.inner.is_some() {
                    // Native language names (中文 / 日本語 / 한국어) need the CJK fallbacks.
                    self.ensure_all_cjk_fonts(ctx);
                }
                if let Some(code) = chosen {
                    self.set_language(ctx, code);
                }
                ui.end_row();

                // Multi-monitor mode
                ui.label(self.i18n.ui_or("displayModeTitle", "Multi-monitor layout"));
                let modes = [
                    ("primary", "displayPrimary", "Display: Primary"),
                    ("independent", "displayIndependent", "Display: Independent"),
                    ("span", "displaySpan", "Display: Span"),
                    ("duplicate", "displayDuplicate", "Display: Duplicate"),
                ];
                let cur_m = modes
                    .iter()
                    .find(|(k, _, _)| *k == self.settings.display_mode)
                    .unwrap_or(&modes[0]);
                let cur_text = self.i18n.ui_or(cur_m.1, cur_m.2);
                egui::ComboBox::from_id_salt("sys_display_mode")
                    .selected_text(cur_text)
                    .show_ui(ui, |ui| {
                        for (k, key, fb) in modes {
                            let lbl = self.i18n.ui_or(key, fb);
                            if ui
                                .selectable_label(self.settings.display_mode == k, lbl)
                                .clicked()
                            {
                                self.settings.display_mode = k.to_string();
                                self.push_setting("displayMode", json!(k));
                            }
                        }
                    });
                ui.end_row();

                // Transition style & duration
                ui.label(self.i18n.ui_or("transitionTitle", "Theme transition"));
                let styles = [
                    ("grow", "transitionGrow", "Transition: Grow"),
                    ("fade", "transitionFade", "Transition: Fade"),
                    ("wipe", "transitionWipe", "Transition: Wipe"),
                    ("outer", "transitionOuter", "Transition: Outer"),
                    ("wave", "transitionWave", "Transition: Wave"),
                    ("none", "transitionNone", "Transition: Off"),
                ];
                let cur_s = styles
                    .iter()
                    .find(|(k, _, _)| *k == self.settings.transition_style)
                    .unwrap_or(&styles[0]);
                let cur_text = self.i18n.ui_or(cur_s.1, cur_s.2);
                egui::ComboBox::from_id_salt("sys_trans_style")
                    .selected_text(cur_text)
                    .show_ui(ui, |ui| {
                        for (k, key, fb) in styles {
                            let lbl = self.i18n.ui_or(key, fb);
                            if ui
                                .selectable_label(self.settings.transition_style == k, lbl)
                                .clicked()
                            {
                                self.settings.transition_style = k.to_string();
                                self.push_setting("transitionStyle", json!(k));
                            }
                        }
                    });
                ui.end_row();

                ui.label(
                    self.i18n
                        .ui_or("transitionSpeedTitle", "Transition duration"),
                );
                if ui
                    .add(
                        egui::Slider::new(&mut self.settings.transition_duration, 0.15..=3.5)
                            .step_by(0.05)
                            .suffix(" s"),
                    )
                    .changed()
                {
                    let d = self.settings.transition_duration;
                    self.push_setting("transitionDuration", json!(d));
                }
                ui.end_row();
            });

        ui.add_space(8.0);
        ui.separator();
        self.section_heading(
            ui,
            self.i18n
                .ui_or("behaviorPerformance", "Performance & Automation"),
        );

        let toggles: [(&str, &str, &str, &str); 7] = [
            ("lowMode", "lowMode", "lowModeTitle", "Low mode"),
            (
                "disableAutoPause",
                "disableAutoPause",
                "disableAutoPauseTitle",
                "Disable auto-pause",
            ),
            ("solarSync", "solarSync", "solarSyncTitle", "Solar sync"),
            (
                "windowAware",
                "windowAware",
                "windowAwareTitle",
                "Window-aware",
            ),
            (
                "iconIslands",
                "iconIslands",
                "iconIslandsTitle",
                "Smart Icon Islands",
            ),
            (
                "systemBridge",
                "systemBridge",
                "systemBridgeTitle",
                "Audio & CPU reaction",
            ),
            (
                "preferMpv",
                "preferMpv",
                "preferMpvTitle",
                "Hardware video player (mpv)",
            ),
        ];
        for (setting_key, label_key, tip_key, fallback) in toggles {
            let mut v = match setting_key {
                "lowMode" => self.settings.low_mode,
                "disableAutoPause" => self.settings.disable_auto_pause,
                "solarSync" => self.settings.solar_sync,
                "windowAware" => self.settings.window_aware,
                "iconIslands" => self.settings.icon_islands,
                "systemBridge" => self.settings.system_bridge,
                _ => self.settings.prefer_mpv,
            };
            let resp = ui.checkbox(&mut v, self.i18n.ui_or(label_key, fallback));
            let tip = self.i18n.ui_or(tip_key, "");
            let changed = if tip.is_empty() {
                resp.changed()
            } else {
                resp.on_hover_text(tip).changed()
            };
            if changed {
                match setting_key {
                    "lowMode" => self.settings.low_mode = v,
                    "disableAutoPause" => self.settings.disable_auto_pause = v,
                    "solarSync" => self.settings.solar_sync = v,
                    "windowAware" => self.settings.window_aware = v,
                    "iconIslands" => self.settings.icon_islands = v,
                    "systemBridge" => self.settings.system_bridge = v,
                    _ => self.settings.prefer_mpv = v,
                }
                self.push_setting(setting_key, json!(v));
                if matches!(setting_key, "iconIslands" | "solarSync") {
                    self.queue_preview_sync();
                }
            }
        }
        if ui
            .checkbox(
                &mut self.autostart_on,
                self.i18n.ui_or("autostart", "Start with Windows"),
            )
            .on_hover_text(self.i18n.ui_or("autostartTitle", ""))
            .changed()
        {
            self.autostart_on = crate::profile::autostart::set_enabled(self.autostart_on);
        }

        ui.add_space(8.0);
        if ui
            .checkbox(
                &mut self.settings.focus_rules_enabled,
                self.i18n.ui_or("focusRules", "Meeting / Game auto-pause"),
            )
            .on_hover_text(self.i18n.ui_or("focusRulesTitle", ""))
            .changed()
        {
            let v = self.settings.focus_rules_enabled;
            self.push_setting("focusRulesEnabled", json!(v));
        }
        if self.settings.focus_rules_enabled {
            ui.label(
                RichText::new(self.i18n.ui_or("focusRulesApps", "Rule apps (.exe)"))
                    .size(12.0)
                    .color(self.muted_text()),
            );
            let w = ui.available_width().min(380.0);
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.settings.focus_rule_apps)
                        .desired_width(w)
                        .hint_text(self.i18n.ui_or("focusRulesAppsPlaceholder", "")),
                )
                .lost_focus()
            {
                let v = self.settings.focus_rule_apps.clone();
                self.push_setting("focusRuleApps", json!(v));
            }
        }

        ui.add_space(8.0);
        let choices = [
            (0, "playlistOff", "Playlist: Off"),
            (-1, "playlistSmart", "Playlist: Smart Day Routine"),
            (15, "playlist15", "Playlist: 15 min"),
            (30, "playlist30", "Playlist: 30 min"),
            (60, "playlist60", "Playlist: 1 hr"),
            (180, "playlist180", "Playlist: 3 hr"),
        ];
        let cur_key = if !self.settings.playlist_enabled {
            0
        } else {
            self.settings.playlist_interval_min
        };
        let cur = choices
            .iter()
            .find(|(m, _, _)| *m == cur_key)
            .map(|(_, k, fb)| self.i18n.ui_or(k, fb))
            .unwrap_or_else(|| format!("{} min", cur_key));
        egui::ComboBox::from_id_salt("sys_playlist_int")
            .selected_text(cur)
            .show_ui(ui, |ui| {
                for (m, key, fb) in choices {
                    let lbl = self.i18n.ui_or(key, fb);
                    if ui.selectable_label(cur_key == m, lbl).clicked() {
                        let enabled = m != 0;
                        if enabled != self.settings.playlist_enabled {
                            self.settings.playlist_enabled = enabled;
                            self.push_setting("playlistEnabled", json!(enabled));
                        }
                        if enabled {
                            self.settings.playlist_interval_min = m;
                            self.push_setting("playlistIntervalMin", json!(m));
                        }
                    }
                }
            })
            .response
            .on_hover_text(self.i18n.ui_or("playlistTitle", ""));
    }

    fn render_system_right(&mut self, ui: &mut egui::Ui) {
        // Desktop Shells (Ambxst / ML4W / Caelestia)
        self.section_heading(
            ui,
            self.i18n
                .ui_or("desktopShellsTitle", "Desktop Shells (Pure Rust)"),
        );
        // One row per shell: name, live state, on/off switch and a shortcut to its settings
        // card in the Themes tab.
        let mut toggle: Option<(usize, bool)> = None;
        let mut configure: Option<&'static str> = None;
        egui::Grid::new("shell_rows")
            .num_columns(3)
            .spacing(Vec2::new(10.0, 6.0))
            .show(ui, |ui| {
                for (si, spec) in SHELLS.iter().enumerate() {
                    let active = self.shell_is_active(spec.id);
                    let name = format!(
                        "{} {}",
                        spec.glyph,
                        self.i18n.ui_or(spec.name.0, spec.name.1)
                    );
                    ui.label(RichText::new(name).strong())
                        .on_hover_text(self.i18n.ui_or(spec.tip, ""));
                    let (lbl, fill, fg) = if active {
                        (
                            format!("● {}", self.i18n.ui_or("shellActiveBadge", "On")),
                            Color32::from_rgb(22, 163, 74),
                            Color32::WHITE,
                        )
                    } else {
                        (
                            self.i18n.ui_or("shellEnable", "Turn on"),
                            Color32::from_rgb(51, 65, 85),
                            Color32::from_rgb(226, 232, 240),
                        )
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(lbl).color(fg))
                                .fill(fill)
                                .min_size(Vec2::new(78.0, 0.0)),
                        )
                        .on_hover_text(if active {
                            self.i18n.ui_or("shellDisable", "Turn off")
                        } else {
                            self.i18n.ui_or(spec.tip, "")
                        })
                        .clicked()
                    {
                        toggle = Some((si, !active));
                    }
                    if ui
                        .button("⚙")
                        .on_hover_text(self.i18n.ui_or("shellAppearance", "Appearance"))
                        .clicked()
                    {
                        configure = Some(spec.id);
                    }
                    ui.end_row();
                }
            });
        if let Some((si, on)) = toggle {
            self.set_shell_enabled(&SHELLS[si], on);
        }
        if let Some(id) = configure {
            self.selected_shell = Some(id);
            self.active_tab = SettingsTab::Themes;
        }

        ui.add_space(10.0);
        ui.separator();
        self.section_heading(
            ui,
            self.i18n.ui_or("iconLayoutTitle", "Desktop Icon Layout"),
        );
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(self.i18n.ui_or("iconSnapSave", "Save icon layout"))
                .on_hover_text(self.i18n.ui_or("iconSnapSaveTitle", ""))
                .clicked()
            {
                if let Some(r) = self.ipc_call(json!({ "cmd": "save-icons" })) {
                    let n = r.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
                    let res = r.get("screen").and_then(|v| v.as_str()).unwrap_or("");
                    let msg = self
                        .i18n
                        .fmt_ui("iconSnapSaved", &[("n", &n.to_string()), ("res", res)]);
                    self.show_toast(msg);
                }
            }
            if ui
                .button(self.i18n.ui_or("iconSnapRestore", "Restore icons"))
                .on_hover_text(self.i18n.ui_or("iconSnapRestoreTitle", ""))
                .clicked()
            {
                if let Some(r) = self.ipc_call(json!({ "cmd": "restore-icons" })) {
                    if r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                        let n = r.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
                        let res = r.get("screen").and_then(|v| v.as_str()).unwrap_or("");
                        let msg = self
                            .i18n
                            .fmt_ui("iconSnapRestored", &[("n", &n.to_string()), ("res", res)]);
                        self.show_toast(msg);
                    } else {
                        let msg = self.i18n.ui_or("iconSnapNone", "No saved layout");
                        self.show_toast(msg);
                    }
                }
            }
        });

        ui.add_space(12.0);
        ui.separator();
        self.section_heading(ui, self.i18n.ui_or("lanPairTitle", "Local Wi-Fi Pairing"));
        ui.add(
            egui::Label::new(
                RichText::new(self.i18n.ui_or("lanPairSubtitle", ""))
                    .size(12.0)
                    .color(self.muted_text()),
            )
            .wrap(),
        );
        ui.add_space(4.0);

        let lan_active = self
            .lan_status
            .get("active")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !lan_active {
            if ui
                .add_enabled(
                    self.daemon_connected,
                    egui::Button::new(self.i18n.ui_or("lanStart", "Start pairing")),
                )
                .clicked()
            {
                if let Some(r) = self.ipc_call(json!({ "cmd": "lan-start" })) {
                    self.lan_status = r;
                }
            }
            // Nothing listens on the network until pairing starts; say why Windows asks.
            ui.add(
                egui::Label::new(
                    RichText::new(self.i18n.ui_or(
                        "lanFirewallHint",
                        "Windows will ask for network access when pairing starts. Allow it on private networks only.",
                    ))
                    .size(11.0)
                    .color(self.muted_text()),
                )
                .wrap(),
            );
        } else if ui
            .button(self.i18n.ui_or("lanStop", "Stop pairing"))
            .clicked()
        {
            if let Some(r) = self.ipc_call(json!({ "cmd": "lan-stop" })) {
                self.lan_status = r;
            }
        }

        if lan_active {
            let s = |k: &str| {
                self.lan_status
                    .get(k)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
            let (url, pin, uri) = (s("url"), s("pin"), s("pairUri"));
            let rem = self
                .lan_status
                .get("remainingSecs")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!("PIN {}   ·   {}:{:02}", pin, rem / 60, rem % 60))
                    .strong()
                    .size(15.0),
            );
            ui.label(RichText::new(&url).monospace().size(12.0));
            if ui
                .button(self.i18n.ui_or("copyPairUri", "Copy pairing link"))
                .clicked()
            {
                ui.ctx().copy_text(uri.clone());
                let msg = self.i18n.ui_or("copied", "Copied");
                self.show_toast(msg);
            }
            ui.add_space(6.0);
            draw_qr_widget(ui, &uri, 176.0);
        }

        ui.add_space(14.0);
        ui.separator();
        self.section_heading(
            ui,
            self.i18n
                .ui_or("diagnosticsTitle", "Diagnostics & Shortcuts"),
        );
        let muted = self.muted_text();
        egui::Grid::new("sys_shortcuts")
            .num_columns(2)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                for (keys, key, fb) in [
                    (
                        "Alt / Alt+Space / Ctrl+Alt+Space",
                        "shellLauncherKey",
                        "Launcher shortcut",
                    ),
                    (
                        "Ctrl+Alt+P",
                        "wallpaperPauseHotkey",
                        "Pause / resume wallpaper",
                    ),
                    ("Ctrl+Alt+T", "switcherTitle", "Theme Switcher"),
                    (
                        "Ctrl+Alt+← / →",
                        "shortcutPrevNext",
                        "Previous / next theme",
                    ),
                    ("Ctrl+Alt+H", "shortcutMenu", "Tray menu"),
                ] {
                    ui.label(RichText::new(keys).monospace().size(12.0));
                    ui.label(
                        RichText::new(self.i18n.ui_or(key, fb))
                            .size(12.0)
                            .color(muted),
                    );
                    ui.end_row();
                }
            });
        ui.add_space(8.0);
        if ui
            .button(self.i18n.ui_or("exportDiag", "Export diagnostics"))
            .on_hover_text(self.i18n.ui_or("exportDiagTitle", ""))
            .clicked()
        {
            let fname = format!(
                "diyardesk-diagnostics-{}.zip",
                jiff::Zoned::now().strftime("%Y%m%d-%H%M%S")
            );
            if let Some(dest) = rfd::FileDialog::new()
                .set_file_name(&fname)
                .add_filter("ZIP", &["zip"])
                .save_file()
            {
                let s_val = serde_json::to_value(&self.settings).unwrap_or(Value::Null);
                let t_val =
                    json!({ "count": self.all_themes.len(), "active": self.selected_theme });
                let msg = match export_diagnostics_zip(&dest, &s_val, &t_val) {
                    Ok(()) => self
                        .i18n
                        .ui_or("exportDiagDoneTitle", "Diagnostics exported"),
                    Err(e) => format!(
                        "{}: {}",
                        self.i18n
                            .ui_or("exportDiagFailTitle", "Could not export diagnostics"),
                        e
                    ),
                };
                self.show_toast(msg);
            }
        }
    }
}

/// UV rect that crops a texture to fill `dst` while preserving its aspect ratio ("cover").
fn cover_uv(tex: Vec2, dst: Vec2) -> Rect {
    if tex.x <= 0.0 || tex.y <= 0.0 || dst.x <= 0.0 || dst.y <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let ta = tex.x / tex.y;
    let da = dst.x / dst.y;
    if ta > da {
        let w = da / ta;
        let x0 = (1.0 - w) * 0.5;
        Rect::from_min_max(Pos2::new(x0, 0.0), Pos2::new(x0 + w, 1.0))
    } else {
        let h = ta / da;
        let y0 = (1.0 - h) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, y0), Pos2::new(1.0, y0 + h))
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
        .with_app_id("DiyarDesk.Settings")
        .with_inner_size([1180.0, 720.0])
        .with_min_inner_size([880.0, 600.0])
        .with_drag_and_drop(true);
    if let Some(ic) = icon {
        viewport = viewport.with_icon(ic);
    }
    let opts = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        // Center on the current monitor so the window never opens partly below the taskbar.
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "DiyarDesk",
        opts,
        Box::new(move |cc| {
            let app = SettingsApp::new(cc, resources_dir.clone());
            Ok(Box::new(SettingsAppWithInit::new(cc, app)))
        }),
    )
    .map_err(|e| format!("eframe Settings error: {}", e))
}

/// Wrapper that creates the live OpenGL preview FBO + embedded engine while the GL context is
/// current at startup, and registers the color texture with `egui_glow` on the first frame.
struct SettingsAppWithInit {
    inner: SettingsApp,
    gl_initialized: bool,
    focused_once: bool,
}

impl SettingsAppWithInit {
    fn new(cc: &eframe::CreationContext<'_>, inner: SettingsApp) -> Self {
        let mut me = Self {
            inner,
            gl_initialized: false,
            focused_once: false,
        };
        let Some(gl) = cc.gl.as_ref() else {
            return me;
        };
        unsafe {
            let (Ok(tex), Ok(fbo)) = (gl.create_texture(), gl.create_framebuffer()) else {
                return me;
            };
            alloc_preview_texture(gl, tex, PREVIEW_W, PREVIEW_H);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(tex),
                0,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            let dpi = preview_dpi(PREVIEW_W, None);
            match GlEmbeddedPreview::create(PREVIEW_W, PREVIEW_H, dpi) {
                Some(eng) => {
                    if let Ok(mut st) = me.inner.preview_gl.lock() {
                        st.color_tex = Some(tex);
                        st.fbo = Some(fbo);
                        st.engine = Some(eng);
                        st.dpi = dpi;
                        me.gl_initialized = true;
                    }
                }
                None => {
                    crate::profile::log_write("Settings: embedded GL preview unavailable");
                    gl.delete_framebuffer(fbo);
                    gl.delete_texture(tex);
                }
            }
        }
        me
    }
}

impl eframe::App for SettingsAppWithInit {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if !self.focused_once {
            // A freshly spawned child of the background daemon may open behind other windows.
            self.focused_once = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if self.gl_initialized {
            let pending_tex = self
                .inner
                .preview_gl
                .lock()
                .ok()
                .filter(|st| st.egui_tex_id.is_none())
                .and_then(|st| st.color_tex);
            if let Some(tex) = pending_tex {
                let tex_id = frame.register_native_glow_texture(tex);
                if let Ok(mut st) = self.inner.preview_gl.lock() {
                    st.egui_tex_id = Some(tex_id);
                }
            }
        }
        self.inner.update(ctx, frame);
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.inner.on_exit(gl);
    }
}

/// CJK font files per language, in preference order (first existing file wins).
fn cjk_fonts_for(lang: &str) -> &'static [(&'static str, &'static [&'static str])] {
    const ZH_CN: (&str, &[&str]) = ("cjk_sc", &["msyh.ttc", "simsun.ttc"]);
    const ZH_TW: (&str, &[&str]) = ("cjk_tc", &["msjh.ttc", "mingliub.ttc"]);
    const JA: (&str, &[&str]) = ("cjk_ja", &["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"]);
    const KO: (&str, &[&str]) = ("cjk_ko", &["malgun.ttf", "gulim.ttc"]);
    match lang {
        "zh-CN" => &[ZH_CN, ZH_TW, JA, KO],
        "zh-TW" => &[ZH_TW, ZH_CN, JA, KO],
        "ja" => &[JA, ZH_CN, ZH_TW, KO],
        "ko" => &[KO, ZH_CN, ZH_TW, JA],
        _ => &[ZH_CN, ZH_TW, JA, KO],
    }
}

/// Installs Segoe UI as the primary UI font (full Turkish / Latin Extended coverage) followed by
/// CJK fallbacks. Only the current language's CJK face is loaded unless `all_cjk` is set,
/// which keeps tens of MB of font data out of RAM for Latin-script languages.
pub fn install_fonts_for_lang(ctx: &egui::Context, lang: &str, all_cjk: bool) {
    let mut fonts = FontDefinitions::default();
    let win_fonts = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts");
    let mut ordered: Vec<String> = Vec::new();
    let mut add = |fonts: &mut FontDefinitions, name: &str, files: &[&str]| {
        for file in files {
            if let Ok(bytes) = std::fs::read(win_fonts.join(file)) {
                fonts
                    .font_data
                    .insert(name.to_string(), Arc::new(FontData::from_owned(bytes)));
                ordered.push(name.to_string());
                return;
            }
        }
    };
    let is_cjk_lang = matches!(lang, "zh-CN" | "zh-TW" | "ja" | "ko");
    let cjk = cjk_fonts_for(lang);
    // CJK UIs use the CJK face first (it also covers Latin), so mixed strings such as
    // "Wi-Fi ペアリング" share one baseline; Latin UIs use Segoe UI first.
    if is_cjk_lang {
        add(&mut fonts, cjk[0].0, cjk[0].1);
    }
    add(&mut fonts, "segoe_ui", &["segoeui.ttf"]);
    if all_cjk {
        for (i, (name, files)) in cjk.iter().enumerate() {
            if !(i == 0 && is_cjk_lang) {
                add(&mut fonts, name, files);
            }
        }
    }
    add(&mut fonts, "segoe_symbol", &["seguisym.ttf"]);

    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    for (i, name) in ordered.iter().enumerate() {
        prop.insert(i.min(prop.len()), name.clone());
    }
    let mono = fonts.families.entry(FontFamily::Monospace).or_default();
    for name in ordered.iter() {
        if name != "segoe_ui" && name != "segoe_symbol" {
            mono.push(name.clone());
        }
    }
    ctx.set_fonts(fonts);
}

/// Font setup for secondary windows (switcher, shells) using the saved UI language.
pub fn install_system_fonts(ctx: &egui::Context) {
    let profile = InstallProfile::current();
    let settings = Settings::load_from(&profile.settings_file());
    install_fonts_for_lang(ctx, &resolve_lang(&settings.lang), false);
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

/// `(value, raw label)` pairs for an options parameter. Supports plain label arrays (value =
/// index, or `values[i]` when present) and `{ value, label }` objects.
fn param_choices(param: &Value) -> Vec<(Value, String)> {
    let Some(opts) = param.get("options").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let values = param.get("values").and_then(|v| v.as_array());
    opts.iter()
        .enumerate()
        .map(|(i, opt)| {
            if let Some(label) = opt.as_str() {
                let v = values
                    .and_then(|vs| vs.get(i).cloned())
                    .unwrap_or_else(|| Value::from(i as u64));
                (v, label.to_string())
            } else {
                let v = opt.get("value").cloned().unwrap_or(Value::from(i as u64));
                let label = opt
                    .get("label")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| value_as_string(&v));
                (v, label)
            }
        })
        .collect()
}

/// Loose equality between a stored parameter value and an option value
/// (`1 == 1.0`, `true == 1`, `"1" == 1`).
fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Bool(_), Value::Number(_)) | (Value::Number(_), Value::Bool(_)) => {
            value_as_bool(a) == value_as_bool(b)
        }
        _ => value_as_string(a) == value_as_string(b),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Closing the window right after a change must still deliver it: the daemon is the one
    /// that persists it now, so a request dropped on exit would be a lost setting.
    #[test]
    fn ipc_worker_delivers_queued_requests_before_finishing() {
        let pipe = format!(r"\\.\pipe\DiyarDesk_Test_Drain_{}", std::process::id());
        let (server, rx) = crate::ipc::IpcServer::start(&pipe).expect("start ipc server");
        let handler = std::thread::spawn(move || {
            let mut keys = Vec::new();
            while let Ok(inc) = rx.recv_timeout(Duration::from_secs(3)) {
                if inc.request["cmd"] == "set-setting" {
                    keys.push(inc.request["key"].as_str().unwrap_or("").to_string());
                }
                let _ = inc.reply_tx.send(json!({ "ok": true }));
                if keys.len() == 12 {
                    break;
                }
            }
            keys
        });
        let mut worker = IpcWorker::spawn(pipe, egui::Context::default());
        for i in 0..12 {
            worker.fire(json!({ "cmd": "set-setting", "key": format!("k{i}"), "value": i }));
        }
        worker.finish(Duration::from_secs(10));
        worker.fire(json!({ "cmd": "set-setting", "key": "late", "value": 0 }));
        let keys = handler.join().unwrap();
        server.stop();
        let want: Vec<String> = (0..12).map(|i| format!("k{i}")).collect();
        assert_eq!(
            keys, want,
            "queued requests are delivered in order before shutdown"
        );
    }

    fn mon(w: f32, h: f32, dpi: f32) -> PreviewMonitor {
        PreviewMonitor {
            w,
            h,
            dpi,
            vis: true,
            rects: vec![[100, 200, 196, 296]],
        }
    }

    #[test]
    fn preview_dpi_keeps_monitor_proportions_within_engine_limits() {
        // 1920 px @125% shown 800 px wide -> 1.25 * 800 / 1920
        let d = preview_dpi(800, Some(&mon(1920.0, 1080.0, 1.25)));
        assert!((d - 0.5208).abs() < 0.001, "{d}");
        // Tiny scale clamps to the engine minimum.
        assert_eq!(preview_dpi(640, Some(&mon(3840.0, 2160.0, 1.0))), 0.5);
        // CSS width never drops below 320.
        assert!(preview_dpi(400, Some(&mon(400.0, 300.0, 3.0))) <= 400.0 / 320.0);
    }

    #[test]
    fn preview_icons_are_scaled_to_fbo_pixels() {
        let msg = preview_icons_message(960, 540, &mon(1920.0, 1080.0, 1.0));
        let v: Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(v["t"], "icons");
        assert_eq!(v["r"][0], json!([50, 100, 98, 148]));
    }

    #[test]
    fn preview_monitor_parses_daemon_payload() {
        let v = json!({ "w": 2560, "h": 1440, "dpi": 1.5, "vis": false, "r": [[1, 2, 3, 4]] });
        let m = PreviewMonitor::from_json(&v).unwrap();
        assert_eq!(m.rects, vec![[1, 2, 3, 4]]);
        assert!(!m.vis);
        assert!((m.aspect() - 16.0 / 9.0).abs() < 1e-4);
        assert!(PreviewMonitor::from_json(&json!({ "w": 0, "h": 0 })).is_none());
    }

    #[test]
    fn option_params_map_labels_to_values() {
        let p = json!({ "key": "showBoy", "options": ["隐藏", "显示"], "default": 1 });
        let c = param_choices(&p);
        assert_eq!(c[1], (json!(1), "显示".to_string()));
        let p = json!({ "options": ["关闭", "开启"], "values": [false, true] });
        assert_eq!(param_choices(&p)[1].0, json!(true));
        assert!(values_equal(&json!(1.0), &json!(1)));
        assert!(values_equal(&json!(true), &json!(1)));
        assert!(!values_equal(&json!("Sun"), &json!("BlackHole")));
    }

    #[test]
    fn cover_uv_crops_wide_textures_horizontally() {
        let uv = cover_uv(Vec2::new(400.0, 100.0), Vec2::new(200.0, 100.0));
        assert!((uv.min.x - 0.25).abs() < 1e-5 && (uv.max.x - 0.75).abs() < 1e-5);
        assert_eq!(uv.min.y, 0.0);
    }
}
