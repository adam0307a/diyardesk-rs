//! Small native on-screen display (OSD) toast used for quick theme switching
//! (`Ctrl+Alt+← / →`). A layered, topmost, click-through, non-activating Win32 popup that
//! fades in, holds and fades out on its own via `WM_TIMER` — no notification center entry.
//!
//! The window lives on the thread that first calls [`show_osd`] (the daemon thread, which
//! already pumps messages).

use std::time::{Duration, Instant};

/// Fade-in / hold / fade-out timeline of a toast.
pub const FADE_IN: Duration = Duration::from_millis(120);
pub const HOLD: Duration = Duration::from_millis(1100);
pub const FADE_OUT: Duration = Duration::from_millis(380);
const MAX_ALPHA: f32 = 235.0;

/// Opacity (0..=235) of a toast `elapsed` after it was shown; `None` once it has finished.
pub fn osd_alpha(elapsed: Duration) -> Option<u8> {
    let t = elapsed.as_secs_f32();
    let fi = FADE_IN.as_secs_f32();
    let hold_end = fi + HOLD.as_secs_f32();
    let end = hold_end + FADE_OUT.as_secs_f32();
    let k = if t < fi {
        t / fi
    } else if t < hold_end {
        1.0
    } else if t < end {
        1.0 - (t - hold_end) / FADE_OUT.as_secs_f32()
    } else {
        return None;
    };
    Some((k.clamp(0.0, 1.0) * MAX_ALPHA).round() as u8)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::wallpaper::enumerate_monitors;
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::Mutex;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, DrawTextW,
        EndPaint, FillRect, GetDC, InvalidateRect, ReleaseDC, SelectObject, SetBkMode,
        SetTextColor, SetWindowRgn, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DT_CALCRECT, DT_CENTER,
        DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FW_NORMAL, FW_SEMIBOLD, HDC,
        HFONT, PAINTSTRUCT, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, KillTimer, RegisterClassExW, SetLayeredWindowAttributes,
        SetTimer, SetWindowPos, ShowWindow, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE, SW_HIDE,
        SW_SHOWNOACTIVATE, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    const TIMER_ID: usize = 0x05D;
    const CLASS: &str = "DiyarDeskOsdToast";

    struct ToastState {
        title: String,
        subtitle: String,
        started: Instant,
        scale: f32,
    }

    static STATE: Mutex<Option<ToastState>> = Mutex::new(None);

    thread_local! {
        static HWND_CELL: RefCell<isize> = const { RefCell::new(0) };
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn make_font(px: i32, weight: u32) -> HFONT {
        let face = wide("Segoe UI");
        unsafe {
            CreateFontW(
                -px,
                0,
                0,
                0,
                weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                0,
                0,
                CLEARTYPE_QUALITY.0 as u32,
                0,
                PCWSTR(face.as_ptr()),
            )
        }
    }

    unsafe fn text_width(hdc: HDC, font: HFONT, text: &str) -> i32 {
        let old = SelectObject(hdc, font);
        let mut w: Vec<u16> = text.encode_utf16().collect();
        let mut rc = RECT::default();
        DrawTextW(
            hdc,
            &mut w,
            &mut rc,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        rc.right - rc.left
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_TIMER if wp.0 == TIMER_ID => {
                let alpha = STATE
                    .lock()
                    .ok()
                    .and_then(|s| s.as_ref().and_then(|st| osd_alpha(st.started.elapsed())));
                match alpha {
                    Some(a) => {
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), a, LWA_ALPHA);
                    }
                    None => {
                        let _ = KillTimer(hwnd, TIMER_ID);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let (title, subtitle, scale) = STATE
                    .lock()
                    .ok()
                    .and_then(|s| {
                        s.as_ref()
                            .map(|st| (st.title.clone(), st.subtitle.clone(), st.scale))
                    })
                    .unwrap_or_default();
                let mut rc = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
                let bg = CreateSolidBrush(COLORREF(0x001E1712)); // #12171E (BGR)
                FillRect(hdc, &rc, bg);
                let _ = DeleteObject(bg);
                SetBkMode(hdc, TRANSPARENT);
                let k = scale.max(0.5);
                let pad = (14.0 * k) as i32;
                let f_title = make_font((17.0 * k) as i32, FW_SEMIBOLD.0);
                let f_sub = make_font((12.0 * k) as i32, FW_NORMAL.0);
                let split = rc.top + (rc.bottom - rc.top) * 62 / 100;

                let mut r1 = RECT {
                    left: rc.left + pad,
                    top: rc.top,
                    right: rc.right - pad,
                    bottom: if subtitle.is_empty() {
                        rc.bottom
                    } else {
                        split
                    },
                };
                let old = SelectObject(hdc, f_title);
                SetTextColor(hdc, COLORREF(0x00F0E8E2)); // #E2E8F0
                let mut t: Vec<u16> = title.encode_utf16().collect();
                DrawTextW(
                    hdc,
                    &mut t,
                    &mut r1,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
                if !subtitle.is_empty() {
                    let mut r2 = RECT {
                        left: rc.left + pad,
                        top: split - (4.0 * k) as i32,
                        right: rc.right - pad,
                        bottom: rc.bottom - (8.0 * k) as i32,
                    };
                    SelectObject(hdc, f_sub);
                    SetTextColor(hdc, COLORREF(0x00F8BD38)); // #38BDF8 accent
                    let mut s: Vec<u16> = subtitle.encode_utf16().collect();
                    DrawTextW(
                        hdc,
                        &mut s,
                        &mut r2,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }
                SelectObject(hdc, old);
                let _ = DeleteObject(f_title);
                let _ = DeleteObject(f_sub);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }

    fn ensure_window() -> Option<HWND> {
        let existing = HWND_CELL.with(|c| *c.borrow());
        if existing != 0 {
            return Some(HWND(existing as *mut _));
        }
        let cls = wide(CLASS);
        unsafe {
            let hinst = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT,
                PCWSTR(cls.as_ptr()),
                PCWSTR(wide("DiyarDesk OSD").as_ptr()),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                hinst,
                None,
            )
            .ok()?;
            HWND_CELL.with(|c| *c.borrow_mut() = hwnd.0 as isize);
            Some(hwnd)
        }
    }

    pub fn show_osd(title: &str, subtitle: &str) {
        let Some(hwnd) = ensure_window() else {
            return;
        };
        let mon = enumerate_monitors().into_iter().next();
        let (ml, mt, mw, mh, scale) = mon
            .map(|m| (m.left, m.top, m.width(), m.height(), m.dpi_scale))
            .unwrap_or((0, 0, 1920, 1080, 1.0));
        let k = scale.max(0.5);

        // Size the toast to its text (clamped), centered above the taskbar area.
        let (tw, sw) = unsafe {
            let hdc = GetDC(None);
            let ft = make_font((17.0 * k) as i32, FW_SEMIBOLD.0);
            let fs = make_font((12.0 * k) as i32, FW_NORMAL.0);
            let tw = text_width(hdc, ft, title);
            let sw = text_width(hdc, fs, subtitle);
            let _ = DeleteObject(ft);
            let _ = DeleteObject(fs);
            ReleaseDC(None, hdc);
            (tw, sw)
        };
        let w =
            (tw.max(sw) + (56.0 * k) as i32).clamp((220.0 * k) as i32, (mw as f32 * 0.6) as i32);
        let h = if subtitle.is_empty() {
            48.0 * k
        } else {
            64.0 * k
        } as i32;
        let x = ml + (mw - w) / 2;
        let y = mt + mh - h - (112.0 * k) as i32;

        if let Ok(mut st) = STATE.lock() {
            *st = Some(ToastState {
                title: title.to_string(),
                subtitle: subtitle.to_string(),
                started: Instant::now(),
                scale: k,
            });
        }
        unsafe {
            let r = (14.0 * k) as i32;
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r, r);
            let _ = SetWindowRgn(hwnd, rgn, false);
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(hwnd, None, true);
            let _ = SetTimer(hwnd, TIMER_ID, 16, None);
        }
    }
}

#[cfg(windows)]
pub use imp::show_osd;

#[cfg(not(windows))]
pub fn show_osd(_title: &str, _subtitle: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osd_alpha_fades_in_holds_and_fades_out() {
        assert_eq!(osd_alpha(Duration::ZERO), Some(0));
        assert_eq!(osd_alpha(FADE_IN / 2), Some(118));
        assert_eq!(osd_alpha(FADE_IN + HOLD / 2), Some(235));
        let mid_out = FADE_IN + HOLD + FADE_OUT / 2;
        assert_eq!(osd_alpha(mid_out), Some(118));
        assert_eq!(
            osd_alpha(FADE_IN + HOLD + FADE_OUT + Duration::from_millis(1)),
            None
        );
    }
}
