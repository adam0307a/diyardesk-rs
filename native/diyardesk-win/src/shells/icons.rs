//! Crisp pure-Rust vector icons, bespoke shell emblems (Ambxst flame mascot, ML4W `dd.` badge,
//! Caelestia 4-point star), Caelestia concave corner fillets, Material 3 circular arc gauges,
//! Ambxst surface styles (Aero gloss, Win95 bevel, halftone), and exact Bezier BongoCat.
//! Zero emoji glyphs — every icon renders cleanly at any Windows DPI scale.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2,
};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::palettes::{AmbxstPalette, CaelestiaPalette, Ml4wPalette};

/// Renders a 24x24 mini-SVG path (`M`, `L`, `C`, `A`, `Z`) scaled cleanly into `rect`.
pub fn draw_svg_path(
    painter: &Painter,
    rect: Rect,
    path_data: &str,
    color: Color32,
    filled: bool,
    stroke_w: f32,
) {
    let scale = rect.width().min(rect.height()) / 24.0;
    let ox = rect.center().x - 12.0 * scale;
    let oy = rect.center().y - 12.0 * scale;
    let map = |x: f32, y: f32| Pos2::new(ox + x * scale, oy + y * scale);

    let tokens = tokenize_svg(path_data);
    let mut i = 0usize;
    let mut cmd = ' ';
    let mut cur = (0.0_f32, 0.0_f32);
    let mut start = (0.0_f32, 0.0_f32);
    let mut pts: Vec<Pos2> = Vec::new();

    let flush = |pts: &mut Vec<Pos2>, closed: bool| {
        if pts.len() < 2 {
            if pts.len() == 1 {
                painter.circle_filled(pts[0], (stroke_w * 0.65).max(1.2), color);
            }
            pts.clear();
            return;
        }
        if filled && closed && pts.len() >= 3 {
            painter.add(Shape::convex_polygon(
                std::mem::take(pts),
                color,
                Stroke::NONE,
            ));
        } else {
            let stroke = Stroke::new(stroke_w, color);
            if closed {
                painter.add(Shape::closed_line(std::mem::take(pts), stroke));
            } else {
                painter.add(Shape::line(std::mem::take(pts), stroke));
            }
        }
    };

    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.len() == 1 && tok.as_bytes()[0].is_ascii_alphabetic() {
            cmd = tok.as_bytes()[0] as char;
            i += 1;
            if cmd == 'Z' || cmd == 'z' {
                flush(&mut pts, true);
                cur = start;
                continue;
            }
        }
        match cmd {
            'M' => {
                if i + 1 >= tokens.len() {
                    break;
                }
                flush(&mut pts, false);
                let x = parse_f(&tokens[i]);
                let y = parse_f(&tokens[i + 1]);
                i += 2;
                cur = (x, y);
                start = cur;
                pts.push(map(x, y));
                cmd = 'L';
            }
            'L' => {
                if i + 1 >= tokens.len() {
                    break;
                }
                let x = parse_f(&tokens[i]);
                let y = parse_f(&tokens[i + 1]);
                i += 2;
                cur = (x, y);
                pts.push(map(x, y));
            }
            'C' => {
                if i + 5 >= tokens.len() {
                    break;
                }
                let (x1, y1) = (parse_f(&tokens[i]), parse_f(&tokens[i + 1]));
                let (x2, y2) = (parse_f(&tokens[i + 2]), parse_f(&tokens[i + 3]));
                let (x3, y3) = (parse_f(&tokens[i + 4]), parse_f(&tokens[i + 5]));
                i += 6;
                let (x0, y0) = cur;
                const STEPS: usize = 10;
                for s in 1..=STEPS {
                    let t = s as f32 / STEPS as f32;
                    let mt = 1.0 - t;
                    let bx = mt * mt * mt * x0
                        + 3.0 * mt * mt * t * x1
                        + 3.0 * mt * t * t * x2
                        + t * t * t * x3;
                    let by = mt * mt * mt * y0
                        + 3.0 * mt * mt * t * y1
                        + 3.0 * mt * t * t * y2
                        + t * t * t * y3;
                    pts.push(map(bx, by));
                }
                cur = (x3, y3);
            }
            'A' => {
                // Used in our icon paths for small circular dots (`A r,r 0 1 1 x,y`).
                if i + 6 >= tokens.len() {
                    break;
                }
                let rx = parse_f(&tokens[i]);
                let x = parse_f(&tokens[i + 5]);
                let y = parse_f(&tokens[i + 6]);
                i += 7;
                flush(&mut pts, false);
                painter.circle_filled(map(x, y), (rx * scale).max(1.3), color);
                cur = (x, y);
            }
            _ => {
                i += 1;
            }
        }
    }
    flush(&mut pts, false);
}

fn tokenize_svg(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
        } else if b.is_ascii_alphabetic() {
            out.push((b as char).to_string());
            i += 1;
        } else {
            let start = i;
            if b == b'-' || b == b'+' {
                i += 1;
            }
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if i > start {
                out.push(s[start..i].to_string());
            } else {
                i += 1;
            }
        }
    }
    out
}

fn parse_f(s: &str) -> f32 {
    s.parse::<f32>().unwrap_or(0.0)
}

