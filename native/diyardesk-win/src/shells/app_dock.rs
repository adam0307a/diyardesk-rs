//! Bottom app dock shared by the ML4W and Ambxst shells (the nwg-dock of an ML4W Hyprland
//! setup): pinned apps first, then the other open windows, with a running indicator under each
//! icon. Click opens / focuses / minimises, right click pins, unpins or closes.
//!
//! It can hide itself: always (`autohide`) or only while an app window covers it
//! (`smart_hide`); a thin strip at the bottom edge brings it back on hover.

use crate::shells::icons;
use crate::shells::launcher::{shell_execute_open, AppIconCache};
use crate::shells::sys::{
    activate_or_minimize, app_window_overlaps, close_window, primary_monitor, primary_work_area,
    window_rect, RunningWindow,
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Id, Order, Pos2, Rect, Sense, Stroke, StrokeKind,
    Vec2,
};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::RECT;

const ITEM: f32 = 40.0;
const GAP: f32 = 4.0;
const PAD: f32 = 8.0;
const DIVIDER: f32 = 11.0;
const HEIGHT: f32 = 54.0;
const MARGIN_BOTTOM: f32 = 8.0;
const RADIUS: u8 = 16;
/// The handle left at the bottom edge while the dock is hidden (hover it to bring the dock
/// back), like a phone's home indicator.
const HANDLE_W: f32 = 132.0;
const HANDLE_H: f32 = 5.0;
const HIDE_DELAY: Duration = Duration::from_millis(900);
const OCCLUSION_POLL: Duration = Duration::from_millis(500);

/// One pinned app: shown name and what to launch (an exe path or a name on `PATH`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedApp {
    pub name: String,
    pub path: String,
}

/// Reads the pinned list stored as `Name|Path;Name|Path` (the format the earlier C# host
/// used, so existing settings carry over). Empty means the default set.
pub fn parse_pinned(raw: &str) -> Vec<PinnedApp> {
    if raw.trim().is_empty() {
        return [
            ("File Explorer", "explorer.exe"),
            ("PowerShell", "powershell.exe"),
            ("Notepad", "notepad.exe"),
        ]
        .iter()
        .map(|(n, p)| PinnedApp {
            name: (*n).into(),
            path: (*p).into(),
        })
        .collect();
    }
    raw.split(['\n', ';'])
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|line| match line.split_once('|') {
            Some((n, p)) if !n.trim().is_empty() => PinnedApp {
                name: n.trim().into(),
                path: p.trim().into(),
            },
            _ => PinnedApp {
                name: exe_stem(line),
                path: line.into(),
            },
        })
        .filter(|p| !p.path.is_empty())
        .collect()
}

pub fn serialize_pinned(list: &[PinnedApp]) -> String {
    list.iter()
        .map(|p| format!("{}|{}", p.name, p.path))
        .collect::<Vec<_>>()
        .join(";")
}

fn exe_stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn same_app(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || exe_stem(a).eq_ignore_ascii_case(&exe_stem(b))
}

/// Pins the app, or unpins it when it is already pinned.
pub fn toggle_pin(list: &mut Vec<PinnedApp>, path: &str, name: &str) {
    if let Some(i) = list.iter().position(|p| same_app(&p.path, path)) {
        list.remove(i);
    } else {
        let name = if name.trim().is_empty() {
            exe_stem(path)
        } else {
            name.trim().to_string()
        };
        list.push(PinnedApp {
            name,
            path: path.to_string(),
        });
    }
}

/// UWP windows all belong to `ApplicationFrameHost.exe`, which cannot be launched as the app.
fn pinnable(path: &str) -> bool {
    !path.is_empty() && !exe_stem(path).eq_ignore_ascii_case("ApplicationFrameHost")
}

#[derive(Clone, Debug)]
pub struct DockItem {
    pub title: String,
    pub launch: Option<String>,
    pub win: Option<RunningWindow>,
    pub pinned: bool,
}

