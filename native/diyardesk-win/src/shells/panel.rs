//! Shared look for the shells' pop-up panels (launcher, control center, notch, drawers):
//! one place for placement, header, sections, switches, list rows and chips, so the three
//! shells stay tidy and consistent instead of each hand-laying raw egui widgets.

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use super::icons;
use super::palettes::{AmbxstPalette, CaelestiaPalette, Ml4wPalette};

/// The handful of colours every panel needs, mapped from each shell's palette.
#[derive(Clone, Copy, Debug)]
pub struct PanelTheme {
    pub fill: Color32,
    pub border: Color32,
    pub control: Color32,
    pub hover: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub danger: Color32,
    pub radius: u8,
}

impl PanelTheme {
    pub fn ml4w(p: &Ml4wPalette, fill: Color32) -> Self {
        Self {
            fill: readable(fill),
            border: p.border,
            control: p.bg_control,
            hover: p.bg_hover,
            accent: p.accent,
            on_accent: p.on_accent,
            text: p.text,
            muted: p.text_muted,
            danger: p.error,
            radius: 14,
        }
    }

    pub fn ambxst(p: &AmbxstPalette, fill: Color32) -> Self {
        Self {
            fill: readable(fill),
            border: p.border,
            control: p.bg_control,
            hover: p.bg_hover,
            accent: p.accent,
            on_accent: p.on_accent,
            text: p.text,
            muted: p.text_muted,
            danger: p.error,
            radius: p.corner_radius.clamp(0.0, 22.0) as u8,
        }
    }

    pub fn caelestia(p: &CaelestiaPalette) -> Self {
        Self {
            fill: p.surface_lowest,
            border: p.outline_variant,
            control: p.surface_container,
            hover: p.surface_high,
            accent: p.primary,
            on_accent: p.on_primary,
            text: p.on_surface,
            muted: p.on_surface_variant,
            danger: p.error,
            radius: 16,
        }
    }
}

/// Horizontal placement of a floating panel inside the shell's (transparent) viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Left,
    Center,
    Right,
}

const EDGE_MARGIN: f32 = 10.0;
const INNER_MARGIN: i8 = 16;

/// Screen-space rectangle for a panel of `width` whose top edge sits at `top`, clamped so it
/// never runs off the viewport (`screen`).
pub fn panel_rect(screen: Rect, anchor: Anchor, top: f32, width: f32) -> Rect {
    let width = width.min(screen.width() - 2.0 * EDGE_MARGIN).max(120.0);
    let x = match anchor {
        Anchor::Left => screen.left() + EDGE_MARGIN,
        Anchor::Center => screen.center().x - width * 0.5,
        Anchor::Right => screen.right() - EDGE_MARGIN - width,
    };
    let bottom = (screen.bottom() - EDGE_MARGIN).max(top + 120.0);
    Rect::from_min_max(Pos2::new(x, top), Pos2::new(x + width, bottom))
}

/// Draws a floating panel in its own top-down layer (so the shell bar's horizontal layout
/// cannot leak into it) and returns the rectangle it actually covers, for click-outside.
pub fn floating(
    ctx: &egui::Context,
    id: &str,
    anchor: Anchor,
    top: f32,
    width: f32,
    theme: &PanelTheme,
    add: impl FnOnce(&mut Ui),
) -> Rect {
    let slot = panel_rect(ctx.screen_rect(), anchor, top, width);
    let inner = f32::from(INNER_MARGIN) * 2.0;
    let max_h = (slot.height().min(600.0) - inner).max(120.0);
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Foreground)
        .fixed_pos(slot.min)
        .show(ctx, |ui| {
            surface(theme).show(ui, |ui| {
                ui.set_width(slot.width() - inner);
                ui.set_max_height(max_h);
                ui.with_layout(Layout::top_down(Align::Min), add);
            });
        })
        .response
        .rect
}

/// The panel card itself (also used by Caelestia's docked drawer).
pub fn surface(theme: &PanelTheme) -> Frame {
    Frame::new()
        .fill(theme.fill)
        .stroke(Stroke::new(1.0_f32, theme.border.gamma_multiply(0.85)))
        .corner_radius(CornerRadius::same(theme.radius))
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(90),
        })
        .inner_margin(Margin::same(INNER_MARGIN))
}