/// Draws a crisp named vector icon from the original Ambxst / ML4W / Caelestia icon sets.
pub fn draw_icon(painter: &Painter, rect: Rect, name: &str, color: Color32) {
    let sw = (rect.width().min(rect.height()) * 0.115).clamp(1.35, 2.2);
    match name {
        "ambxst" => {
            draw_ambxst_mascot(painter, rect, color, Color32::from_rgb(16, 12, 12));
            return;
        }
        "apps" | "grid_apps" => {
            // Crisp 3x3 rounded dot grid
            let s = rect.width().min(rect.height());
            let cell = s * 0.25;
            let r = (s * 0.085).max(1.3);
            let c = rect.center();
            for dy in -1..=1 {
                for dx in -1..=1 {
                    painter.rect_filled(
                        Rect::from_center_size(
                            Pos2::new(c.x + dx as f32 * cell, c.y + dy as f32 * cell),
                            Vec2::splat(r * 2.0),
                        ),
                        CornerRadius::same(1),
                        color,
                    );
                }
            }
            return;
        }
        "logo" | "caelestia" => {
            // Crisp symmetric 4-point Material sparkle star with smooth concave bezier petals
            let s = rect.width().min(rect.height()) * 0.44;
            let k = s * 0.24;
            let c = rect.center();
            let segs = [
                (0.0, -s, k * 0.35, -k, k, -k * 0.35, s, 0.0),
                (s, 0.0, k, k * 0.35, k * 0.35, k, 0.0, s),
                (0.0, s, -k * 0.35, k, -k, k * 0.35, -s, 0.0),
                (-s, 0.0, -k, -k * 0.35, -k * 0.35, -k, 0.0, -s),
            ];
            let pts: Vec<Pos2> = sample_cubic_loop(&segs)
                .into_iter()
                .map(|(dx, dy)| Pos2::new(c.x + dx, c.y + dy))
                .collect();
            fill_fan(painter, c, &pts, color);
            return;
        }
        "settings" => {
            // Crisp 6-tooth mechanical gear (never looks like a sun!)
            let r = rect.width().min(rect.height()) * 0.5;
            let c = rect.center();
            let outer = r * 0.86;
            let base = r * 0.60;
            let hole = r * 0.30;
            let tooth_w = (r * 0.26).max(2.0);
            for i in 0..6 {
                let a = (i as f32) * (TAU / 6.0) + FRAC_PI_2;
                let (sa, ca) = a.sin_cos();
                let p0 = Pos2::new(c.x + base * 0.85 * ca, c.y + base * 0.85 * sa);
                let p1 = Pos2::new(c.x + outer * ca, c.y + outer * sa);
                painter.line_segment([p0, p1], Stroke::new(tooth_w, color));
            }
            painter.circle_stroke(c, base * 0.90, Stroke::new((r * 0.28).max(1.8), color));
            // Subtle center ring clarity
            let _ = hole;
            return;
        }
        "sliders" => {
            // Crisp 2-track Material 3 sliders with solid circular knobs (readable at 16px!)
            let s = rect.width().min(rect.height());
            let c = rect.center();
            let left = c.x - s * 0.36;
            let right = c.x + s * 0.36;
            let y1 = c.y - s * 0.19;
            let y2 = c.y + s * 0.19;
            let track_w = (s * 0.10).clamp(1.3, 2.0);
            let knob_r = (s * 0.145).clamp(2.0, 3.2);
            let k1 = c.x - s * 0.12;
            let k2 = c.x + s * 0.14;
            painter.line_segment(
                [Pos2::new(left, y1), Pos2::new(right, y1)],
                Stroke::new(track_w, color),
            );
            painter.line_segment(
                [Pos2::new(left, y2), Pos2::new(right, y2)],
                Stroke::new(track_w, color),
            );
            painter.circle_filled(Pos2::new(k1, y1), knob_r, color);
            painter.circle_filled(Pos2::new(k2, y2), knob_r, color);
            return;
        }
        "wifi" => {
            // Crisp concentric circular arcs + clean bottom dot (zero jagged wedges!)
            let s = rect.width().min(rect.height());
            let c = Pos2::new(rect.center().x, rect.center().y + s * 0.28);
            let sw_w = (s * 0.105).clamp(1.3, 1.9);
            let start = (-135.0_f32).to_radians();
            let sweep = 90.0_f32.to_radians();
            draw_arc_stroke(painter, c, s * 0.56, start, sweep, sw_w, color);
            draw_arc_stroke(painter, c, s * 0.36, start, sweep, sw_w, color);
            draw_arc_stroke(painter, c, s * 0.18, start, sweep, sw_w, color);
            painter.circle_filled(c, (s * 0.085).clamp(1.3, 2.2), color);
            return;
        }
        "bongocat" => {
            // Cute mini cat-head silhouette with ears + eyes (Caelestia Dashboard launcher!)
            let s = rect.width().min(rect.height()) / 24.0;
            let ox = rect.center().x - 12.0 * s;
            let oy = rect.center().y - 12.0 * s;
            let pt = |x: f32, y: f32| Pos2::new(ox + x * s, oy + y * s);
            let outline = Stroke::new((1.7 * s).clamp(1.3, 2.2), color);
            let contour = vec![
                pt(5.0, 17.5),
                pt(5.0, 10.5),
                pt(6.2, 4.5),
                pt(10.0, 8.2),
                pt(14.0, 8.2),
                pt(17.8, 4.5),
                pt(19.0, 10.5),
                pt(19.0, 17.5),
            ];
            painter.add(Shape::line(contour, outline));
            painter.line_segment([pt(3.0, 18.0), pt(21.0, 18.0)], outline);
            painter.circle_filled(pt(9.3, 13.0), (1.15 * s).max(1.1), color);
            painter.circle_filled(pt(14.7, 13.0), (1.15 * s).max(1.1), color);
            return;
        }
        "close" => {
            // Balanced crisp X matching power icon stroke weight
            let s = rect.width().min(rect.height()) * 0.28;
            let c = rect.center();
            let sw_c = (rect.width().min(rect.height()) * 0.13).clamp(1.6, 2.2);
            painter.line_segment(
                [Pos2::new(c.x - s, c.y - s), Pos2::new(c.x + s, c.y + s)],
                Stroke::new(sw_c, color),
            );
            painter.line_segment(
                [Pos2::new(c.x + s, c.y - s), Pos2::new(c.x - s, c.y + s)],
                Stroke::new(sw_c, color),
            );
            return;
        }
        "play" => {
            draw_svg_path(painter, rect, "M8,5 L19,12 L8,19 Z", color, true, sw);
            return;
        }
        "pause" => {
            let s = rect.width().min(rect.height());
            let c = rect.center();
            let bw = s * 0.18;
            let bh = s * 0.56;
            let gap = s * 0.16;
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(c.x - gap, c.y), Vec2::new(bw, bh)),
                CornerRadius::same(1),
                color,
            );
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(c.x + gap, c.y), Vec2::new(bw, bh)),
                CornerRadius::same(1),
                color,
            );
            return;
        }
        "prev" => {
            draw_svg_path(painter, rect, "M18,6 L10,12 L18,18 Z", color, true, sw);
            draw_svg_path(painter, rect, "M7,6 L7,18", color, false, sw);
            return;
        }
        "next" => {
            draw_svg_path(painter, rect, "M6,6 L14,12 L6,18 Z", color, true, sw);
            draw_svg_path(painter, rect, "M17,6 L17,18", color, false, sw);
            return;
        }
        _ => {}
    }

    let path = match name {
        "home" => "M4,11 L12,4 L20,11 L20,20 L14,20 L14,14 L10,14 L10,20 L4,20 Z",
        "palette" => "M12,3 C7,3 3,6.8 3,11.5 C3,14.5 5.4,16.5 8,16.5 L10,16.5 C10.8,16.5 11.4,17.2 11.2,18 C11,19.1 11.8,20.5 13.2,20.5 C17.5,20.5 21,16.5 21,11.8 C21,6.8 17,3 12,3 Z M8,10 A1,1 0 1 1 7.99,10 M12,7.5 A1,1 0 1 1 11.99,7.5 M16,10 A1,1 0 1 1 15.99,10",
        "wallpaper" => "M3,5 L21,5 L21,19 L3,19 Z M6,16 L10,11 L13.5,14.5 L16.5,10.5 L19,16 M8.5,9 A1.2,1.2 0 1 1 8.49,9",
        "heart" => "M12,20 C12,20 4,14.5 4,8.8 C4,6 6.2,4 8.8,4 C10.5,4 11.5,5 12,6.2 C12.5,5 13.5,4 15.2,4 C17.8,4 20,6 20,8.8 C20,14.5 12,20 12,20 Z",
        "sparkles" => "M12,3 L13.8,8.2 L19,10 L13.8,11.8 L12,17 L10.2,11.8 L5,10 L10.2,8.2 Z",
        "settings" => "M12,8.5 C13.9,8.5 15.5,10.1 15.5,12 C15.5,13.9 13.9,15.5 12,15.5 C10.1,15.5 8.5,13.9 8.5,12 C8.5,10.1 10.1,8.5 12,8.5 Z M12,3 L12,5.5 M12,18.5 L12,21 M3,12 L5.5,12 M18.5,12 L21,12 M5.6,5.6 L7.4,7.4 M16.6,16.6 L18.4,18.4 M18.4,5.6 L16.6,7.4 M7.4,16.6 L5.6,18.4",
        "sliders" => "M4,7 L20,7 M8,4 L8,10 M4,12 L20,12 M15,9 L15,15 M4,17 L20,17 M10,14 L10,20",
        "wifi" => "M2.5,9 C7.5,4.5 16.5,4.5 21.5,9 M5.8,12.5 C9.2,9.4 14.8,9.4 18.2,12.5 M9.2,16 C10.8,14.6 13.2,14.6 14.8,16 M12,19.2 A1.2,1.2 0 1 1 11.99,19.2",
        "bluetooth" => "M7,7 L17,17 L12,21 L12,3 L17,7 L7,17",
        "dnd" | "moon" | "sleep" => "M15,4 C10.5,4.5 7,8.4 7,13 C7,17.9 11.1,21.5 16,20.8 C13.2,19.6 11.5,16.8 11.5,13.6 C11.5,9.8 13.7,6.5 17,5 C16.3,4.3 15.7,4 15,4 Z",
        "sun" | "brightness" => "M12,7.5 C14.5,7.5 16.5,9.5 16.5,12 C16.5,14.5 14.5,16.5 12,16.5 C9.5,16.5 7.5,14.5 7.5,12 C7.5,9.5 9.5,7.5 12,7.5 Z M12,2.5 L12,4.5 M12,19.5 L12,21.5 M2.5,12 L4.5,12 M19.5,12 L21.5,12 M5.3,5.3 L6.8,6.8 M17.2,17.2 L18.7,18.7 M18.7,5.3 L17.2,6.8 M6.8,17.2 L5.3,18.7",
        "coffee" => "M4,8 L16,8 L16,15 C16,18.3 13.3,20 10,20 C6.7,20 4,18.3 4,15 Z M16,9 L18.5,9 C19.9,9 21,10.1 21,11.5 C21,12.9 19.9,14 18.5,14 L16,14 M8,4 L8,6 M12,4 L12,6",
        "gamepad" => "M6,8 L18,8 C20.2,8 22,9.8 22,12 L21,17 C20.8,18.1 19.8,19 18.6,19 C17.7,19 16.9,18.5 16.5,17.7 L15,15 L9,15 L7.5,17.7 C7.1,18.5 6.3,19 5.4,19 C4.2,19 3.2,18.1 3,17 L2,12 C2,9.8 3.8,8 6,8 Z M7,10.5 L7,13.5 M5.5,12 L8.5,12 M16,11.2 A0.9,0.9 0 1 1 15.99,11.2 M18.2,12.8 A0.9,0.9 0 1 1 18.19,12.8",
        "volume" | "volume_high" => "M3,9 L3,15 L7,15 L12,19.5 L12,4.5 L7,9 Z M15.2,8.5 C17,10 17,14 15.2,15.5 M18,6 C21,8.8 21,15.2 18,18",
        "mute" | "volume_mute" => "M3,9 L3,15 L7,15 L12,19.5 L12,4.5 L7,9 Z M16,9 L21,15 M21,9 L16,15",
        "cpu" => "M7,7 L17,7 L17,17 L7,17 Z M9.5,3 L9.5,7 M14.5,3 L14.5,7 M9.5,17 L9.5,21 M14.5,17 L14.5,21 M3,9.5 L7,9.5 M3,14.5 L7,14.5 M17,9.5 L21,9.5 M17,14.5 L21,14.5",
        "gauge" | "memory" => "M4,15 C4,10.6 7.6,7 12,7 C16.4,7 20,10.6 20,15 M12,15 L16,10 M9,18.5 L15,18.5",
        "battery" => "M6,5 L17,5 L17,19 L6,19 Z M17,9 L20,9 L20,15 L17,15 M9,9 L14,9 L14,15 L9,15 Z",
        "bell" => "M6,16 L18,16 L17,14 L17,10 C17,7.2 14.8,5 12,5 C9.2,5 7,7.2 7,10 L7,14 Z M10,19 C10.8,20.2 13.2,20.2 14,19",
        "calendar" => "M4,5 L20,5 L20,20 L4,20 Z M8,3 L8,7 M16,3 L16,7 M4,9.5 L20,9.5",
        "search" => "M10.5,4 C14.1,4 17,6.9 17,10.5 C17,14.1 14.1,17 10.5,17 C6.9,17 4,14.1 4,10.5 C4,6.9 6.9,4 10.5,4 Z M15.2,15.2 L20,20",
        "window" => "M4,5 L20,5 L20,19 L4,19 Z M4,9 L20,9",
        "widgets" => "M4,4 L10,4 L10,10 L4,10 Z M14,4 L20,4 L20,10 L14,10 Z M4,14 L10,14 L10,20 L4,20 Z M14,14 L20,14 L20,20 L14,20 Z",
        "power" | "shutdown" => "M12,3 L12,11.5 M7.2,6.2 C4.6,8.2 4,12 5.6,15.1 C7.2,18.1 10.8,19.7 14.2,18.8 C17.6,17.9 20,14.8 20,11.3 C20,8.9 18.8,6.7 16.8,5.4",
        "lock" => "M6,10 L18,10 L18,20 L6,20 Z M8,10 L8,7 C8,4.8 9.8,3 12,3 C14.2,3 16,4.8 16,7 L16,10 M12,14 L12,16.5",
        "logout" => "M10,4 L5,4 L5,20 L10,20 M14,8 L19,12 L14,16 M9,12 L19,12",
        "reboot" | "refresh" => "M4,12 C4,7.6 7.6,4 12,4 C15.2,4 18,5.9 19.3,8.7 M20,4 L20,9 L15,9 M20,12 C20,16.4 16.4,20 12,20 C8.8,20 6,18.1 4.7,15.3",
        "random" => "M16,4 L20,4 L20,8 M4,20 L20,4 M20,16 L20,20 L16,20 M14.5,14.5 L20,20 M4,4 L9.5,9.5",
        "close" => "M6,6 L18,18 M18,6 L6,18",
        "chevron_up" => "M6,15 L12,9 L18,15",
        "chevron_down" => "M6,9 L12,15 L18,9",
        "chevron_left" => "M15,6 L9,12 L15,18",
        "chevron_right" => "M9,6 L15,12 L9,18",
        "clock" => "M12,3 C17,3 21,7 21,12 C21,17 17,21 12,21 C7,21 3,17 3,12 C3,7 7,3 12,3 Z M12,7 L12,12 L15.5,14",
        "layout" => "M4,4 L20,4 L20,20 L4,20 Z M10,4 L10,20 M10,12 L20,12",
        _ => "M12,3 L13.8,8.2 L19,10 L13.8,11.8 L12,17 L10.2,11.8 L5,10 L10.2,8.2 Z",
    };
    draw_svg_path(painter, rect, path, color, false, sw);
}

