use crate::i18n::I18n;
use crate::ipc::send_ipc_request;
use crate::profile::InstallProfile;
use crate::settings::Settings;
use crate::themes;
use crate::ui_settings::{apply_visuals, decode_thumb_image, install_system_fonts};

use eframe::egui::{
    self, Color32, CornerRadius, Frame, Key, Margin, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Vec2,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

struct SwitcherApp {
    resources_dir: PathBuf,
    profile: InstallProfile,
    pipe_name: String,
    i18n: I18n,
    items: Vec<Value>,
    selected_idx: usize,
    scroll_pos: f32,
    transition_style: String,
    thumbs: HashMap<String, Option<TextureHandle>>,
    focus_frames: u32,
}

impl SwitcherApp {
    fn new(cc: &eframe::CreationContext<'_>, resources_dir: PathBuf) -> Self {
        install_system_fonts(&cc.egui_ctx);
        apply_visuals(&cc.egui_ctx, true);

        let profile = InstallProfile::current().clone();
        let pipe_name = profile.ipc_pipe_name();
        let settings = Settings::load_from(&profile.settings_file());
        let i18n = I18n::load(&resources_dir, &settings.lang);
        let items = themes::load_all_themes(&resources_dir, &profile.themes_dir());
        let selected_idx = items
            .iter()
            .position(|t| {
                t.get("id")
                    .and_then(|v| v.as_str())
                    .map(|id| id.eq_ignore_ascii_case(&settings.theme))
                    .unwrap_or(false)
            })
            .unwrap_or(0);

        Self {
            resources_dir,
            profile,
            pipe_name,
            i18n,
            items,
            selected_idx,
            scroll_pos: selected_idx as f32,
            transition_style: settings.transition_style,
            thumbs: HashMap::new(),
            focus_frames: 0,
        }
    }

    fn apply_selected(&self) {
        if let Some(t) = self.items.get(self.selected_idx) {
            if let Some(id) = t.get("id").and_then(|v| v.as_str()) {
                let _ = send_ipc_request(
                    &self.pipe_name,
                    &json!({ "cmd": "set-setting", "key": "transitionStyle", "value": self.transition_style }),
                    500,
                );
                let _ = send_ipc_request(
                    &self.pipe_name,
                    &json!({ "cmd": "set-theme", "theme": id }),
                    800,
                );
            }
        }
    }

    fn step(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let n = self.items.len() as isize;
        let next = ((self.selected_idx as isize) + delta).rem_euclid(n) as usize;
        self.selected_idx = next;
    }

    fn load_thumb(&mut self, ctx: &egui::Context, idx: usize) -> Option<TextureHandle> {
        let t = self.items.get(idx)?;
        let id = t.get("id").and_then(|v| v.as_str())?.to_string();
        if let Some(hit) = self.thumbs.get(&id) {
            return hit.clone();
        }
        let tex = themes::resolve_thumb_path(&self.resources_dir, &self.profile.themes_dir(), t)
            .and_then(|p| decode_thumb_image(&p, 380))
            .map(|img| ctx.load_texture(format!("sw_{}", id), img, TextureOptions::LINEAR));
        self.thumbs.insert(id, tex.clone());
        tex
    }
}

impl eframe::App for SwitcherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.focus_frames = self.focus_frames.saturating_add(1);

        // Close on Escape or when user clicks outside after initial show
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        let focused = ctx.input(|i| i.focused);
        if esc || (self.focus_frames > 12 && !focused) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if ctx.input(|i| i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::D)) {
            self.step(1);
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::A)) {
            self.step(-1);
        }
        let wheel = ctx.input(|i| i.raw_scroll_delta.y);
        if wheel.abs() > 12.0 {
            self.step(if wheel > 0.0 { -1 } else { 1 });
        }
        if ctx.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Space)) {
            self.apply_selected();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        // Smooth spring interpolation toward selected_idx
        let target = self.selected_idx as f32;
        self.scroll_pos += (target - self.scroll_pos) * 0.25;
        if (target - self.scroll_pos).abs() > 0.01 {
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(15, 20, 30, 242))
                    .stroke(Stroke::new(
                        1.5_f32,
                        Color32::from_rgba_unmultiplied(56, 189, 248, 120),
                    ))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(self.i18n.ui_or("switcherTitle", "Theme Switcher"))
                            .size(16.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("←/→ Browse · Enter Apply · Esc Close")
                                .size(11.5)
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                    });
                });

                ui.add_space(12.0);

                // 5-Card Carousel Row
                let n = self.items.len();
                let mut clicked_offset: Option<isize> = None;
                ui.horizontal_centered(|ui| {
                    ui.add_space(8.0);
                    for offset in -2isize..=2isize {
                        if n == 0 {
                            break;
                        }
                        let idx =
                            ((self.selected_idx as isize) + offset).rem_euclid(n as isize) as usize;
                        let is_center = offset == 0;
                        let w: f32 = if is_center {
                            250.0
                        } else if offset.abs() == 1 {
                            170.0
                        } else {
                            125.0
                        };
                        let h = (w * 0.5625_f32).round();
                        let tex = self.load_thumb(ctx, idx);
                        let item = &self.items[idx];
                        let tid = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let raw_name = item.get("name").and_then(|v| v.as_str()).unwrap_or(tid);
                        let name = self.i18n.theme_name(tid, raw_name);

                        let frame_resp = Frame::new()
                            .fill(if is_center {
                                Color32::from_rgb(24, 38, 58)
                            } else {
                                Color32::from_rgb(20, 26, 38)
                            })
                            .stroke(if is_center {
                                Stroke::new(2.0_f32, Color32::from_rgb(56, 189, 248))
                            } else {
                                Stroke::new(1.0_f32, Color32::from_rgb(45, 55, 72))
                            })
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_width(w);
                                let (rect, r) =
                                    ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
                                if let Some(ref tx) = tex {
                                    ui.painter().image(
                                        tx.id(),
                                        rect,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                } else {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(6),
                                        Color32::from_rgb(30, 41, 59),
                                    );
                                }
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(name)
                                        .size(if is_center { 13.5 } else { 11.5 })
                                        .strong()
                                        .color(if is_center {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgb(180, 192, 210)
                                        }),
                                );
                                r
                            });
                        if frame_resp.inner.clicked() {
                            clicked_offset = Some(offset);
                        }
                        ui.add_space(8.0);
                    }
                });

                if let Some(off) = clicked_offset {
                    if off == 0 {
                        self.apply_selected();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        self.step(off);
                    }
                }

                ui.add_space(12.0);
                // Bottom Transition Style Pills
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Transition:").size(12.0).weak());
                    for s in ["grow", "fade", "wipe", "outer", "wave", "none"] {
                        if ui.selectable_label(self.transition_style == s, s).clicked() {
                            self.transition_style = s.to_string();
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(RichText::new("Apply").strong()).clicked() {
                            self.apply_selected();
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
            });
    }
}

pub fn run_switcher_window(resources_dir: PathBuf) -> Result<(), String> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("DiyarDesk Switcher")
        .with_inner_size([960.0, 310.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_resizable(false);
    let opts = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "DiyarDesk Switcher",
        opts,
        Box::new(move |cc| Ok(Box::new(SwitcherApp::new(cc, resources_dir.clone())))),
    )
    .map_err(|e| format!("eframe Switcher error: {}", e))
}