/// Title row with an optional subtitle and a round vector close button. Returns `true` on close.
pub fn header(ui: &mut Ui, title: &str, subtitle: &str, theme: &PanelTheme) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).strong().size(15.5).color(theme.text));
            if !subtitle.is_empty() {
                ui.label(RichText::new(subtitle).size(11.5).color(theme.muted));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            close = icon_btn_vec(ui, "close", theme)
                .on_hover_text("Close")
                .clicked();
        });
    });
    ui.add_space(6.0);
    divider(ui, theme);
    close
}

pub fn divider(ui: &mut Ui, theme: &PanelTheme) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(
        r.x_range(),
        r.center().y,
        Stroke::new(1.0_f32, theme.border.gamma_multiply(0.7)),
    );
}

/// Small upper-case section caption.
pub fn section(ui: &mut Ui, title: &str, theme: &PanelTheme) {
    ui.add_space(8.0);
    ui.label(
        RichText::new(title.to_uppercase())
            .size(10.5)
            .strong()
            .extra_letter_spacing(0.6)
            .color(theme.muted),
    );
    ui.add_space(2.0);
}

/// Round, borderless icon button (text glyph fallback).
pub fn icon_button(ui: &mut Ui, glyph: &str, theme: &PanelTheme) -> Response {
    let size = Vec2::splat(28.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.hovered() {
        theme.hover
    } else {
        theme.control
    };
    ui.painter().circle_filled(r.center(), 14.0, fill);
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(13.0),
        theme.text,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Round, borderless vector icon button (zero emoji, crisp at any Windows DPI).
pub fn icon_btn_vec(ui: &mut Ui, icon_name: &str, theme: &PanelTheme) -> Response {
    icon_btn_vec_tinted(ui, icon_name, theme.text, false, theme)
}

/// Round tonal vector icon button with optional active accent fill.
pub fn icon_btn_vec_tinted(
    ui: &mut Ui,
    icon_name: &str,
    color: Color32,
    active: bool,
    theme: &PanelTheme,
) -> Response {
    let size = Vec2::splat(28.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let (fill, fg) = if active {
        (theme.accent, theme.on_accent)
    } else if resp.hovered() {
        (theme.hover, color)
    } else {
        (theme.control, color)
    };
    ui.painter().circle_filled(r.center(), 14.0, fill);
    icons::draw_icon(
        ui.painter(),
        Rect::from_center_size(r.center(), Vec2::splat(14.5)),
        icon_name,
        fg,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Tall vector action tile for Power / Session menus (crisp icon centered above label).
pub fn action_tile_vec(
    ui: &mut Ui,
    icon_name: &str,
    label: &str,
    color: Color32,
    width: f32,
    theme: &PanelTheme,
) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 64.0), Sense::click());
    let bg = if resp.hovered() {
        theme.hover
    } else {
        theme.control
    };
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(12), bg);
    p.rect_stroke(
        r,
        CornerRadius::same(12),
        Stroke::new(
            1.0_f32,
            if resp.hovered() {
                color.gamma_multiply(0.75)
            } else {
                color.gamma_multiply(0.28)
            },
        ),
        StrokeKind::Inside,
    );
    let icon_rect =
        Rect::from_center_size(Pos2::new(r.center().x, r.top() + 24.0), Vec2::splat(20.0));
    icons::draw_icon(p, icon_rect, icon_name, color);
    p.text(
        Pos2::new(r.center().x, r.bottom() - 15.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.5),
        theme.text,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Compact quick-toggle tile with vector icon + label (ML4W 2x2 toggles / Ambxst quick toggles).
pub fn toggle_tile_vec(
    ui: &mut Ui,
    icon_name: &str,
    label: &str,
    active: bool,
    width: f32,
    theme: &PanelTheme,
) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 38.0), Sense::click());
    let (fill, fg, stroke_col) = if active {
        (theme.accent, theme.on_accent, theme.accent)
    } else if resp.hovered() {
        (theme.hover, theme.text, theme.border)
    } else {
        (theme.control, theme.text, theme.border.gamma_multiply(0.55))
    };
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(10), fill);
    p.rect_stroke(
        r,
        CornerRadius::same(10),
        Stroke::new(1.0_f32, stroke_col),
        StrokeKind::Inside,
    );
    let icon_rect =
        Rect::from_center_size(Pos2::new(r.left() + 19.0, r.center().y), Vec2::splat(15.0));
    icons::draw_icon(p, icon_rect, icon_name, fg);
    let galley = p.layout(
        label.to_string(),
        FontId::proportional(12.0),
        fg,
        (r.width() - 38.0).max(16.0),
    );
    p.with_clip_rect(r).galley(
        Pos2::new(r.left() + 33.0, r.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Full-width row: label on the left, switch on the right. Returns `true` when flipped.
pub fn switch_row(ui: &mut Ui, value: &mut bool, label: &str, theme: &PanelTheme) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(r, CornerRadius::same(8), theme.hover.gamma_multiply(0.55));
    }
    ui.painter().text(
        Pos2::new(r.left() + 8.0, r.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        theme.text,
    );
    let track = Rect::from_center_size(
        Pos2::new(r.right() - 26.0, r.center().y),
        Vec2::new(34.0, 18.0),
    );
    let clicked = resp.clicked();
    if clicked {
        *value = !*value;
    }
    let t = ui.ctx().animate_bool(resp.id, *value);
    let track_fill = lerp_color(theme.control, theme.accent, t);
    ui.painter()
        .rect_filled(track, CornerRadius::same(9), track_fill);
    ui.painter().rect_stroke(
        track,
        CornerRadius::same(9),
        Stroke::new(1.0_f32, theme.border.gamma_multiply(0.8)),
        StrokeKind::Inside,
    );
    let knob_x = egui::lerp((track.left() + 9.0)..=(track.right() - 9.0), t);
    let knob = if *value { theme.on_accent } else { theme.muted };
    ui.painter()
        .circle_filled(Pos2::new(knob_x, track.center().y), 6.5, knob);
    clicked
}

/// Label on the left, slider filling the rest. Returns the slider's response.
pub fn slider_row(
    ui: &mut Ui,
    label: &str,
    slider: egui::Slider<'_>,
    theme: &PanelTheme,
) -> Response {
    ui.horizontal(|ui| {
        // Same left edge as `switch_row` text (8 px), label column left-aligned.
        let (r, _) = ui.allocate_exact_size(Vec2::new(104.0, 22.0), Sense::hover());
        ui.painter().with_clip_rect(r).text(
            Pos2::new(r.left() + 8.0, r.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.0),
            theme.text,
        );
        ui.spacing_mut().slider_width = (ui.available_width() - 64.0).max(60.0);
        ui.add(slider)
    })
    .inner
}

/// Full-width clickable list row (launcher results, running windows).
pub fn list_row(ui: &mut Ui, glyph: &str, text: &str, theme: &PanelTheme) -> Response {
    launcher_row(ui, glyph, text, "", false, theme)
}

/// Highlightable launcher row supporting keyboard selection (`selected`), icon/glyph badge,
/// primary title, and optional muted subtitle.
pub fn launcher_row(
    ui: &mut Ui,
    glyph: &str,
    text: &str,
    subtitle: &str,
    selected: bool,
    theme: &PanelTheme,
) -> Response {
    let w = ui.available_width();
    let h = if subtitle.is_empty() { 30.0 } else { 38.0 };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(r, CornerRadius::same(8), theme.accent);
    } else if resp.hovered() {
        p.rect_filled(r, CornerRadius::same(8), theme.hover);
    }
    let fg = if selected {
        theme.on_accent
    } else {
        theme.text
    };
    let sub_fg = if selected {
        theme.on_accent.gamma_multiply(0.82)
    } else {
        theme.muted
    };
    let glyph_fg = if selected {
        theme.on_accent
    } else {
        theme.accent
    };
    let mut x = r.left() + 10.0;
    if !glyph.is_empty() {
        p.text(
            Pos2::new(x, r.center().y),
            Align2::LEFT_CENTER,
            glyph,
            FontId::proportional(13.0),
            glyph_fg,
        );
        x += 22.0;
    }
    let avail = (r.right() - x - 8.0).max(10.0);
    if subtitle.is_empty() {
        let galley = p.layout(text.to_string(), FontId::proportional(13.0), fg, avail);
        let y = r.center().y - galley.size().y * 0.5;
        p.with_clip_rect(r).galley(Pos2::new(x, y), galley, fg);
    } else {
        let title_galley = p.layout_no_wrap(text.to_string(), FontId::proportional(12.5), fg);
        let sub_galley = p.layout_no_wrap(subtitle.to_string(), FontId::proportional(10.0), sub_fg);
        let clip = p.with_clip_rect(Rect::from_min_max(
            Pos2::new(x, r.top()),
            Pos2::new(r.right() - 8.0, r.bottom()),
        ));
        clip.galley(Pos2::new(x, r.top() + 5.0), title_galley, fg);
        clip.galley(Pos2::new(x, r.bottom() - 15.0), sub_galley, sub_fg);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Pill that shows a selected state (presets, colour schemes, tabs).
pub fn chip(ui: &mut Ui, selected: bool, text: &str, theme: &PanelTheme) -> Response {
    let (fill, fg) = if selected {
        (theme.accent, theme.on_accent)
    } else {
        (theme.control, theme.text)
    };
    ui.add(
        egui::Button::new(RichText::new(text).size(12.0).color(fg))
            .fill(fill)
            .stroke(Stroke::new(
                1.0_f32,
                if selected {
                    theme.accent
                } else {
                    theme.border.gamma_multiply(0.6)
                },
            ))
            .corner_radius(CornerRadius::same(12))
            .min_size(Vec2::new(0.0, 26.0)),
    )
}

/// Wide, tinted action button (power menu, quick actions).
pub fn action_button(
    ui: &mut Ui,
    text: &str,
    color: Color32,
    width: f32,
    theme: &PanelTheme,
) -> Response {
    ui.add(
        egui::Button::new(RichText::new(text).strong().size(13.5).color(color))
            .fill(theme.control)
            .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.35)))
            .corner_radius(CornerRadius::same(10))
            .min_size(Vec2::new(width, 40.0)),
    )
}