/// Crisp geometric Ambxst crest emblem (symmetric twin-peaked flame + subtle eyes).
pub fn draw_ambxst_mascot(painter: &Painter, rect: Rect, body_col: Color32, eye_col: Color32) {
    let s = rect.width().min(rect.height()) / 24.0;
    let ox = rect.center().x - 12.0 * s;
    let oy = rect.center().y - 12.0 * s;
    let p = |x: f32, y: f32| Pos2::new(ox + x * s, oy + y * s);
    let raw = [
        (12.0, 2.0),
        (16.2, 8.2),
        (20.4, 6.2),
        (18.8, 13.8),
        (16.0, 19.6),
        (12.0, 21.6),
        (8.0, 19.6),
        (5.2, 13.8),
        (3.6, 6.2),
        (7.8, 8.2),
    ];
    let poly: Vec<Pos2> = raw.iter().map(|&(x, y)| p(x, y)).collect();
    fill_fan(painter, p(12.0, 13.5), &poly, body_col);
    painter.circle_filled(p(9.6, 13.8), (1.45 * s).max(1.1), eye_col);
    painter.circle_filled(p(14.4, 13.8), (1.45 * s).max(1.1), eye_col);
}

/// Signature ML4W `dd.` accent square badge (`Ml4wIcons.MakeMl4wLogoBadge`).
pub fn draw_ml4w_badge(ui: &mut Ui, pal: &Ml4wPalette, size: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let fill = if resp.hovered() {
        pal.accent_strong
    } else {
        pal.accent
    };
    ui.painter()
        .rect_filled(r, CornerRadius::same((size * 0.28).round() as u8), fill);
    ui.painter().text(
        Pos2::new(r.center().x, r.center().y - 0.5),
        Align2::CENTER_CENTER,
        "dd.",
        FontId::proportional(size * 0.48),
        pal.on_accent,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Borderless / soft-hover vector icon button for top & side bars (ZERO default egui box!).
#[allow(clippy::too_many_arguments)]
pub fn bar_icon_btn(
    ui: &mut Ui,
    icon_name: &str,
    size: f32,
    icon_px: f32,
    icon_col: Color32,
    hover_fill: Color32,
    active_fill: Option<Color32>,
    radius: u8,
) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let bg = if let Some(af) = active_fill {
        af
    } else if resp.hovered() {
        hover_fill
    } else {
        Color32::TRANSPARENT
    };
    if bg.a() > 0 {
        ui.painter().rect_filled(r, CornerRadius::same(radius), bg);
    }
    let icon_rect = Rect::from_center_size(r.center(), Vec2::splat(icon_px));
    draw_icon(ui.painter(), icon_rect, icon_name, icon_col);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Clean icon + label pill chip for bars (strictly vertically centered).
#[allow(clippy::too_many_arguments)]
pub fn bar_chip(
    ui: &mut Ui,
    icon_name: Option<&str>,
    label: &str,
    height: f32,
    bg: Color32,
    hover_bg: Color32,
    border: Color32,
    icon_col: Color32,
    text_col: Color32,
    radius: u8,
) -> Response {
    let font = FontId::proportional(11.5);
    let galley = if label.is_empty() {
        None
    } else {
        Some(
            ui.painter()
                .layout_no_wrap(label.to_string(), font, text_col),
        )
    };
    let text_w = galley.as_ref().map(|g| g.size().x).unwrap_or(0.0);
    let icon_w = if icon_name.is_some() { 13.0 } else { 0.0 };
    let gap = if icon_name.is_some() && !label.is_empty() {
        5.0
    } else {
        0.0
    };
    let pad_x = 8.0;
    let total_w = pad_x * 2.0 + icon_w + gap + text_w;

    let (r, resp) = ui.allocate_exact_size(Vec2::new(total_w, height), Sense::click());
    let fill = if resp.hovered() { hover_bg } else { bg };
    if fill.a() > 0 {
        ui.painter()
            .rect_filled(r, CornerRadius::same(radius), fill);
    }
    if border.a() > 0 {
        ui.painter().rect_stroke(
            r,
            CornerRadius::same(radius),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
    }
    let mut x = r.left() + pad_x;
    if let Some(ico) = icon_name {
        let ir = Rect::from_center_size(
            Pos2::new(x + icon_w * 0.5, r.center().y),
            Vec2::splat(icon_w),
        );
        draw_icon(ui.painter(), ir, ico, icon_col);
        x += icon_w + gap;
    }
    if let Some(g) = galley {
        let ty = r.center().y - g.size().y * 0.5;
        ui.painter().galley(Pos2::new(x, ty), g, text_col);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Subtle 1px vertical separator between bar groups.
pub fn bar_separator(ui: &mut Ui, height: f32, color: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, height), Sense::hover());
    ui.painter().vline(
        r.center().x,
        (r.center().y - height * 0.34)..=(r.center().y + height * 0.34),
        Stroke::new(1.0_f32, color),
    );
}

/// Truncates text cleanly with a single-character ellipsis (`…`), never mid-word without indicator.
pub fn ellipsize(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars <= 1 {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    let trimmed = out.trim_end();
    out = trimmed.to_string();
    out.push('…');
    out
}

/// Draws a Caelestia inverted quarter-circle concave fillet (`0=TL, 1=TR, 2=BR, 3=BL`).
/// Built from triangles fanning from the corner vertex to the arc so fill is exact.
pub fn draw_concave_corner(painter: &Painter, rect: Rect, corner: u8, color: Color32) {
    let r = rect.width().min(rect.height());
    if r < 1.0 {
        return;
    }
    let (vx, vy, cx, cy, a0, a1) = match corner {
        0 => (
            rect.left(),
            rect.top(),
            rect.left() + r,
            rect.top() + r,
            PI,
            PI + FRAC_PI_2,
        ),
        1 => (
            rect.right(),
            rect.top(),
            rect.right() - r,
            rect.top() + r,
            -FRAC_PI_2,
            0.0,
        ),
        2 => (
            rect.right(),
            rect.bottom(),
            rect.right() - r,
            rect.bottom() - r,
            0.0,
            FRAC_PI_2,
        ),
        _ => (
            rect.left(),
            rect.bottom(),
            rect.left() + r,
            rect.bottom() - r,
            FRAC_PI_2,
            PI,
        ),
    };
    let v = Pos2::new(vx, vy);
    const SEG: usize = 12;
    let mut prev = Pos2::new(cx + r * a0.cos(), cy + r * a0.sin());
    for s in 1..=SEG {
        let t = s as f32 / SEG as f32;
        let a = a0 + (a1 - a0) * t;
        let cur = Pos2::new(cx + r * a.cos(), cy + r * a.sin());
        painter.add(Shape::convex_polygon(
            vec![v, prev, cur],
            color,
            Stroke::NONE,
        ));
        prev = cur;
    }
}

/// Material 3 circular arc gauge (270° open ring with bold centered percentage + label).
#[allow(clippy::too_many_arguments)]
pub fn draw_arc_gauge(
    ui: &mut Ui,
    label: &str,
    pct: f32,
    accent: Color32,
    track: Color32,
    text_col: Color32,
    muted: Color32,
    diameter: f32,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(diameter, diameter + 18.0), Sense::hover());
    let p = ui.painter();
    let center = Pos2::new(rect.center().x, rect.top() + diameter * 0.5);
    let rad = diameter * 0.40;
    let start = 135.0_f32.to_radians();
    let total_sweep = 270.0_f32.to_radians();

    draw_arc_stroke(p, center, rad, start, total_sweep, 6.0, track);
    let frac = (pct / 100.0).clamp(0.0, 1.0);
    if frac > 0.01 {
        draw_arc_stroke(p, center, rad, start, total_sweep * frac, 6.0, accent);
    }
    p.text(
        center,
        Align2::CENTER_CENTER,
        format!("{:.0}%", pct.clamp(0.0, 100.0)),
        FontId::proportional(14.5),
        text_col,
    );
    p.text(
        Pos2::new(rect.center().x, rect.bottom() - 7.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.0),
        muted,
    );
}

pub fn draw_arc_stroke(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    start_rad: f32,
    sweep_rad: f32,
    width: f32,
    color: Color32,
) {
    let steps = ((sweep_rad.abs() / TAU) * 48.0).ceil().max(4.0) as usize;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = start_rad + sweep_rad * (i as f32 / steps as f32);
        pts.push(Pos2::new(
            center.x + radius * a.cos(),
            center.y + radius * a.sin(),
        ));
    }
    painter.add(Shape::line(pts, Stroke::new(width, color)));
}

/// Paints an Ambxst preset-aware surface (`solid`, `glass`, `aero`, `win95_bevel`, `halftone_dots`, `halftone_manga`).
pub fn paint_ambxst_surface(
    painter: &Painter,
    rect: Rect,
    pal: &AmbxstPalette,
    fill: Color32,
    radius: CornerRadius,
    attached_top: bool,
) {
    let r = if pal.surface_style == "win95_bevel" || attached_top {
        CornerRadius::ZERO
    } else {
        radius
    };
    painter.rect_filled(rect, r, fill);

    match pal.surface_style {
        "aero" => {
            // Frutiger Aero glossy upper specular highlight band
            let gloss = Rect::from_min_max(
                rect.min,
                Pos2::new(rect.right(), rect.top() + rect.height() * 0.46),
            );
            painter.rect_filled(gloss, r, Color32::from_rgba_unmultiplied(255, 255, 255, 72));
            painter.rect_stroke(
                rect,
                r,
                Stroke::new(1.2_f32, pal.border),
                StrokeKind::Inside,
            );
        }
        "win95_bevel" => {
            // Classic Windows 95 3D raised bevel
            painter.hline(
                rect.x_range(),
                rect.top() + 0.5,
                Stroke::new(1.5_f32, pal.bevel_light),
            );
            painter.vline(
                rect.left() + 0.5,
                rect.y_range(),
                Stroke::new(1.5_f32, pal.bevel_light),
            );
            painter.hline(
                rect.x_range(),
                rect.bottom() - 0.5,
                Stroke::new(1.5_f32, pal.border),
            );
            painter.vline(
                rect.right() - 0.5,
                rect.y_range(),
                Stroke::new(1.5_f32, pal.border),
            );
        }
        "halftone_dots" | "halftone_manga" => {
            let dot_col = Color32::from_rgba_unmultiplied(
                pal.pattern_dot.r(),
                pal.pattern_dot.g(),
                pal.pattern_dot.b(),
                75,
            );
            let step = if pal.surface_style == "halftone_manga" {
                10.0
            } else {
                14.0
            };
            let clipped = painter.with_clip_rect(rect);
            let mut y = rect.top() + 6.0;
            let mut row = 0;
            while y < rect.bottom() {
                let mut x = rect.left() + if row % 2 == 0 { 6.0 } else { 6.0 + step * 0.5 };
                while x < rect.right() {
                    clipped.circle_filled(Pos2::new(x, y), 1.6, dot_col);
                    x += step;
                }
                y += step;
                row += 1;
            }
            if attached_top {
                painter.hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(pal.border_width, pal.border),
                );
            } else {
                painter.rect_stroke(
                    rect,
                    r,
                    Stroke::new(pal.border_width, pal.border),
                    StrokeKind::Inside,
                );
            }
        }
        _ => {
            if attached_top {
                painter.hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(1.0_f32, pal.border.gamma_multiply(0.85)),
                );
            } else {
                painter.rect_stroke(
                    rect,
                    r,
                    Stroke::new(pal.border_width, pal.border.gamma_multiply(0.85)),
                    StrokeKind::Inside,
                );
            }
        }
    }
}

