//! Desktop shell cards (Ambxst / ML4W / Caelestia) in the Settings Themes catalog: a card per
//! shell painted in its current palette, and a side panel with an on/off switch plus every
//! option the shell reads from settings. Shells load their options once at start-up, so a
//! change to a running shell triggers a debounced `restart` through the daemon.

use super::*;
use crate::shells::launcher::LAUNCHER_KEY_PRESETS;
use crate::shells::palettes::{
    AmbxstPalette, CaelestiaPalette, Ml4wPalette, AMBXST_PRESETS, CAELESTIA_SCHEMES, ML4W_SCHEMES,
};
use crate::shells::workspace::{WS_HOTKEY_PRESETS, WS_TRANSITION_STYLES};

const RESTART_DEBOUNCE: Duration = Duration::from_millis(700);

/// Bar layout drawn on the card / panel art.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ShellLayout {
    /// Full-width top bar with a centre notch (Ambxst).
    TopNotch,
    /// Floating top bar plus bottom dock (ML4W).
    FloatingDock,
    /// Vertical left bar plus dashboard card (Caelestia).
    LeftRail,
}

/// One user-facing option of a shell, stored in `settings.extra[key]`.
#[derive(Clone, Copy, Debug)]
pub(super) enum ShellOpt {
    Section(&'static str, &'static str),
    Choice {
        key: &'static str,
        label: (&'static str, &'static str),
        choices: &'static [(&'static str, &'static str)],
        default: &'static str,
    },
    /// Percentage slider over a `0..1` float.
    Percent {
        key: &'static str,
        label: (&'static str, &'static str),
        min: f64,
        max: f64,
        default: f64,
    },
    /// Integer pixel slider.
    Pixels {
        key: &'static str,
        label: (&'static str, &'static str),
        min: i64,
        max: i64,
        default: i64,
    },
    Toggle {
        key: &'static str,
        label: (&'static str, &'static str),
        tip: &'static str,
        default: bool,
    },
}

pub(super) struct ShellSpec {
    pub id: &'static str,
    pub glyph: &'static str,
    pub name: (&'static str, &'static str),
    pub desc: (&'static str, &'static str),
    pub pill: (&'static str, &'static str),
    pub tip: &'static str,
    pub layout: ShellLayout,
    /// `settings.extra` key of the palette choice that colours the card art.
    pub palette_key: &'static str,
    pub palette_default: &'static str,
    pub options: &'static [ShellOpt],
}

const SEC_LOOK: ShellOpt = ShellOpt::Section("shellAppearance", "Appearance");
const SEC_WINDOWS: ShellOpt = ShellOpt::Section("shellWindowsTitle", "Windows & taskbar");
const SEC_DOCK: ShellOpt = ShellOpt::Section("shellDockTitle", "App dock");

const fn show_dock(key: &'static str, default: bool) -> ShellOpt {
    ShellOpt::Toggle {
        key,
        label: ("shellShowDock", "Show app dock"),
        tip: "shellShowDockTitle",
        default,
    }
}
const fn dock_autohide(key: &'static str) -> ShellOpt {
    ShellOpt::Toggle {
        key,
        label: ("shellDockAutohide", "Auto-hide dock"),
        tip: "",
        default: false,
    }
}
const fn dock_smart_hide(key: &'static str) -> ShellOpt {
    ShellOpt::Toggle {
        key,
        label: ("shellDockSmartHide", "Hide dock when a window covers it"),
        tip: "",
        default: true,
    }
}