/// Labelled percentage bar (CPU / RAM / disk).
pub fn meter(ui: &mut Ui, label: &str, pct: f32, color: Color32, theme: &PanelTheme) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::hover());
    let p = ui.painter();
    p.text(
        Pos2::new(r.left() + 8.0, r.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        theme.text,
    );
    p.text(
        Pos2::new(r.right() - 4.0, r.center().y),
        Align2::RIGHT_CENTER,
        format!("{:.0}%", pct),
        FontId::monospace(12.0),
        theme.muted,
    );
    let bar = Rect::from_min_max(
        Pos2::new(r.left() + 76.0, r.center().y - 4.0),
        Pos2::new(r.right() - 48.0, r.center().y + 4.0),
    );
    p.rect_filled(bar, CornerRadius::same(4), theme.control);
    let fill_w = bar.width() * (pct / 100.0).clamp(0.0, 1.0);
    if fill_w > 0.5 {
        p.rect_filled(
            Rect::from_min_size(bar.min, Vec2::new(fill_w, bar.height())),
            CornerRadius::same(4),
            color,
        );
    }
}

/// Optically centered Rofi/Walker-style modal rectangle inside the monitor viewport.
pub fn rofi_rect(screen: Rect, width: f32, height: f32) -> Rect {
    let w = width.min((screen.width() - 48.0).max(320.0));
    let h = height.min((screen.height() - 108.0).max(280.0));
    let x = (screen.center().x - w * 0.5).max(screen.left() + 12.0);
    let y = (screen.center().y - h * 0.52).max(screen.top() + 56.0);
    Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
}

