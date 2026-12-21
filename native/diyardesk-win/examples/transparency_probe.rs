#![windows_subsystem = "windows"]
//! Temporary probe: does per-pixel alpha reach the desktop for an eframe/glow window?
//! Usage: transparency_probe <plain|region|dwm|region_dwm>
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Vec2};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
};

const TITLE: &str = "DD Transparency Probe";

struct Probe {
    mode: String,
    applied: bool,
    started: Instant,
}

impl eframe::App for Probe {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
    fn update(&mut self, ctx: &egui::Context, _f: &mut eframe::Frame) {
        if !self.applied && self.started.elapsed().as_millis() > 300 {
            self.applied = true;
            let title: Vec<u16> = TITLE.encode_utf16().chain(Some(0)).collect();
            if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) } {
                apply(hwnd, &self.mode);
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let p = ui.painter();
                let off = if self.mode.contains("big") {
                    Vec2::new(40.0, 120.0)
                } else {
                    Vec2::ZERO
                };
                let p = p.clone().with_clip_rect(ctx.screen_rect());
                let p = &p;
                let _ = off;
                if self.mode.contains("opaquefirst") && self.started.elapsed().as_millis() < 700 {
                    p.rect_filled(
                        ctx.screen_rect(),
                        CornerRadius::ZERO,
                        Color32::from_rgb(40, 40, 40),
                    );
                }
                // left 0..200: nothing (should show desktop)
                // 200..400: red at 50% alpha
                p.rect_filled(
                    Rect::from_min_size(Pos2::new(200.0, 20.0) + off, Vec2::new(200.0, 160.0)),
                    CornerRadius::same(16),
                    Color32::from_rgba_unmultiplied(255, 0, 0, 128),
                );
                // 400..500: opaque blue
                p.rect_filled(
                    Rect::from_min_size(Pos2::new(400.0, 20.0) + off, Vec2::new(100.0, 160.0)),
                    CornerRadius::ZERO,
                    Color32::from_rgb(0, 0, 255),
                );
            });
        ctx.request_repaint();
        if self.started.elapsed().as_millis() > 2200 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn apply(hwnd: HWND, mode: &str) {
    unsafe {
        if mode.contains("resize") {
            // shrink then grow back, like InnerSize + keep_size fighting
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                1918,
                1023,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                1920,
                1079,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            eprintln!("resized");
        }
        if mode.contains("dwm") {
            let m = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let r = DwmExtendFrameIntoClientArea(hwnd, &m);
            eprintln!("DwmExtendFrameIntoClientArea: {r:?}");
        }
        if mode.contains("region") {
            let (x, y) = if mode.contains("big") {
                (50, 150)
            } else {
                (0, 0)
            };
            let rgn = CreateRoundRectRgn(x, y, x + 700, y + 260, 30, 30);
            let _ = SetWindowRgn(hwnd, rgn, true);
            eprintln!("region set");
        }
    }
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "plain".into());
    let big = mode.contains("big");
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_position(if big {
                Pos2::ZERO
            } else {
                Pos2::new(40.0, 120.0)
            })
            .with_inner_size(if big { [1536.0, 863.0] } else { [520.0, 200.0] })
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        opts,
        Box::new(move |_cc| {
            Ok(Box::new(Probe {
                mode,
                applied: false,
                started: Instant::now(),
            }))
        }),
    )
    .unwrap();
}