const fn hide_taskbar(key: &'static str) -> ShellOpt {
    ShellOpt::Toggle {
        key,
        label: ("shellHideTaskbar", "Hide Windows taskbar"),
        tip: "shellHideTaskbarTitle",
        default: false,
    }
}
const fn launcher_key(key: &'static str) -> ShellOpt {
    ShellOpt::Choice {
        key,
        label: ("shellLauncherKey", "Launcher shortcut"),
        choices: LAUNCHER_KEY_PRESETS,
        default: "alt",
    }
}
const fn hypr_gaps(key: &'static str) -> ShellOpt {
    ShellOpt::Toggle {
        key,
        label: ("shellHyprGaps", "HyprGaps window gaps"),
        tip: "shellHyprGapsTitle",
        default: false,
    }
}
const fn auto_tile(key: &'static str) -> ShellOpt {
    ShellOpt::Toggle {
        key,
        label: ("shellAutoTile", "Auto-tile windows"),
        tip: "shellAutoTileTitle",
        default: false,
    }
}
const fn blue_light(key: &'static str) -> ShellOpt {
    ShellOpt::Toggle {
        key,
        label: ("shellBlueLight", "Blue light filter"),
        tip: "shellBlueLightTitle",
        default: false,
    }
}
const fn outer_gap(key: &'static str) -> ShellOpt {
    ShellOpt::Pixels {
        key,
        label: ("shellOuterGap", "Outer gap"),
        min: 0,
        max: 48,
        default: 14,
    }
}
const fn inner_gap(key: &'static str) -> ShellOpt {
    ShellOpt::Pixels {
        key,
        label: ("shellInnerGap", "Inner gap"),
        min: 0,
        max: 32,
        default: 10,
    }
}
const fn ws_hotkey(key: &'static str) -> ShellOpt {
    ShellOpt::Choice {
        key,
        label: ("caelestiaWsHotkeyLabel", "Workspace"),
        choices: WS_HOTKEY_PRESETS,
        default: "alt",
    }
}
const fn ws_transition(key: &'static str) -> ShellOpt {
    ShellOpt::Choice {
        key,
        label: ("shellWsTransition", "Workspace transition"),
        choices: WS_TRANSITION_STYLES,
        default: "slide",
    }
}