/// Visual lead element rendered on the left of a Rofi launcher row.
pub enum RofiLead<'a> {
    AppIcon(&'a egui::TextureHandle),
    WallThumb(&'a egui::TextureHandle),
    VecIcon(&'static str),
    Swatch(Color32),
}

/// Linux Rofi-style inputbar: search icon + shell tag pill + 15.5px entry + result counter.
pub fn rofi_search_box(
    ui: &mut Ui,
    text: &mut String,
    prompt_tag: &str,
    hint: &str,
    result_count: usize,
    theme: &PanelTheme,
) -> Response {
    let r = theme.radius.min(12);
    Frame::new()
        .fill(theme.control)
        .stroke(Stroke::new(1.5_f32, theme.accent.gamma_multiply(0.65)))
        .corner_radius(CornerRadius::same(r))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(17.0), Sense::hover());
                icons::draw_icon(ui.painter(), ir, "search", theme.accent);

                if !prompt_tag.is_empty() {
                    let g = ui.painter().layout_no_wrap(
                        prompt_tag.to_string(),
                        FontId::proportional(11.0),
                        theme.accent,
                    );
                    let (pr, _) =
                        ui.allocate_exact_size(Vec2::new(g.size().x + 14.0, 22.0), Sense::hover());
                    ui.painter().rect_filled(
                        pr,
                        CornerRadius::same(r.min(7)),
                        theme.accent.gamma_multiply(0.16),
                    );
                    ui.painter().galley(
                        Pos2::new(pr.left() + 7.0, pr.center().y - g.size().y * 0.5),
                        g,
                        theme.accent,
                    );
                }

                let badge_w = 34.0;
                let edit_w = (ui.available_width() - badge_w - 6.0).max(80.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(text)
                        .frame(false)
                        .font(FontId::proportional(15.0))
                        .desired_width(edit_w)
                        .text_color(theme.text)
                        .hint_text(RichText::new(hint).size(14.5).color(theme.muted)),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cnt = result_count.to_string();
                    let cg = ui
                        .painter()
                        .layout_no_wrap(cnt, FontId::monospace(10.5), theme.muted);
                    let (cr, _) = ui.allocate_exact_size(
                        Vec2::new((cg.size().x + 12.0).max(26.0), 20.0),
                        Sense::hover(),
                    );
                    ui.painter().rect_filled(
                        cr,
                        CornerRadius::same(6),
                        theme.hover.gamma_multiply(0.75),
                    );
                    ui.painter().galley(
                        Pos2::new(
                            cr.center().x - cg.size().x * 0.5,
                            cr.center().y - cg.size().y * 0.5,
                        ),
                        cg,
                        theme.muted,
                    );
                });
                resp
            })
            .inner
        })
        .inner
}