/// Faithful Bezier port of `CaelestiaBongoCat.cs` (`220x160` viewbox):
/// exact curved cat silhouette + ears, `:3` mouth, blinking eyes, slanted desk,
/// seamless raised/slapping Bezier paws, impact burst lines, and floating `♪` note.
pub struct BongoCatVisual {
    pub left_paw_down: bool,
    pub right_paw_down: bool,
    pub bounce: f32,
    pub tilt_deg: f32,
    pub blink: f32,
    pub burst_left_alpha: f32,
    pub burst_right_alpha: f32,
    pub note_progress: f32, // 0..1 when active, <0 when hidden
}

pub fn draw_bongo_cat(painter: &Painter, rect: Rect, pal: &CaelestiaPalette, v: &BongoCatVisual) {
    let clipped = painter.with_clip_rect(rect);
    let painter = &clipped;
    let scale = (rect.width() / 220.0).min(rect.height() / 160.0);
    let ox = rect.center().x - 110.0 * scale;
    let oy = rect.center().y - 80.0 * scale;

    let tilt = v.tilt_deg.to_radians();
    let (sin_t, cos_t) = tilt.sin_cos();
    let pivot = (110.0_f32, 128.0_f32);
    let sy = 1.0 - v.bounce * 0.04;
    let sx = 1.0 + v.bounce * 0.03;

    let map = |x: f32, y: f32| -> Pos2 {
        let dx = (x - pivot.0) * sx;
        let dy = (y - pivot.1) * sy;
        let rx = dx * cos_t - dy * sin_t + pivot.0;
        let ry = dx * sin_t + dy * cos_t + pivot.1 - v.bounce * 4.5;
        Pos2::new(ox + rx * scale, oy + ry * scale)
    };

    let ink = Color32::from_rgb(0x1B, 0x17, 0x1A);
    let white = Color32::WHITE;
    let sw = (4.0 * scale).clamp(1.8, 4.2);

    // 1. Cat body + ears (exact Bezier contour from CaelestiaBongoCat.cs L106)
    let body_pts = sample_cubic_loop(&[
        (44.0, 128.0, 42.0, 102.0, 48.0, 78.0, 60.0, 64.0),
        (60.0, 64.0, 57.0, 46.0, 61.0, 32.0, 69.0, 31.0),
        (69.0, 31.0, 76.0, 30.0, 83.0, 42.0, 88.0, 52.0),
        (88.0, 52.0, 101.0, 48.0, 119.0, 48.0, 132.0, 52.0),
        (132.0, 52.0, 137.0, 42.0, 144.0, 30.0, 151.0, 31.0),
        (151.0, 31.0, 159.0, 32.0, 163.0, 46.0, 160.0, 64.0),
        (160.0, 64.0, 172.0, 78.0, 178.0, 102.0, 176.0, 128.0),
    ]);
    let mapped_body: Vec<Pos2> = body_pts.iter().map(|&(x, y)| map(x, y)).collect();
    fill_fan(painter, map(110.0, 108.0), &mapped_body, white);
    painter.add(Shape::closed_line(mapped_body, Stroke::new(sw, ink)));

    // Subtle rosy cheeks tinted from Material 3 Primary
    let blush =
        Color32::from_rgba_unmultiplied(pal.primary.r(), pal.primary.g(), pal.primary.b(), 150);
    painter.circle_filled(map(77.0, 88.0), 6.2 * scale, blush);
    painter.circle_filled(map(143.0, 88.0), 6.2 * scale, blush);

    // 2. Eyes (with blink squash) + ":3" mouth
    let eye_h = (4.2 * (1.0 - v.blink * 0.85) * scale).max(1.0);
    let eye_w = 3.8 * scale;
    for &(ex, ey) in &[(88.8_f32, 79.8_f32), (131.2_f32, 79.8_f32)] {
        let c = map(ex, ey);
        painter.rect_filled(
            Rect::from_center_size(c, Vec2::new(eye_w * 2.0, eye_h * 2.0)),
            CornerRadius::same((eye_w.min(eye_h)).round() as u8),
            ink,
        );
    }
    let mouth_pts = sample_cubic_loop(&[
        (101.0, 88.0, 101.0, 94.0, 108.0, 95.0, 110.0, 90.0),
        (110.0, 90.0, 112.0, 95.0, 119.0, 94.0, 119.0, 88.0),
    ]);
    let mapped_mouth: Vec<Pos2> = mouth_pts.iter().map(|&(x, y)| map(x, y)).collect();
    painter.add(Shape::line(
        mapped_mouth,
        Stroke::new((3.0 * scale).max(1.5), ink),
    ));

    // 3. Desk line (exact M 16,128 L 204,128)
    painter.line_segment([map(16.0, 128.0), map(204.0, 128.0)], Stroke::new(sw, ink));

    // 4. Left & Right Paws (seamless Up vs Down)
    if v.left_paw_down {
        let pts = sample_cubic_loop(&[
            (40.0, 126.0, 38.0, 117.0, 48.0, 113.0, 59.0, 115.0),
            (59.0, 115.0, 69.0, 117.0, 74.0, 124.0, 72.0, 132.0),
            (72.0, 132.0, 70.0, 139.0, 58.0, 141.0, 48.0, 139.0),
            (48.0, 139.0, 40.0, 137.0, 41.0, 132.0, 40.0, 126.0),
        ]);
        let mp: Vec<Pos2> = pts.iter().map(|&(x, y)| map(x, y)).collect();
        fill_fan(painter, map(56.0, 127.0), &mp, white);
        painter.add(Shape::closed_line(mp, Stroke::new(sw, ink)));
    } else {
        let pts = sample_cubic_loop(&[
            (51.0, 114.0, 33.0, 114.0, 24.0, 102.0, 27.0, 89.0),
            (27.0, 89.0, 30.0, 78.0, 42.0, 76.0, 50.0, 83.0),
            (50.0, 83.0, 54.0, 87.0, 55.0, 94.0, 54.0, 101.0),
        ]);
        let mp: Vec<Pos2> = pts.iter().map(|&(x, y)| map(x, y)).collect();
        fill_fan(painter, map(44.0, 98.0), &mp, white);
        painter.add(Shape::line(mp, Stroke::new(sw, ink)));
    }

    if v.right_paw_down {
        let pts = sample_cubic_loop(&[
            (180.0, 126.0, 182.0, 117.0, 172.0, 113.0, 161.0, 115.0),
            (161.0, 115.0, 151.0, 117.0, 146.0, 124.0, 148.0, 132.0),
            (148.0, 132.0, 150.0, 139.0, 162.0, 141.0, 172.0, 139.0),
            (172.0, 139.0, 180.0, 137.0, 179.0, 132.0, 180.0, 126.0),
        ]);
        let mp: Vec<Pos2> = pts.iter().map(|&(x, y)| map(x, y)).collect();
        fill_fan(painter, map(164.0, 127.0), &mp, white);
        painter.add(Shape::closed_line(mp, Stroke::new(sw, ink)));
    } else {
        let pts = sample_cubic_loop(&[
            (169.0, 114.0, 187.0, 114.0, 196.0, 102.0, 193.0, 89.0),
            (193.0, 89.0, 190.0, 78.0, 178.0, 76.0, 170.0, 83.0),
            (170.0, 83.0, 166.0, 87.0, 165.0, 94.0, 166.0, 101.0),
        ]);
        let mp: Vec<Pos2> = pts.iter().map(|&(x, y)| map(x, y)).collect();
        fill_fan(painter, map(176.0, 98.0), &mp, white);
        painter.add(Shape::line(mp, Stroke::new(sw, ink)));
    }

    // 5. Impact slap burst lines (exact CaelestiaBongoCat.cs L205-220)
    if v.burst_left_alpha > 0.02 {
        let c = Color32::from_rgba_unmultiplied(
            pal.primary.r(),
            pal.primary.g(),
            pal.primary.b(),
            (v.burst_left_alpha.clamp(0.0, 1.0) * 255.0) as u8,
        );
        let bsw = (2.6 * scale).max(1.4);
        painter.line_segment([map(33.0, 134.0), map(24.0, 139.0)], Stroke::new(bsw, c));
        painter.line_segment([map(38.0, 141.0), map(32.0, 148.0)], Stroke::new(bsw, c));
        painter.line_segment([map(48.0, 144.0), map(46.0, 152.0)], Stroke::new(bsw, c));
    }
    if v.burst_right_alpha > 0.02 {
        let c = Color32::from_rgba_unmultiplied(
            pal.secondary.r(),
            pal.secondary.g(),
            pal.secondary.b(),
            (v.burst_right_alpha.clamp(0.0, 1.0) * 255.0) as u8,
        );
        let bsw = (2.6 * scale).max(1.4);
        painter.line_segment([map(187.0, 134.0), map(196.0, 139.0)], Stroke::new(bsw, c));
        painter.line_segment([map(182.0, 141.0), map(188.0, 148.0)], Stroke::new(bsw, c));
        painter.line_segment([map(172.0, 144.0), map(174.0, 152.0)], Stroke::new(bsw, c));
    }

    // 6. Floating music note (♪) rising smoothly on tap / beat
    if v.note_progress >= 0.0 && v.note_progress < 1.0 {
        let alpha = ((1.0 - v.note_progress) * 240.0).clamp(0.0, 255.0) as u8;
        let ncol = Color32::from_rgba_unmultiplied(
            pal.primary.r(),
            pal.primary.g(),
            pal.primary.b(),
            alpha,
        );
        let nx = ox + (168.0 + (v.note_progress * PI * 2.0).sin() * 6.0) * scale;
        let ny = oy + (48.0 - v.note_progress * 26.0) * scale;
        painter.text(
            Pos2::new(nx, ny),
            Align2::CENTER_CENTER,
            "♪",
            FontId::proportional((18.0 * scale).max(12.0)),
            ncol,
        );
    }
}