pub(super) const SHELLS: [ShellSpec; 3] = [
    ShellSpec {
        id: "ambxst",
        glyph: "✦",
        name: ("ambxstShell", "Ambxst Shell"),
        desc: ("ambxstBannerDesc", ""),
        pill: ("ambxstPillLinux", "Notch · Presets"),
        tip: "ambxstShellTitle",
        layout: ShellLayout::TopNotch,
        palette_key: "ambxstPreset",
        palette_default: "ambxst",
        options: &[
            SEC_LOOK,
            ShellOpt::Choice {
                key: "ambxstPreset",
                label: ("ambxstPresetLabel", "Preset"),
                choices: AMBXST_PRESETS,
                default: "ambxst",
            },
            ShellOpt::Percent {
                key: "ambxstOpacity",
                label: ("shellOpacity", "Bar opacity"),
                min: 0.25,
                max: 1.0,
                default: 0.94,
            },
            ShellOpt::Toggle {
                key: "ambxstOled",
                label: ("shellOled", "OLED black"),
                tip: "",
                default: false,
            },
            ShellOpt::Toggle {
                key: "ambxstLightMode",
                label: ("shellLightMode", "Light mode"),
                tip: "",
                default: false,
            },
            ShellOpt::Toggle {
                key: "ambxstUse12h",
                label: ("shell12h", "12-hour clock"),
                tip: "",
                default: false,
            },
            SEC_WINDOWS,
            launcher_key("ambxstLauncherKey"),
            ws_hotkey("ambxstWsHotkey"),
            ws_transition("ambxstWsTransition"),
            hide_taskbar("ambxstHideTaskbar"),
            hypr_gaps("ambxstHyprGaps"),
            auto_tile("ambxstHyprAutoTile"),
            blue_light("ambxstBlueLight"),
            SEC_DOCK,
            show_dock("ambxstShowDock", true),
            dock_autohide("ambxstDockAutohide"),
            dock_smart_hide("ambxstDockSmartHide"),
        ],
    },
    ShellSpec {
        id: "ml4w",
        glyph: "◈",
        name: ("ml4wShell", "ML4W Shell"),
        desc: ("ml4wBannerDesc", ""),
        pill: ("ml4wPillLinux", "Glass Rice · Shell"),
        tip: "ml4wShellTitle",
        layout: ShellLayout::FloatingDock,
        palette_key: "ml4wScheme",
        palette_default: "ml4w",
        options: &[
            SEC_LOOK,
            ShellOpt::Choice {
                key: "ml4wScheme",
                label: ("ml4wSchemeLabel", "Palette"),
                choices: ML4W_SCHEMES,
                default: "ml4w",
            },
            ShellOpt::Percent {
                key: "ml4wOpacity",
                label: ("shellOpacity", "Bar opacity"),
                min: 0.25,
                max: 1.0,
                default: 0.88,
            },
            SEC_WINDOWS,
            launcher_key("ml4wLauncherKey"),
            ws_hotkey("ml4wWsHotkey"),
            ws_transition("ml4wWsTransition"),
            hide_taskbar("ml4wHideTaskbar"),
            hypr_gaps("ml4wHyprGaps"),
            auto_tile("ml4wHyprAutoTile"),
            outer_gap("ml4wHyprOuterGap"),
            inner_gap("ml4wHyprInnerGap"),
            blue_light("ml4wBlueLight"),
            SEC_DOCK,
            show_dock("ml4wShowDock", true),
            dock_autohide("ml4wDockAutohide"),
            dock_smart_hide("ml4wDockSmartHide"),
        ],
    },
    ShellSpec {
        id: "caelestia",
        glyph: "✿",
        name: ("caelestiaShell", "Caelestia Shell"),
        desc: ("caelestiaBannerDesc", ""),
        pill: ("caelestiaPillLinux", "Linux Rice · Shell"),
        tip: "caelestiaShellTitle",
        layout: ShellLayout::LeftRail,
        palette_key: "caelestiaScheme",
        palette_default: "caelestia",
        options: &[
            SEC_LOOK,
            ShellOpt::Choice {
                key: "caelestiaScheme",
                label: ("caelestiaSchemeLabel", "Palette"),
                choices: CAELESTIA_SCHEMES,
                default: "caelestia",
            },
            SEC_WINDOWS,
            launcher_key("caelestiaLauncherKey"),
            ws_hotkey("caelestiaWsHotkey"),
            ws_transition("caelestiaWsTransition"),
            hide_taskbar("caelestiaHideTaskbar"),
            hypr_gaps("caelestiaHyprGaps"),
            auto_tile("caelestiaHyprAutoTile"),
            outer_gap("caelestiaHyprOuterGap"),
            inner_gap("caelestiaHyprInnerGap"),
            SEC_DOCK,
            show_dock("caelestiaShowDock", false),
            dock_autohide("caelestiaDockAutohide"),
            dock_smart_hide("caelestiaDockSmartHide"),
        ],
    },
];

/// Colours used to paint a shell's art: (desktop backdrop, bar/panel, accent, text).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ShellColors {
    pub backdrop: Color32,
    pub panel: Color32,
    pub accent: Color32,
    pub text: Color32,
}

/// Seed used by "dynamic" palettes when no wallpaper colour is known.
const SEED: Color32 = Color32::from_rgb(56, 189, 248);