/// 46px Linux Rofi/Walker launcher row with real app icon (or thumb/swatch/vector icon),
/// primary title, subtitle, and optional right-side keycap (`F1`..`F7` or `ACTIVE`).
pub fn rofi_row(
    ui: &mut Ui,
    lead: RofiLead<'_>,
    title: &str,
    subtitle: &str,
    badge: Option<&str>,
    selected: bool,
    theme: &PanelTheme,
) -> Response {
    let w = ui.available_width();
    let h = 46.0;
    let rad = CornerRadius::same(theme.radius.min(10));
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let p = ui.painter();

    if selected {
        p.rect_filled(r, rad, theme.accent);
    } else if resp.hovered() {
        p.rect_filled(r, rad, theme.hover.gamma_multiply(0.85));
        p.rect_stroke(
            r,
            rad,
            Stroke::new(1.0_f32, theme.border.gamma_multiply(0.45)),
            StrokeKind::Inside,
        );
    }

    let fg = if selected {
        theme.on_accent
    } else {
        theme.text
    };
    let sub_fg = if selected {
        theme.on_accent.gamma_multiply(0.80)
    } else {
        theme.muted
    };

    let mut x = r.left() + 10.0;
    match lead {
        RofiLead::AppIcon(tex) => {
            let ir = Rect::from_center_size(Pos2::new(x + 15.0, r.center().y), Vec2::splat(26.0));
            p.image(
                tex.id(),
                ir,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            x += 40.0;
        }
        RofiLead::WallThumb(tex) => {
            let tr =
                Rect::from_center_size(Pos2::new(x + 24.0, r.center().y), Vec2::new(48.0, 30.0));
            p.image(
                tex.id(),
                tr,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            p.rect_stroke(
                tr,
                CornerRadius::same(6),
                Stroke::new(
                    1.0_f32,
                    if selected {
                        theme.on_accent
                    } else {
                        theme.border
                    },
                ),
                StrokeKind::Inside,
            );
            x += 58.0;
        }
        RofiLead::VecIcon(name) => {
            let box_r =
                Rect::from_center_size(Pos2::new(x + 15.0, r.center().y), Vec2::splat(30.0));
            let bg = if selected {
                theme.on_accent.gamma_multiply(0.16)
            } else {
                theme.control
            };
            let ico_col = if selected {
                theme.on_accent
            } else {
                theme.accent
            };
            p.rect_filled(box_r, CornerRadius::same(8), bg);
            icons::draw_icon(
                p,
                Rect::from_center_size(box_r.center(), Vec2::splat(16.0)),
                name,
                ico_col,
            );
            x += 40.0;
        }
        RofiLead::Swatch(col) => {
            let c = Pos2::new(x + 15.0, r.center().y);
            p.circle_filled(c, 13.0, col);
            p.circle_stroke(
                c,
                13.0,
                Stroke::new(
                    1.5_f32,
                    if selected {
                        theme.on_accent
                    } else {
                        theme.border
                    },
                ),
            );
            x += 40.0;
        }
    }

    let mut right_edge = r.right() - 10.0;
    if let Some(btxt) = badge {
        let bg_gal = p.layout_no_wrap(
            btxt.to_string(),
            FontId::monospace(10.0),
            if selected {
                theme.on_accent
            } else {
                theme.muted
            },
        );
        let bw = (bg_gal.size().x + 12.0).max(28.0);
        let br = Rect::from_center_size(
            Pos2::new(right_edge - bw * 0.5, r.center().y),
            Vec2::new(bw, 22.0),
        );
        let (cap_fill, cap_stroke) = if selected {
            (
                theme.on_accent.gamma_multiply(0.16),
                theme.on_accent.gamma_multiply(0.45),
            )
        } else {
            (theme.control, theme.border.gamma_multiply(0.55))
        };
        p.rect_filled(br, CornerRadius::same(6), cap_fill);
        p.rect_stroke(
            br,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, cap_stroke),
            StrokeKind::Inside,
        );
        p.galley(
            Pos2::new(
                br.center().x - bg_gal.size().x * 0.5,
                br.center().y - bg_gal.size().y * 0.5,
            ),
            bg_gal,
            if selected {
                theme.on_accent
            } else {
                theme.muted
            },
        );
        right_edge = br.left() - 10.0;
    }

    let text_clip = Rect::from_min_max(
        Pos2::new(x, r.top()),
        Pos2::new(right_edge.max(x + 10.0), r.bottom()),
    );
    let clip = p.with_clip_rect(text_clip);
    if subtitle.is_empty() {
        let tg = p.layout_no_wrap(title.to_string(), FontId::proportional(13.5), fg);
        clip.galley(Pos2::new(x, r.center().y - tg.size().y * 0.5), tg, fg);
    } else {
        let tg = p.layout_no_wrap(title.to_string(), FontId::proportional(13.5), fg);
        let sg = p.layout_no_wrap(subtitle.to_string(), FontId::proportional(10.5), sub_fg);
        clip.galley(Pos2::new(x, r.top() + 7.0), tg, fg);
        clip.galley(Pos2::new(x, r.bottom() - 18.0), sg, sub_fg);
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Compact keyboard-hint footer bar at the bottom of a Rofi launcher modal.
pub fn rofi_footer(ui: &mut Ui, hint: &str, theme: &PanelTheme) {
    divider(ui, theme);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(hint).size(10.5).color(theme.muted));
        });
    });
}