/// Pinned apps (each with its open window, if any), then the remaining open windows.
pub fn build_items(pinned: &[PinnedApp], wins: &[RunningWindow]) -> Vec<DockItem> {
    let mut used = vec![false; wins.len()];
    let mut out = Vec::with_capacity(pinned.len() + wins.len());
    for p in pinned {
        let hit = wins.iter().enumerate().position(|(i, w)| {
            !used[i]
                && w.exe
                    .as_ref()
                    .is_some_and(|e| same_app(&e.to_string_lossy(), &p.path))
        });
        if let Some(i) = hit {
            used[i] = true;
        }
        out.push(DockItem {
            title: p.name.clone(),
            launch: Some(p.path.clone()),
            win: hit.map(|i| wins[i].clone()),
            pinned: true,
        });
    }
    for (i, w) in wins.iter().enumerate() {
        if !used[i] {
            out.push(DockItem {
                title: w.title.clone(),
                launch: w.exe.as_ref().map(|e| e.to_string_lossy().into_owned()),
                win: Some(w.clone()),
                pinned: false,
            });
        }
    }
    out
}

/// Width of the dock for `items` icons (launcher button, divider, icons).
pub fn dock_width(items: usize) -> f32 {
    let icons = if items == 0 {
        0.0
    } else {
        items as f32 * ITEM + (items - 1) as f32 * GAP
    };
    PAD * 2.0 + ITEM + if items > 0 { DIVIDER + icons } else { 0.0 }
}

#[derive(Clone, Copy, Debug)]
pub struct DockConfig {
    pub show: bool,
    pub autohide: bool,
    pub smart_hide: bool,
}

/// Colours from the shell's palette.
#[derive(Clone, Copy, Debug)]
pub struct DockStyle {
    pub bg: Color32,
    pub border: Color32,
    pub hover: Color32,
    pub accent: Color32,
    pub text: Color32,
    pub muted: Color32,
}

pub enum DockAction {
    OpenLauncher,
    /// The pinned list changed; store this (see [`serialize_pinned`]) in the shell's settings.
    PinnedChanged(String),
}

/// What the shell needs after drawing the dock: the rounded rectangles (rect, corner radius)
/// to keep in its window region, so they are shown and receive the mouse, and what the user
/// asked for.
#[derive(Default)]
pub struct DockFrame {
    pub region: Vec<(Rect, i32)>,
    pub action: Option<DockAction>,
}

struct DockMenu {
    item: DockItem,
    anchor: Pos2,
    opened: Instant,
}

pub struct AppDock {
    cfg: DockConfig,
    pinned: Vec<PinnedApp>,
    /// Last time the pointer was over the dock or its reveal strip.
    hovered_at: Option<Instant>,
    occluded: bool,
    last_occlusion: Option<Instant>,
    /// The app window that was active before the dock was clicked (the click may activate
    /// the shell itself), so a second click on it minimises it.
    last_app_fg: Option<isize>,
    menu: Option<DockMenu>,
}