pub(super) fn shell_colors(
    spec: &ShellSpec,
    palette_id: &str,
    oled: bool,
    light: bool,
) -> ShellColors {
    match spec.layout {
        ShellLayout::TopNotch => {
            let p = AmbxstPalette::resolve(palette_id, SEED, oled, light);
            ShellColors {
                backdrop: p.bg_base,
                panel: p.bg_elevated,
                accent: p.accent,
                text: p.text,
            }
        }
        ShellLayout::FloatingDock => {
            let p = Ml4wPalette::get_by_id(palette_id, SEED);
            ShellColors {
                backdrop: p.bg_base,
                panel: p.bg_elevated,
                accent: p.accent,
                text: p.text,
            }
        }
        ShellLayout::LeftRail => {
            let p = CaelestiaPalette::get_by_id(palette_id, SEED);
            ShellColors {
                backdrop: p.surface_lowest,
                panel: p.surface_container,
                accent: p.primary,
                text: p.on_surface,
            }
        }
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Paints a miniature desktop with the shell's bar layout into `r`.
pub(super) fn paint_shell_art(
    painter: &egui::Painter,
    r: Rect,
    layout: ShellLayout,
    c: ShellColors,
) {
    let rad = CornerRadius::same(6);
    let w = r.width();
    let h = r.height();
    // Desktop backdrop: base colour with two soft accent glows.
    painter.rect_filled(r, rad, mix(c.backdrop, Color32::BLACK, 0.15));
    let glow = |cx: f32, cy: f32, rr: f32, a: u8| {
        for i in 0..6 {
            let k = 1.0 - i as f32 / 6.0;
            painter.circle_filled(
                Pos2::new(r.left() + w * cx, r.top() + h * cy),
                rr * w * k,
                Color32::from_rgba_unmultiplied(c.accent.r(), c.accent.g(), c.accent.b(), a / 6),
            );
        }
    };
    glow(0.78, 0.30, 0.30, 70);
    glow(0.25, 0.85, 0.22, 50);

    let px = |fx: f32, fy: f32| Pos2::new(r.left() + w * fx, r.top() + h * fy);
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(px(x0, y0), px(x1, y1));
    let dim_text = Color32::from_rgba_unmultiplied(c.text.r(), c.text.g(), c.text.b(), 150);
    let card = |rr: Rect| {
        painter.rect_filled(rr, CornerRadius::same(5), c.panel);
        let line = |fy: f32, fw: f32, col: Color32| {
            let y = rr.top() + rr.height() * fy;
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(rr.left() + rr.width() * 0.1, y),
                    Vec2::new(rr.width() * fw, (rr.height() * 0.08).max(2.0)),
                ),
                CornerRadius::same(2),
                col,
            );
        };
        line(0.18, 0.45, c.accent);
        line(0.42, 0.75, dim_text);
        line(0.62, 0.6, dim_text);
    };

    match layout {
        ShellLayout::TopNotch => {
            painter.rect_filled(rect(0.0, 0.0, 1.0, 0.10), CornerRadius::ZERO, c.panel);
            for i in 0..5 {
                let col = if i == 0 { c.accent } else { dim_text };
                painter.circle_filled(px(0.05 + i as f32 * 0.035, 0.05), h * 0.018, col);
            }
            let notch = rect(0.36, 0.0, 0.64, 0.15);
            painter.rect_filled(
                notch,
                CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 10,
                    se: 10,
                },
                mix(c.panel, Color32::BLACK, 0.35),
            );
            painter.rect_filled(
                rect(0.44, 0.055, 0.56, 0.085),
                CornerRadius::same(3),
                c.accent,
            );
            painter.rect_filled(
                rect(0.84, 0.035, 0.96, 0.065),
                CornerRadius::same(2),
                dim_text,
            );
            card(rect(0.05, 0.58, 0.32, 0.9));
        }
        ShellLayout::FloatingDock => {
            painter.rect_filled(rect(0.03, 0.04, 0.97, 0.14), CornerRadius::same(8), c.panel);
            painter.circle_filled(px(0.07, 0.09), h * 0.022, c.accent);
            painter.rect_filled(
                rect(0.42, 0.075, 0.58, 0.105),
                CornerRadius::same(3),
                dim_text,
            );
            painter.rect_filled(
                rect(0.85, 0.075, 0.94, 0.105),
                CornerRadius::same(3),
                c.accent,
            );
            let dock = rect(0.3, 0.82, 0.7, 0.95);
            painter.rect_filled(dock, CornerRadius::same(8), c.panel);
            for i in 0..5 {
                let x = 0.335 + i as f32 * 0.07;
                let col = if i == 2 {
                    c.accent
                } else {
                    mix(c.panel, c.text, 0.35)
                };
                painter.rect_filled(rect(x, 0.845, x + 0.05, 0.925), CornerRadius::same(3), col);
            }
            card(rect(0.66, 0.24, 0.94, 0.56));
        }
        ShellLayout::LeftRail => {
            painter.rect_filled(
                rect(0.0, 0.0, 0.075, 1.0),
                CornerRadius {
                    nw: 6,
                    ne: 0,
                    sw: 6,
                    se: 0,
                },
                c.panel,
            );
            painter.circle_filled(px(0.0375, 0.08), h * 0.03, c.accent);
            for i in 0..5 {
                let col = if i == 1 { c.accent } else { dim_text };
                painter.circle_filled(px(0.0375, 0.25 + i as f32 * 0.09), h * 0.018, col);
            }
            painter.circle_filled(px(0.0375, 0.92), h * 0.022, dim_text);
            card(rect(0.58, 0.12, 0.94, 0.5));
            card(rect(0.58, 0.56, 0.94, 0.88));
        }
    }
}