/// Search box styled for the panels (vector search icon, zero emoji).
pub fn search_box(ui: &mut Ui, text: &mut String, hint: &str, theme: &PanelTheme) -> Response {
    Frame::new()
        .fill(theme.control)
        .stroke(Stroke::new(1.0_f32, theme.border.gamma_multiply(0.7)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                icons::draw_icon(ui.painter(), ir, "search", theme.muted);
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::singleline(text)
                        .frame(false)
                        .desired_width(ui.available_width())
                        .text_color(theme.text)
                        .hint_text(RichText::new(hint).color(theme.muted)),
                )
            })
            .inner
        })
        .inner
}

/// Thumbnail tile for a wallpaper picker; `selected` draws an accent ring.
pub fn thumb_tile(
    ui: &mut Ui,
    tex: Option<&egui::TextureHandle>,
    title: &str,
    size: Vec2,
    selected: bool,
    theme: &PanelTheme,
) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(size.x, size.y + 20.0), Sense::click());
    let img = Rect::from_min_size(r.min, size);
    let p = ui.painter();
    let round = CornerRadius::same(8);
    match tex {
        Some(t) => {
            p.image(
                t.id(),
                img,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            p.rect_filled(img, round, theme.control);
        }
    }
    let ring = if selected {
        Stroke::new(2.0_f32, theme.accent)
    } else if resp.hovered() {
        Stroke::new(1.5_f32, theme.accent.gamma_multiply(0.6))
    } else {
        Stroke::new(1.0_f32, theme.border.gamma_multiply(0.6))
    };
    p.rect_stroke(img, round, ring, StrokeKind::Inside);
    let galley = p.layout(
        title.to_string(),
        FontId::proportional(11.5),
        theme.text,
        size.x,
    );
    p.with_clip_rect(Rect::from_min_max(Pos2::new(r.left(), img.bottom()), r.max))
        .galley(
            Pos2::new(r.left() + 2.0, img.bottom() + 4.0),
            galley,
            theme.text,
        );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Days shown before the 1st (Monday-first week) and the month's length.
pub fn month_layout(year: i32, month: u32) -> (u32, u32) {
    use chrono::{Datelike, NaiveDate};
    let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return (0, 30);
    };
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    let len = next
        .map(|n| n.signed_duration_since(first).num_days() as u32)
        .unwrap_or(30);
    (first.weekday().num_days_from_monday(), len)
}