impl AppDock {
    pub fn new(cfg: DockConfig, pinned_raw: &str) -> Self {
        Self {
            cfg,
            pinned: parse_pinned(pinned_raw),
            hovered_at: None,
            occluded: false,
            last_occlusion: None,
            last_app_fg: None,
            menu: None,
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        shell_hwnd: Option<isize>,
        wins: &[RunningWindow],
        icon_cache: &mut AppIconCache,
        style: &DockStyle,
    ) -> DockFrame {
        let mut frame = DockFrame::default();
        if !self.cfg.show {
            return frame;
        }
        if let Some(fg) = wins.iter().find(|w| w.is_foreground) {
            self.last_app_fg = Some(fg.hwnd);
        }
        let items = build_items(&self.pinned, wins);

        // Geometry in the shell window's logical points. The window is meant to cover the
        // whole monitor, but Windows can clip it to the work area (e.g. 1920x1023 under a top
        // AppBar), so place the dock against the window's real bottom when that is higher.
        let mon = primary_monitor();
        let scale = mon.dpi_scale.max(0.5);
        let wa = primary_work_area();
        let win = shell_hwnd.and_then(window_rect).unwrap_or(RECT {
            left: mon.left,
            top: mon.top,
            right: mon.right,
            bottom: mon.bottom,
        });
        let bottom_px = wa.bottom.min(win.bottom);
        let area_bottom = ((bottom_px - win.top) as f32 / scale).min(ctx.screen_rect().bottom());
        let area_cx = ((wa.left + wa.right) as f32 / 2.0 - win.left as f32) / scale;
        let w = dock_width(items.len());
        let home = Rect::from_min_size(
            Pos2::new(
                (area_cx - w / 2.0).round(),
                area_bottom - MARGIN_BOTTOM - HEIGHT,
            ),
            Vec2::new(w, HEIGHT),
        );
        // Everything in the window region is drawn opaque (unpainted pixels there show black),
        // so the hidden dock leaves only this small painted handle, flush with the bottom.
        let strip = Rect::from_center_size(
            Pos2::new(home.center().x, area_bottom - HANDLE_H / 2.0),
            Vec2::new(HANDLE_W.min(w), HANDLE_H),
        );

        let now = Instant::now();
        if self.cfg.smart_hide
            && self
                .last_occlusion
                .is_none_or(|t| now.duration_since(t) >= OCCLUSION_POLL)
        {
            self.last_occlusion = Some(now);
            let phys = RECT {
                left: win.left + (home.left() * scale) as i32,
                top: win.top + (home.top() * scale) as i32,
                right: win.left + (home.right() * scale).ceil() as i32,
                bottom: win.top + (home.bottom() * scale).ceil() as i32,
            };
            self.occluded = app_window_overlaps(std::process::id(), phys);
        }

        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let over_dock = pointer.is_some_and(|p| home.contains(p) || strip.contains(p));
        if over_dock {
            self.hovered_at = Some(now);
        }
        let may_hide = self.cfg.autohide || (self.cfg.smart_hide && self.occluded);
        let recently_hovered = self
            .hovered_at
            .is_some_and(|t| now.duration_since(t) < HIDE_DELAY);
        let want_hidden = may_hide && self.menu.is_none() && !recently_hovered;
        if may_hide && recently_hovered {
            ctx.request_repaint_after(HIDE_DELAY);
        }
        let t = ctx.animate_bool_with_time(Id::new("app_dock_hide"), want_hidden, 0.18);

        let rect = home.translate(Vec2::new(0.0, t * (HEIGHT + MARGIN_BOTTOM + 4.0)));
        let alpha = 1.0 - t;
        if t >= 0.98 {
            frame.region.push((strip, (HANDLE_H / 2.0).ceil() as i32));
            let handle = Color32::from_rgb(style.muted.r(), style.muted.g(), style.muted.b());
            egui::Area::new(Id::new("app_dock_handle"))
                .order(Order::Middle)
                .fixed_pos(strip.min)
                .constrain(false)
                .interactable(false)
                .show(ctx, |ui| {
                    let (r, _) = ui.allocate_exact_size(strip.size(), Sense::hover());
                    ui.painter()
                        .rect_filled(r, CornerRadius::same((HANDLE_H / 2.0) as u8), handle);
                });
            return frame;
        }
        frame.region.push((rect, RADIUS as i32));
        let interactive = t < 0.5;
        // Hovered icon's label: drawn by the dock itself (an egui tooltip would open outside
        // the window region and be cut off).
        let mut tip: Option<(String, f32)> = None;

        egui::Area::new(Id::new("app_dock_area"))
            .order(Order::Middle)
            .fixed_pos(rect.min)
            // Never let egui shift the dock: its window region is computed from `rect`.
            .constrain(false)
            .interactable(interactive)
            .show(ctx, |ui| {
                let (r, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
                let p = ui.painter();
                p.rect_filled(
                    r,
                    CornerRadius::same(RADIUS),
                    style.bg.gamma_multiply(alpha),
                );
                p.rect_stroke(
                    r,
                    CornerRadius::same(RADIUS),
                    Stroke::new(1.0_f32, style.border.gamma_multiply(alpha)),
                    StrokeKind::Inside,
                );

                // Launcher button
                let mut x = r.left() + PAD;
                let cy = r.center().y;
                let lr = Rect::from_center_size(Pos2::new(x + ITEM / 2.0, cy), Vec2::splat(ITEM));
                let lresp = ui
                    .interact(lr, Id::new("app_dock_launcher"), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if lresp.hovered() {
                    tip = Some(("App Launcher".into(), lr.center().x));
                }
                if lresp.hovered() {
                    p.rect_filled(
                        lr,
                        CornerRadius::same(10),
                        style.hover.gamma_multiply(alpha),
                    );
                }
                icons::draw_icon(
                    p,
                    Rect::from_center_size(lr.center(), Vec2::splat(20.0)),
                    "grid_apps",
                    style.text.gamma_multiply(alpha),
                );
                if lresp.clicked() {
                    frame.action = Some(DockAction::OpenLauncher);
                }
                x += ITEM;
                if !items.is_empty() {
                    let dx = x + DIVIDER / 2.0;
                    p.line_segment(
                        [Pos2::new(dx, cy - 13.0), Pos2::new(dx, cy + 13.0)],
                        Stroke::new(1.0_f32, style.border.gamma_multiply(alpha)),
                    );
                    x += DIVIDER;
                }

                for (i, item) in items.iter().enumerate() {
                    let ir =
                        Rect::from_center_size(Pos2::new(x + ITEM / 2.0, cy), Vec2::splat(ITEM));
                    x += ITEM + GAP;
                    let resp = ui
                        .interact(ir, Id::new(("app_dock_item", i)), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.hovered() {
                        tip = Some((item.title.clone(), ir.center().x));
                    }
                    let active = item.win.as_ref().is_some_and(|w| w.is_foreground);
                    if active {
                        p.rect_filled(
                            ir,
                            CornerRadius::same(10),
                            style.accent.gamma_multiply(0.16 * alpha),
                        );
                        p.rect_stroke(
                            ir,
                            CornerRadius::same(10),
                            Stroke::new(1.0_f32, style.accent.gamma_multiply(0.48 * alpha)),
                            StrokeKind::Inside,
                        );
                    } else if resp.hovered() {
                        p.rect_filled(
                            ir,
                            CornerRadius::same(10),
                            style.hover.gamma_multiply(alpha),
                        );
                    }

                    let icon_rect = Rect::from_center_size(
                        ir.center() - Vec2::new(0.0, 2.0),
                        Vec2::splat(24.0),
                    );
                    let src = item
                        .win
                        .as_ref()
                        .and_then(|w| w.exe.clone())
                        .or_else(|| item.launch.as_ref().map(Into::into));
                    match src.and_then(|s| icon_cache.get(ctx, &s)) {
                        Some(tex) => {
                            egui::Image::from_texture(&tex)
                                .fit_to_exact_size(icon_rect.size())
                                .tint(Color32::WHITE.gamma_multiply(alpha))
                                .paint_at(ui, icon_rect);
                        }
                        None => {
                            let ch = item
                                .title
                                .chars()
                                .next()
                                .map(|c| c.to_uppercase().to_string())
                                .unwrap_or_else(|| "A".into());
                            p.text(
                                icon_rect.center(),
                                Align2::CENTER_CENTER,
                                ch,
                                FontId::proportional(14.0),
                                style.accent.gamma_multiply(alpha),
                            );
                        }
                    }
                    if item.win.is_some() {
                        let dot_w = if active { 12.0 } else { 5.0 };
                        let dot = Rect::from_center_size(
                            Pos2::new(ir.center().x, ir.bottom() - 3.5),
                            Vec2::new(dot_w, 3.5),
                        );
                        p.rect_filled(
                            dot,
                            CornerRadius::same(2),
                            if active { style.accent } else { style.muted }.gamma_multiply(alpha),
                        );
                    }

                    if resp.clicked() {
                        self.menu = None;
                        if let Some(w) = &item.win {
                            activate_or_minimize(w.hwnd, self.last_app_fg == Some(w.hwnd));
                        } else if let Some(path) = &item.launch {
                            shell_execute_open(path);
                        }
                    }
                    if resp.secondary_clicked() {
                        self.menu = Some(DockMenu {
                            item: item.clone(),
                            anchor: Pos2::new(ir.center().x, r.top() - 6.0),
                            opened: now,
                        });
                    }
                }
            });

        if let Some((text, cx)) = tip.filter(|_| self.menu.is_none() && interactive) {
            let tip_area = egui::Area::new(Id::new("app_dock_tip"))
                .order(Order::Tooltip)
                .pivot(Align2::CENTER_BOTTOM)
                .fixed_pos(Pos2::new(cx, rect.top() - 8.0))
                .constrain(false)
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(style.bg)
                        .stroke(Stroke::new(1.0_f32, style.border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            // One line: the Area is narrow, so a wrapping label broke the
                            // title every few letters.
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(icons::ellipsize(&text, 48))
                                        .color(style.text)
                                        .size(12.0),
                                )
                                .extend(),
                            );
                        });
                });
            frame.region.push((tip_area.response.rect, 8));
        }
        self.show_menu(ctx, style, &mut frame);
        frame
    }