#[allow(clippy::type_complexity)]
fn sample_cubic_loop(segs: &[(f32, f32, f32, f32, f32, f32, f32, f32)]) -> Vec<(f32, f32)> {
    const N: usize = 8;
    let mut out = Vec::with_capacity(segs.len() * N + 1);
    for (idx, &(x0, y0, x1, y1, x2, y2, x3, y3)) in segs.iter().enumerate() {
        if idx == 0 {
            out.push((x0, y0));
        }
        for s in 1..=N {
            let t = s as f32 / N as f32;
            let mt = 1.0 - t;
            let bx =
                mt * mt * mt * x0 + 3.0 * mt * mt * t * x1 + 3.0 * mt * t * t * x2 + t * t * t * x3;
            let by =
                mt * mt * mt * y0 + 3.0 * mt * mt * t * y1 + 3.0 * mt * t * t * y2 + t * t * t * y3;
            out.push((bx, by));
        }
    }
    out
}

/// Seam-free, spike-free triangle fan fill built directly as an `egui::Mesh`.
/// Avoids `Shape::convex_polygon` miter-feathering spikes on acute/curved vertices.
fn fill_fan(painter: &Painter, center: Pos2, poly: &[Pos2], color: Color32) {
    if poly.len() < 3 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color);
    for &pt in poly {
        mesh.colored_vertex(pt, color);
    }
    let n = poly.len() as u32;
    for i in 0..n {
        let a = 1 + i;
        let b = 1 + ((i + 1) % n);
        mesh.add_triangle(0, a, b);
    }
    painter.add(Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipsize_truncates_cleanly_with_unicode_ellipsis() {
        assert_eq!(ellipsize("Short", 10), "Short");
        assert_eq!(ellipsize("bin - Dosya Gezgini", 14), "bin - Dosya G…");
        assert_eq!(ellipsize("Remove WebView And", 12), "Remove WebV…");
    }

    #[test]
    fn svg_tokenizer_parses_paths_cleanly() {
        let t = tokenize_svg("M4,11 L12,4 C1,2 3,4 5,6 Z");
        assert_eq!(t[0], "M");
        assert_eq!(t[1], "4");
        assert_eq!(t[2], "11");
        assert_eq!(t[3], "L");
        assert_eq!(t.last().map(String::as_str), Some("Z"));
    }
}