/// Monday-first month calendar with today highlighted.
pub fn month_grid(ui: &mut Ui, year: i32, month: u32, today: u32, theme: &PanelTheme) {
    let (lead, len) = month_layout(year, month);
    let w = ui.available_width();
    let cell = (w / 7.0).floor();
    let rows = (lead + len).div_ceil(7);
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 24.0 + rows as f32 * 32.0), Sense::hover());
    let p = ui.painter();
    for (i, d) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
        .iter()
        .enumerate()
    {
        p.text(
            Pos2::new(r.left() + cell * (i as f32 + 0.5), r.top() + 10.0),
            Align2::CENTER_CENTER,
            *d,
            FontId::proportional(11.0),
            if i >= 5 {
                theme.accent.gamma_multiply(0.8)
            } else {
                theme.muted
            },
        );
    }
    for day in 1..=len {
        let idx = lead + day - 1;
        let (col, row) = (idx % 7, idx / 7);
        let c = Pos2::new(
            r.left() + cell * (col as f32 + 0.5),
            r.top() + 24.0 + row as f32 * 32.0 + 15.0,
        );
        let is_today = day == today;
        if is_today {
            p.circle_filled(c, 13.0, theme.accent);
        }
        p.text(
            c,
            Align2::CENTER_CENTER,
            day.to_string(),
            FontId::proportional(13.0),
            if is_today {
                theme.on_accent
            } else {
                theme.text
            },
        );
    }
}

/// `true` when a primary click landed outside every rectangle in `keep` (bar + open panel),
/// i.e. the user clicked the empty, transparent part of the expanded shell window.
pub fn clicked_outside(ctx: &egui::Context, keep: &[Rect]) -> bool {
    ctx.input(|i| {
        i.pointer.primary_clicked()
            && i.pointer
                .interact_pos()
                .map(|p| !keep.iter().any(|r| r.contains(p)))
                .unwrap_or(false)
    })
}