    fn show_menu(&mut self, ctx: &egui::Context, style: &DockStyle, frame: &mut DockFrame) {
        let Some(menu) = &self.menu else {
            return;
        };
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut pin_change: Option<(String, String)> = None;
        let area = egui::Area::new(Id::new("app_dock_menu"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(menu.anchor)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(style.bg)
                    .stroke(Stroke::new(1.0_f32, style.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_width(170.0);
                        ui.visuals_mut().override_text_color = Some(style.text);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(icons::ellipsize(&menu.item.title, 28))
                                    .color(style.muted)
                                    .size(11.0),
                            )
                            .extend(),
                        );
                        ui.separator();
                        if let Some(path) = menu.item.launch.as_deref().filter(|p| pinnable(p)) {
                            let label = if menu.item.pinned {
                                "Unpin from dock"
                            } else {
                                "Pin to dock"
                            };
                            if ui.button(label).clicked() {
                                let name = if menu.item.pinned {
                                    menu.item.title.clone()
                                } else {
                                    menu.item
                                        .win
                                        .as_ref()
                                        .and_then(|w| w.exe.as_ref())
                                        .map(|e| exe_stem(&e.to_string_lossy()))
                                        .unwrap_or_default()
                                };
                                pin_change = Some((path.to_string(), name));
                                close = true;
                            }
                        }
                        if let Some(w) = &menu.item.win {
                            if ui.button("Close window").clicked() {
                                close_window(w.hwnd);
                                close = true;
                            }
                        }
                    });
            });
        frame.region.push((area.response.rect, 10));
        // A click anywhere else closes the menu (ignoring the click that opened it).
        let clicked_outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !area.response.rect.contains(p))
        });
        if clicked_outside && menu.opened.elapsed() > Duration::from_millis(150) {
            close = true;
        }
        if let Some((path, name)) = pin_change {
            toggle_pin(&mut self.pinned, &path, &name);
            frame.action = Some(DockAction::PinnedChanged(serialize_pinned(&self.pinned)));
        }
        if close {
            self.menu = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn win(hwnd: isize, title: &str, exe: &str, fg: bool) -> RunningWindow {
        RunningWindow {
            hwnd,
            title: title.into(),
            is_foreground: fg,
            exe: Some(PathBuf::from(exe)),
        }
    }

    #[test]
    fn pinned_list_round_trips_and_defaults() {
        let d = parse_pinned("");
        assert_eq!(d.len(), 3);
        assert_eq!(d[0].path, "explorer.exe");
        let raw = "Code|C:\\Apps\\Code.exe;notepad.exe\n ; Term | wt.exe";
        let list = parse_pinned(raw);
        assert_eq!(
            list,
            vec![
                PinnedApp {
                    name: "Code".into(),
                    path: "C:\\Apps\\Code.exe".into()
                },
                PinnedApp {
                    name: "notepad".into(),
                    path: "notepad.exe".into()
                },
                PinnedApp {
                    name: "Term".into(),
                    path: "wt.exe".into()
                },
            ]
        );
        assert_eq!(parse_pinned(&serialize_pinned(&list)), list);
    }

    #[test]
    fn toggle_pin_matches_by_exe_name() {
        let mut list = parse_pinned("Notepad|notepad.exe");
        toggle_pin(&mut list, "C:\\Windows\\System32\\NOTEPAD.EXE", "");
        assert!(list.is_empty());
        toggle_pin(&mut list, "C:\\Apps\\Code.exe", "");
        assert_eq!(list[0].name, "Code");
        assert!(!pinnable("C:\\Windows\\System32\\ApplicationFrameHost.exe"));
    }

    #[test]
    fn pinned_apps_absorb_their_window_and_others_follow() {
        let pinned = parse_pinned("Explorer|explorer.exe;Notepad|notepad.exe");
        let wins = vec![
            win(1, "Docs", "C:\\Windows\\explorer.exe", false),
            win(2, "Browser", "C:\\Apps\\browser.exe", true),
        ];
        let items = build_items(&pinned, &wins);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].win.as_ref().map(|w| w.hwnd), Some(1));
        assert!(items[1].win.is_none() && items[1].pinned);
        assert_eq!(items[2].win.as_ref().map(|w| w.hwnd), Some(2));
        assert!(!items[2].pinned);
        assert!(dock_width(3) > dock_width(0));
    }
}