impl SettingsApp {
    pub(super) fn shell_is_active(&self, id: &str) -> bool {
        self.active_shell.as_deref() == Some(id)
    }

    fn extra_bool(&self, key: &str, default: bool) -> bool {
        self.settings
            .extra
            .get(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(default)
    }

    fn extra_str(&self, key: &str, default: &str) -> String {
        self.settings
            .extra
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or(default)
            .to_string()
    }

    pub(super) fn shell_search_text(&self, spec: &ShellSpec) -> String {
        format!(
            "{} {} {} {} shell kabuk",
            spec.id,
            self.i18n.ui_or(spec.name.0, spec.name.1),
            self.i18n.ui_or(spec.desc.0, spec.desc.1),
            self.i18n.ui_or("desktopShellsTitle", "Desktop Shells"),
        )
        .to_lowercase()
    }

    fn colors_for(&self, spec: &ShellSpec) -> ShellColors {
        let pal = self.extra_str(spec.palette_key, spec.palette_default);
        let (oled, light) = if spec.layout == ShellLayout::TopNotch {
            (
                self.extra_bool("ambxstOled", false),
                self.extra_bool("ambxstLightMode", false),
            )
        } else {
            (false, false)
        };
        shell_colors(spec, &pal, oled, light)
    }

    pub(super) fn paint_shell_card(
        &self,
        ui: &egui::Ui,
        rect: Rect,
        img_h: f32,
        spec: &ShellSpec,
        selected: bool,
        hovered: bool,
    ) {
        let title = format!(
            "{} {}",
            spec.glyph,
            self.i18n.ui_or(spec.name.0, spec.name.1)
        );
        // Frame, title and selection badge come from the regular theme card.
        self.paint_theme_card(ui, rect, img_h, &title, None, selected, hovered);
        let img_rect = Rect::from_min_size(
            rect.min + Vec2::splat(5.0),
            Vec2::new(rect.width() - 10.0, img_h - 5.0),
        );
        let painter = ui.painter_at(img_rect);
        paint_shell_art(&painter, img_rect, spec.layout, self.colors_for(spec));
        if hovered && !selected {
            painter.rect_filled(img_rect, 0.0, Color32::from_white_alpha(14));
        }
        // Status pill: ON (green) when running, otherwise a neutral "shell" badge.
        let active = self.shell_is_active(spec.id);
        let (txt, fill, fg) = if active {
            (
                format!("● {}", self.i18n.ui_or("shellActiveBadge", "On")),
                Color32::from_rgb(22, 163, 74),
                Color32::WHITE,
            )
        } else {
            (
                self.i18n.ui_or("desktopShellsTitle", "Desktop Shells"),
                Color32::from_rgba_unmultiplied(15, 23, 42, 200),
                Color32::from_rgb(226, 232, 240),
            )
        };
        let galley = ui.fonts(|f| f.layout_no_wrap(txt, FontId::proportional(10.5), fg));
        let pill = Rect::from_min_size(
            img_rect.left_bottom() + Vec2::new(6.0, -galley.size().y - 10.0),
            galley.size() + Vec2::new(12.0, 5.0),
        );
        painter.rect_filled(pill, CornerRadius::same(8), fill);
        painter.galley(pill.min + Vec2::new(6.0, 2.5), galley, fg);
        if selected {
            // Re-draw the ✓ badge above the art.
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
    }

    /// Turns `spec` on or off through the daemon (only one shell runs at a time).
    pub(super) fn set_shell_enabled(&mut self, spec: &ShellSpec, on: bool) {
        let label = self.i18n.ui_or(spec.name.0, spec.name.1);
        let action = if on { "on" } else { "off" };
        match self.ipc_call(json!({ "cmd": spec.id, "action": action })) {
            Some(resp) => {
                let now_on = resp.get("active").and_then(|v| v.as_bool()).unwrap_or(on);
                self.active_shell = now_on.then(|| spec.id.to_string());
                for other in SHELLS.iter() {
                    self.settings.extra.insert(
                        format!("{}Enabled", other.id),
                        json!(now_on && other.id == spec.id),
                    );
                }
                self.shell_restart_due = None;
                self.show_toast(format!("{} {}", label, if now_on { "✓" } else { "✕" }));
            }
            None => self.show_toast(self.i18n.ui_or("daemonOffline", "DiyarDesk is not running")),
        }
    }

    fn set_shell_option(&mut self, spec: &ShellSpec, key: &str, val: Value) {
        self.settings.extra.insert(key.to_string(), val.clone());
        self.mark_settings_dirty();
        self.ipc
            .fire(json!({ "cmd": "set-setting", "key": key, "value": val }));
        if self.shell_is_active(spec.id) {
            self.shell_restart_due = Some((spec.id, Instant::now() + RESTART_DEBOUNCE));
        }
    }

    /// Fires the debounced relaunch once option edits have settled.
    pub(super) fn tick_shell_restart(&mut self, ctx: &egui::Context) {
        if let Some((id, due)) = self.shell_restart_due {
            let now = Instant::now();
            if now >= due {
                self.shell_restart_due = None;
                if self.shell_is_active(id) {
                    self.ipc.fire(json!({ "cmd": id, "action": "restart" }));
                }
            } else {
                ctx.request_repaint_after(due - now);
            }
        }
    }

    pub(super) fn render_shell_panel(&mut self, ui: &mut egui::Ui, spec: &ShellSpec) {
        let name = format!(
            "{} {}",
            spec.glyph,
            self.i18n.ui_or(spec.name.0, spec.name.1)
        );
        let active = self.shell_is_active(spec.id);

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (lbl, fill, fg) = if active {
                    (
                        self.i18n.ui_or("shellDisable", "Turn off"),
                        Color32::from_rgb(51, 65, 85),
                        Color32::WHITE,
                    )
                } else {
                    (
                        self.i18n.ui_or("shellEnable", "Turn on"),
                        self.accent(),
                        Color32::from_rgb(8, 47, 73),
                    )
                };
                let btn = egui::Button::new(RichText::new(lbl).strong().color(fg))
                    .fill(fill)
                    .min_size(Vec2::new(110.0, 28.0));
                if ui
                    .add(btn)
                    .on_hover_text(self.i18n.ui_or(spec.tip, ""))
                    .clicked()
                {
                    self.set_shell_enabled(spec, !active);
                }
                if active {
                    ui.label(
                        RichText::new(format!("● {}", self.i18n.ui_or("shellActiveBadge", "On")))
                            .color(Color32::from_rgb(74, 222, 128))
                            .strong(),
                    );
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&name).size(19.0).strong()).truncate());
                    ui.label(
                        RichText::new(self.i18n.ui_or(spec.pill.0, spec.pill.1))
                            .size(11.0)
                            .color(self.accent()),
                    );
                });
            });
        });
        let desc = self.i18n.ui_or(spec.desc.0, spec.desc.1);
        if !desc.is_empty() {
            ui.add(
                egui::Label::new(RichText::new(desc).size(12.5).color(self.muted_text())).wrap(),
            );
        }
        ui.add_space(8.0);

        // Large art preview in the current palette.
        let avail = ui.available_size();
        let w = avail.x.min((avail.y * 0.42) * 16.0 / 9.0).max(160.0);
        let h = w * 9.0 / 16.0;
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
            let painter = ui.painter_at(r);
            paint_shell_art(&painter, r, spec.layout, self.colors_for(spec));
        });
        ui.add_space(4.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(self.i18n.ui_or(
                    "shellRestartNote",
                    "Changes apply right away; a running shell restarts briefly.",
                ))
                .size(11.5)
                .color(self.muted_text()),
            );
        });
        ui.add_space(8.0);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for opt in spec.options {
                    self.render_shell_option(ui, spec, opt);
                }
                ui.add_space(8.0);
            });
    }

    fn render_shell_option(&mut self, ui: &mut egui::Ui, spec: &ShellSpec, opt: &ShellOpt) {
        let row =
            |ui: &mut egui::Ui, label: String, tip: String, add: &mut dyn FnMut(&mut egui::Ui)| {
                ui.horizontal(|ui| {
                    let resp = ui.label(label);
                    if !tip.is_empty() {
                        resp.on_hover_text(tip);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        add(ui)
                    });
                });
            };
        match *opt {
            ShellOpt::Section(key, fb) => {
                ui.add_space(6.0);
                ui.label(RichText::new(self.i18n.ui_or(key, fb)).strong().size(13.5));
                ui.add_space(2.0);
            }
            ShellOpt::Choice {
                key,
                label,
                choices,
                default,
            } => {
                let cur = self.extra_str(key, default);
                let cur_name = choices
                    .iter()
                    .find(|(id, _)| *id == cur)
                    .map(|(_, n)| *n)
                    .unwrap_or(cur.as_str())
                    .to_string();
                let mut picked: Option<&'static str> = None;
                row(
                    ui,
                    self.i18n.ui_or(label.0, label.1),
                    String::new(),
                    &mut |ui| {
                        egui::ComboBox::from_id_salt(("shell_opt", key))
                            .selected_text(&cur_name)
                            .width(200.0)
                            .show_ui(ui, |ui| {
                                for &(id, n) in choices {
                                    if ui.selectable_label(id == cur, n).clicked() {
                                        picked = Some(id);
                                    }
                                }
                            });
                    },
                );
                if let Some(id) = picked {
                    if id != cur {
                        self.set_shell_option(spec, key, json!(id));
                    }
                }
            }
            ShellOpt::Percent {
                key,
                label,
                min,
                max,
                default,
            } => {
                let mut v = self
                    .settings
                    .extra
                    .get(key)
                    .and_then(|x| x.as_f64())
                    .unwrap_or(default)
                    .clamp(min, max);
                let mut changed = false;
                row(
                    ui,
                    self.i18n.ui_or(label.0, label.1),
                    String::new(),
                    &mut |ui| {
                        ui.label(format!("{:.0}%", v * 100.0));
                        changed = ui
                            .add(egui::Slider::new(&mut v, min..=max).show_value(false))
                            .changed();
                    },
                );
                if changed {
                    self.set_shell_option(spec, key, json!((v * 100.0).round() / 100.0));
                }
            }
            ShellOpt::Pixels {
                key,
                label,
                min,
                max,
                default,
            } => {
                let mut v = self
                    .settings
                    .extra
                    .get(key)
                    .and_then(|x| x.as_i64())
                    .unwrap_or(default)
                    .clamp(min, max);
                let mut changed = false;
                row(
                    ui,
                    self.i18n.ui_or(label.0, label.1),
                    String::new(),
                    &mut |ui| {
                        ui.label(format!("{} px", v));
                        changed = ui
                            .add(egui::Slider::new(&mut v, min..=max).show_value(false))
                            .changed();
                    },
                );
                if changed {
                    self.set_shell_option(spec, key, json!(v));
                }
            }
            ShellOpt::Toggle {
                key,
                label,
                tip,
                default,
            } => {
                let mut on = self.extra_bool(key, default);
                let tip_text = if tip.is_empty() {
                    String::new()
                } else {
                    self.i18n.ui_or(tip, "")
                };
                let resp = ui.checkbox(&mut on, self.i18n.ui_or(label.0, label.1));
                let resp = if tip_text.is_empty() {
                    resp
                } else {
                    resp.on_hover_text(tip_text)
                };
                if resp.changed() {
                    self.set_shell_option(spec, key, json!(on));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_specs_are_unique_and_palette_defaults_exist() {
        let mut ids: Vec<&str> = SHELLS.iter().map(|s| s.id).collect();
        ids.dedup();
        assert_eq!(ids, ["ambxst", "ml4w", "caelestia"]);
        for spec in SHELLS.iter() {
            let mut keys = Vec::new();
            for opt in spec.options {
                let key = match *opt {
                    ShellOpt::Section(..) => continue,
                    ShellOpt::Choice {
                        key,
                        choices,
                        default,
                        ..
                    } => {
                        assert!(
                            choices.iter().any(|(id, _)| *id == default),
                            "{key}: default {default} not among choices"
                        );
                        key
                    }
                    ShellOpt::Percent {
                        key,
                        min,
                        max,
                        default,
                        ..
                    } => {
                        assert!(min < max && (min..=max).contains(&default), "{key}");
                        key
                    }
                    ShellOpt::Pixels {
                        key,
                        min,
                        max,
                        default,
                        ..
                    } => {
                        assert!(min < max && (min..=max).contains(&default), "{key}");
                        key
                    }
                    ShellOpt::Toggle { key, .. } => key,
                };
                // Every option key is namespaced by its shell, matching what the shell reads.
                assert!(
                    key.starts_with(spec.id),
                    "{key} not namespaced by {}",
                    spec.id
                );
                assert!(!keys.contains(&key), "duplicate option {key}");
                keys.push(key);
            }
            assert!(keys.contains(&spec.palette_key));
            assert!(keys.iter().any(|k| k.ends_with("HideTaskbar")));
        }
    }

    #[test]
    fn every_option_key_is_read_by_its_shell() {
        let sources = [
            ("ambxst", include_str!("../shells/ambxst.rs")),
            ("ml4w", include_str!("../shells/ml4w.rs")),
            ("caelestia", include_str!("../shells/caelestia.rs")),
        ];
        for spec in SHELLS.iter() {
            let src = sources.iter().find(|(id, _)| *id == spec.id).unwrap().1;
            for opt in spec.options {
                let key = match *opt {
                    ShellOpt::Section(..) => continue,
                    ShellOpt::Choice { key, .. }
                    | ShellOpt::Percent { key, .. }
                    | ShellOpt::Pixels { key, .. }
                    | ShellOpt::Toggle { key, .. } => key,
                };
                assert!(
                    src.contains(&format!("\"{key}\"")),
                    "{} shell never reads {key}: the option would do nothing",
                    spec.id
                );
            }
        }
    }

    /// Spec labels are looked up indirectly (not as a literal key argument), so check them here.
    #[test]
    fn every_shell_label_key_exists_in_all_eight_languages() {
        let mut keys: Vec<&str> = Vec::new();
        for spec in SHELLS.iter() {
            keys.extend([spec.name.0, spec.desc.0, spec.pill.0, spec.tip]);
            for opt in spec.options {
                match *opt {
                    ShellOpt::Section(k, _) => keys.push(k),
                    ShellOpt::Choice { label, .. }
                    | ShellOpt::Percent { label, .. }
                    | ShellOpt::Pixels { label, .. } => keys.push(label.0),
                    ShellOpt::Toggle { label, tip, .. } => {
                        keys.push(label.0);
                        if !tip.is_empty() {
                            keys.push(tip);
                        }
                    }
                }
            }
        }
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/i18n");
        for lang in ["en", "tr", "de", "fr", "ja", "ko", "zh-CN", "zh-TW"] {
            let raw = std::fs::read_to_string(dir.join(format!("{lang}.json"))).unwrap();
            let doc: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap();
            for k in &keys {
                assert!(
                    doc["ui"].get(*k).is_some() || doc["host"].get(*k).is_some(),
                    "{lang}.json is missing ui key {k}"
                );
            }
        }
    }

    #[test]
    fn card_art_follows_the_selected_palette() {
        let amb = &SHELLS[0];
        let a = shell_colors(amb, "ambxst", false, false);
        let b = shell_colors(amb, "gruvbox_light", false, false);
        assert_ne!(a, b);
        for spec in SHELLS.iter() {
            let c = shell_colors(spec, spec.palette_default, false, false);
            assert_ne!(c.accent, c.panel, "{}: accent must stand out", spec.id);
        }
    }
}