/// Bars may be see-through, but a panel full of text must stay readable over busy windows.
fn readable(fill: Color32) -> Color32 {
    let [r, g, b, a] = fill.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, a.max(247))
}

/// Decodes SMTC album cover art bytes into a crisp center-cropped square `ColorImage`,
/// applying an anti-aliased circular mask (`circle = true`) or rounded-square mask (`circle = false`).
pub fn decode_media_art(bytes: &[u8], size: u32, circle: bool) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return None;
    }
    let side = w.min(h);
    let x0 = (w - side) / 2;
    let y0 = (h - side) / 2;
    let cropped = img.crop_imm(x0, y0, side, side);
    let resized = cropped.resize_exact(size, size, image::imageops::FilterType::Triangle);
    let mut rgba = resized.to_rgba8();
    let sz = size as f32;
    let half = sz * 0.5;
    let rad = if circle {
        half - 0.5
    } else {
        (sz * 0.22).clamp(4.0, 12.0)
    };

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let dist = if circle {
                ((px - half).hypot(py - half)) - rad
            } else {
                // Signed distance to a rounded box centered at (half, half)
                let qx = (px - half).abs() - (half - rad);
                let qy = (py - half).abs() - (half - rad);
                qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad
            };
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov < 1.0 {
                let p = rgba.get_pixel_mut(x, y);
                p[3] = ((p[3] as f32) * cov).round() as u8;
            }
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [size as usize, size as usize],
        rgba.as_raw(),
    ))
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        m(a.r(), b.r()),
        m(a.g(), b.g()),
        m(a.b(), b.b()),
        m(a.a(), b.a()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(1536.0, 540.0))
    }

    #[test]
    fn panels_stay_inside_the_viewport_for_every_anchor() {
        for anchor in [Anchor::Left, Anchor::Center, Anchor::Right] {
            for width in [300.0, 520.0, 5000.0] {
                let r = panel_rect(screen(), anchor, 52.0, width);
                assert!(
                    r.left() >= 0.0 && r.right() <= 1536.0,
                    "{anchor:?} {width} -> {r:?}"
                );
                assert!(
                    r.top() == 52.0 && r.bottom() <= 540.0,
                    "{anchor:?} {width} -> {r:?}"
                );
            }
        }
        let c = panel_rect(screen(), Anchor::Center, 52.0, 520.0);
        assert!((c.center().x - 768.0).abs() < 0.5);
        let rt = panel_rect(screen(), Anchor::Right, 52.0, 400.0);
        assert!((rt.right() - (1536.0 - EDGE_MARGIN)).abs() < 0.5);
    }

    #[test]
    fn rofi_rect_centers_inside_monitor_bounds() {
        let full = Rect::from_min_size(Pos2::ZERO, Vec2::new(1536.0, 864.0));
        let r = rofi_rect(full, 640.0, 492.0);
        assert!((r.center().x - 768.0).abs() < 1.0);
        assert!(r.top() >= 56.0 && r.bottom() <= full.bottom());
        assert_eq!(r.width(), 640.0);
    }

    #[test]
    fn month_layout_matches_real_calendars() {
        assert_eq!(month_layout(2026, 12), (1, 31)); // 1 Dec 2026 is a Tuesday
        assert_eq!(month_layout(2024, 2), (3, 29)); // leap year, starts Thursday
        assert_eq!(month_layout(2026, 2), (6, 28)); // starts Sunday
    }

    #[test]
    fn panel_fill_is_kept_nearly_opaque() {
        let glassy = Color32::from_rgba_unmultiplied(20, 30, 40, 120);
        assert!(readable(glassy).a() >= 247);
        assert_eq!(
            readable(Color32::from_rgb(1, 2, 3)),
            Color32::from_rgb(1, 2, 3)
        );
    }

    #[test]
    fn colour_blend_hits_both_ends() {
        let a = Color32::from_rgb(10, 20, 30);
        let b = Color32::from_rgb(200, 100, 50);
        assert_eq!(lerp_color(a, b, 0.0), a);
        assert_eq!(lerp_color(a, b, 1.0), b);
    }
}
