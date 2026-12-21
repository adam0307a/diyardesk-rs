use crate::gl_host::GlWallpaperHost;
use crate::plugin_host::IsolatedPluginHandle;
use crate::profile::log_write;
use crate::themes;
use crate::video::NativeVideoHost;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, OnceLock};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromRect, ValidateRect, HDC, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
const MONITORINFOF_PRIMARY: u32 = 1;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows, FindWindowExW,
    FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics,
    GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible, LoadCursorW, PostThreadMessageW, RegisterClassExW,
    SendMessageTimeoutW, SetLayeredWindowAttributes, SetParent, SetWindowLongPtrW, SetWindowPos,
    SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, WindowFromPoint, CS_HREDRAW, CS_OWNDC,
    CS_VREDRAW, GWL_EXSTYLE, GWL_STYLE, GW_HWNDNEXT, HHOOK, HTTRANSPARENT, HWND_BOTTOM,
    HWND_TOPMOST, IDC_ARROW, KBDLLHOOKSTRUCT, LWA_ALPHA, MSG, MSLLHOOKSTRUCT, SMTO_NORMAL,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_REMOTESESSION, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSEXW,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};

#[derive(Clone, Debug)]
pub struct MonitorRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub is_primary: bool,
    pub dpi_scale: f32,
}

impl MonitorRect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(64)
    }
    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(64)
    }
    pub fn resolution_key(&self) -> String {
        format!("{}x{}", self.width(), self.height())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachMode {
    Win11RaisedProgman,
    ClassicWorkerW,
    ScreenSaver,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn enable_per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Space the taskbar and docked shells (AppBars) take on each edge of `mon`, in physical
/// pixels: `[left, top, right, bottom]`.
pub fn monitor_work_insets(mon: &MonitorRect) -> [i32; 4] {
    let rc = RECT {
        left: mon.left,
        top: mon.top,
        right: mon.right,
        bottom: mon.bottom,
    };
    unsafe {
        let hmon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return [0; 4];
        }
        let w = mi.rcWork;
        [
            (w.left - mon.left).max(0),
            (w.top - mon.top).max(0),
            (mon.right - w.right).max(0),
            (mon.bottom - w.bottom).max(0),
        ]
    }
}

pub fn enumerate_monitors() -> Vec<MonitorRect> {
    let mut list: Vec<MonitorRect> = Vec::new();
    unsafe extern "system" fn cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<MonitorRect>);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            // Effective (user-chosen) scale, e.g. 1.25 at 125% — shells size their windows in
            // logical points from this, so it must not stay at 1.0 on HiDPI displays.
            let (mut dx, mut dy) = (96u32, 96u32);
            let dpi_scale = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok()
                && dx >= 48
            {
                dx as f32 / 96.0
            } else {
                1.0
            };
            out.push(MonitorRect {
                left: mi.rcMonitor.left,
                top: mi.rcMonitor.top,
                right: mi.rcMonitor.right,
                bottom: mi.rcMonitor.bottom,
                is_primary: (mi.dwFlags & MONITORINFOF_PRIMARY) != 0,
                dpi_scale,
            });
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(cb),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    if list.is_empty() {
        list.push(MonitorRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
            is_primary: true,
            dpi_scale: 1.0,
        });
    }
    // Keep primary monitor first for deterministic ordering.
    list.sort_by_key(|m| !m.is_primary);
    list
}

pub fn virtual_desktop_span() -> MonitorRect {
    unsafe {
        let l = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let t = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(64);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(64);
        MonitorRect {
            left: l,
            top: t,
            right: l + w,
            bottom: t + h,
            is_primary: true,
            dpi_scale: 1.0,
        }
    }
}

static CLASS_REGISTERED: OnceLock<()> = OnceLock::new();

fn ensure_wallpaper_class() -> Vec<u16> {
    let cls = to_wide("DiyarDeskWallpaperGL");
    CLASS_REGISTERED.get_or_init(|| unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_OWNDC | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wallpaper_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
    cls
}

unsafe extern "system" fn wallpaper_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

static SURFACE_CLASS_REGISTERED: OnceLock<()> = OnceLock::new();
const GL_SURFACE_CLASS: &str = "DiyarDeskGlSurface";

unsafe extern "system" fn gl_surface_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // GL owns every pixel: never let GDI erase or paint over the swap chain.
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        // Let hit-testing fall through to the wallpaper window / desktop below.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Creates the OpenGL render surface: a plain (non-layered) `CS_OWNDC` child that fills the
/// wallpaper window.
///
/// On Windows 11 24H2+ the wallpaper window must be a *layered* child of `Progman`, because
/// Progman has `WS_EX_NOREDIRECTIONBITMAP` and ordinary children have no surface to draw on.
/// OpenGL's `SwapBuffers` output never reaches a layered window's DWM surface, so rendering
/// straight into it leaves the desktop showing the system wallpaper. Rendering into a normal
/// child of the layered window works: the child's pixels are composed into the parent's
/// layered surface (same design as the former C# host's `GlSurfaceControl`).
fn create_gl_surface(parent: HWND, width: i32, height: i32) -> Option<HWND> {
    let cls = to_wide(GL_SURFACE_CLASS);
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        SURFACE_CLASS_REGISTERED.get_or_init(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_OWNDC | CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(gl_surface_wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
        let title = to_wide("DiyarDesk GL Surface");
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            0,
            0,
            width.max(1),
            height.max(1),
            parent,
            None,
            hinst,
            None,
        )
        .ok()
    }
}

pub struct DesktopAttachInfo {
    pub mode: AttachMode,
    pub parent: HWND,
    pub defview: HWND,
    pub progman: HWND,
}

/// Spawns `WorkerW` via Progman `0x052C` and computes whether the system uses
/// Windows 11 24H2 "raised desktop" (`Progman` child) or Classic/Win10 `WorkerW`.
pub fn detect_desktop_attach() -> Option<DesktopAttachInfo> {
    unsafe {
        let progman_cls = to_wide("Progman");
        let defview_cls = to_wide("SHELLDLL_DefView");
        let workerw_cls = to_wide("WorkerW");

        let progman = FindWindowW(PCWSTR(progman_cls.as_ptr()), PCWSTR::null()).ok()?;
        let mut res: usize = 0;
        let _ = SendMessageTimeoutW(
            progman,
            0x052C,
            WPARAM(0xD),
            LPARAM(1),
            SMTO_NORMAL,
            1000,
            Some(&mut res),
        );

        let defview_in_progman = FindWindowExW(
            progman,
            HWND::default(),
            PCWSTR(defview_cls.as_ptr()),
            PCWSTR::null(),
        )
        .unwrap_or_default();

        if !defview_in_progman.0.is_null() {
            let ex = GetWindowLongPtrW(progman, GWL_EXSTYLE) as u32;
            let worker_child = FindWindowExW(
                progman,
                HWND::default(),
                PCWSTR(workerw_cls.as_ptr()),
                PCWSTR::null(),
            )
            .unwrap_or_default();
            if (ex & WS_EX_NOREDIRECTIONBITMAP.0) != 0 || !worker_child.0.is_null() {
                return Some(DesktopAttachInfo {
                    mode: AttachMode::Win11RaisedProgman,
                    parent: progman,
                    defview: defview_in_progman,
                    progman,
                });
            }
        }

        // Classic / Win10 WorkerW lookup: find top-level window hosting SHELLDLL_DefView,
        // then pick the WorkerW right behind it.
        struct FindCtx {
            defview: HWND,
            workerw: HWND,
        }
        let mut ctx = FindCtx {
            defview: defview_in_progman,
            workerw: HWND::default(),
        };
        unsafe extern "system" fn enum_worker(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut FindCtx);
            let dv_cls = to_wide("SHELLDLL_DefView");
            let ww_cls = to_wide("WorkerW");
            if let Ok(dv) = FindWindowExW(
                hwnd,
                HWND::default(),
                PCWSTR(dv_cls.as_ptr()),
                PCWSTR::null(),
            ) {
                if !dv.0.is_null() {
                    ctx.defview = dv;
                    if let Ok(ww) = FindWindowExW(
                        HWND::default(),
                        hwnd,
                        PCWSTR(ww_cls.as_ptr()),
                        PCWSTR::null(),
                    ) {
                        if !ww.0.is_null() {
                            ctx.workerw = ww;
                            return BOOL(0);
                        }
                    }
                }
            }
            BOOL(1)
        }
        let _ = EnumWindows(Some(enum_worker), LPARAM(&mut ctx as *mut _ as isize));

        if !ctx.workerw.0.is_null() {
            return Some(DesktopAttachInfo {
                mode: AttachMode::ClassicWorkerW,
                parent: ctx.workerw,
                defview: ctx.defview,
                progman,
            });
        }

        // Fallback: attach as child of Progman behind SHELLDLL_DefView
        Some(DesktopAttachInfo {
            mode: AttachMode::Win11RaisedProgman,
            parent: progman,
            defview: ctx.defview,
            progman,
        })
    }
}

pub struct WallpaperWindow {
    pub hwnd: HWND,
    /// Non-layered child filling `hwnd` that OpenGL renders into (see `create_gl_surface`).
    pub surface: HWND,
    pub monitor: MonitorRect,
    pub attach_mode: AttachMode,
    pub defview: HWND,
    pub progman: HWND,
    pub gl: Option<GlWallpaperHost>,
    pub plugin_host: Option<IsolatedPluginHandle>,
    pub video: NativeVideoHost,
    pub paused: bool,
    pub low_mode: bool,
    pub duplicate_icons: bool,
    pub current_theme: String,
}

impl WallpaperWindow {
    pub fn create(
        monitor: MonitorRect,
        screensaver: bool,
        low_mode: bool,
        duplicate_icons: bool,
    ) -> Result<Self, String> {
        let cls = ensure_wallpaper_class();
        let title = to_wide("DiyarDesk Wallpaper");
        let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };

        let (hwnd, attach_mode, defview, progman) = if screensaver {
            let hwnd = unsafe {
                CreateWindowExW(
                    ws_ex_topmost_flags(),
                    PCWSTR(cls.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WS_POPUP | WS_VISIBLE,
                    monitor.left,
                    monitor.top,
                    monitor.width(),
                    monitor.height(),
                    HWND::default(),
                    None,
                    hinst,
                    None,
                )
                .map_err(|e| format!("CreateWindowExW screensaver failed: {}", e))?
            };
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    monitor.left,
                    monitor.top,
                    monitor.width(),
                    monitor.height(),
                    SWP_SHOWWINDOW,
                );
            }
            (
                hwnd,
                AttachMode::ScreenSaver,
                HWND::default(),
                HWND::default(),
            )
        } else {
            let attach = detect_desktop_attach()
                .ok_or_else(|| "Unable to locate Windows desktop Progman/WorkerW".to_string())?;

            let mut parent_rc = RECT::default();
            unsafe {
                let _ = GetWindowRect(attach.parent, &mut parent_rc);
            }
            let rel_x = monitor.left - parent_rc.left;
            let rel_y = monitor.top - parent_rc.top;

            let ex_style = match attach.mode {
                AttachMode::Win11RaisedProgman => {
                    WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
                }
                _ => WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            };

            let hwnd = unsafe {
                CreateWindowExW(
                    ex_style,
                    PCWSTR(cls.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WS_POPUP,
                    monitor.left,
                    monitor.top,
                    monitor.width(),
                    monitor.height(),
                    HWND::default(),
                    None,
                    hinst,
                    None,
                )
                .map_err(|e| format!("CreateWindowExW wallpaper failed: {}", e))?
            };

            unsafe {
                // Convert to child of Progman/WorkerW cleanly.
                let mut style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
                style = (style & !WS_POPUP.0) | WS_CHILD.0 | WS_VISIBLE.0;
                SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);

                if attach.mode == AttachMode::Win11RaisedProgman {
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                }

                let _ = SetParent(hwnd, attach.parent);
                let insert_after = if attach.mode == AttachMode::Win11RaisedProgman
                    && !attach.defview.0.is_null()
                {
                    attach.defview
                } else {
                    HWND_BOTTOM
                };
                let _ = SetWindowPos(
                    hwnd,
                    insert_after,
                    rel_x,
                    rel_y,
                    monitor.width(),
                    monitor.height(),
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                if attach.mode == AttachMode::Win11RaisedProgman {
                    push_progman_workerw_bottom(attach.progman);
                }
            }

            log_write(&format!(
                "WallpaperWindow created ({:?}) at ({}, {}, {}x{})",
                attach.mode,
                monitor.left,
                monitor.top,
                monitor.width(),
                monitor.height()
            ));
            (hwnd, attach.mode, attach.defview, attach.progman)
        };

        let mut mon = monitor;
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi >= 96 {
            mon.dpi_scale = (dpi as f32) / 96.0;
        }

        let surface = create_gl_surface(hwnd, mon.width(), mon.height()).unwrap_or_else(|| {
            log_write("WARNING: GL surface child creation failed; rendering into wallpaper window");
            hwnd
        });
        let gl =
            GlWallpaperHost::create(surface.0 as isize, mon.width(), mon.height(), mon.dpi_scale);
        if let Some(ref g) = gl {
            g.set_low_mode(low_mode);
        } else {
            log_write("WARNING: GlWallpaperHost::create returned None");
        }

        Ok(Self {
            hwnd,
            surface,
            monitor: mon,
            attach_mode,
            defview,
            progman,
            gl,
            plugin_host: None,
            video: NativeVideoHost::empty(),
            paused: false,
            low_mode,
            duplicate_icons,
            current_theme: String::new(),
        })
    }

    pub fn is_alive(&self) -> bool {
        unsafe { !self.hwnd.0.is_null() && IsWindow(self.hwnd).as_bool() }
    }

    pub fn ensure_z_order(&self) {
        if self.attach_mode != AttachMode::Win11RaisedProgman || !self.is_alive() {
            return;
        }
        unsafe {
            if !self.defview.0.is_null() && IsWindow(self.defview).as_bool() {
                let next = GetWindow(self.defview, GW_HWNDNEXT).unwrap_or_default();
                if next != self.hwnd {
                    let _ = SetWindowPos(
                        self.hwnd,
                        self.defview,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            push_progman_workerw_bottom(self.progman);
        }
    }

    pub fn load_theme(
        &mut self,
        theme_id: &str,
        themes_dir: &Path,
        settings_msg: &str,
        transition_msg: &str,
        prefer_mpv: bool,
        video_rate: f32,
    ) {
        self.current_theme = theme_id.to_string();
        if themes::is_native_video_theme(themes_dir, theme_id) {
            if let Some(mut ph) = self.plugin_host.take() {
                ph.shutdown();
            }
            if let Some(ref gl) = self.gl {
                gl.set_paused(true);
            }
            if let Some(vp) = themes::resolve_custom_video_path(themes_dir, theme_id) {
                self.video
                    .start(self.hwnd.0 as isize, &vp, prefer_mpv, video_rate);
                self.video.set_paused(self.paused);
            }
            return;
        }

        self.video.stop();
        let custom_msg = themes::build_custom_gl_message(themes_dir, theme_id);
        let rust_plugin_target = custom_msg.as_deref().and_then(|raw| {
            let v: serde_json::Value = serde_json::from_str(raw).ok()?;
            if v.get("engine").and_then(|x| x.as_str()) == Some("opengl-rust") {
                let dir = v.get("dir").and_then(|x| x.as_str())?.to_string();
                let entry = v.get("entry").and_then(|x| x.as_str())?.to_string();
                Some((std::path::PathBuf::from(dir), entry))
            } else {
                None
            }
        });
        if let Some((ref dir, ref entry)) = rust_plugin_target {
            let reuse = self
                .plugin_host
                .as_mut()
                .is_some_and(|ph| ph.matches(dir, entry) && ph.is_alive());
            if !reuse {
                if let Some(mut old) = self.plugin_host.take() {
                    old.shutdown();
                }
                if let Some(slot) = self.gl.as_ref().and_then(|g| g.plugin_frame_slot()) {
                    match IsolatedPluginHandle::start(
                        dir,
                        entry,
                        self.monitor.width(),
                        self.monitor.height(),
                        self.monitor.dpi_scale,
                        slot,
                    ) {
                        Ok(ph) => {
                            ph.set_low_mode(self.low_mode);
                            ph.set_paused(self.paused);
                            ph.send_json(settings_msg);
                            self.plugin_host = Some(ph);
                        }
                        Err(e) => {
                            log_write(&format!("[PLUGIN] Failed to start isolated host: {e}"));
                        }
                    }
                }
            } else if let Some(ref ph) = self.plugin_host {
                ph.set_low_mode(self.low_mode);
                ph.set_paused(self.paused);
                ph.send_json(settings_msg);
            }
        } else if let Some(mut old) = self.plugin_host.take() {
            old.shutdown();
        }

        if let Some(ref gl) = self.gl {
            gl.post_json(transition_msg);
            if let Some(ref msg) = custom_msg {
                gl.post_json(msg);
            } else {
                let msg = serde_json::json!({ "t": "theme", "id": theme_id }).to_string();
                gl.post_json(&msg);
            }
            gl.post_json(settings_msg);
            gl.set_paused(self.paused);
        }
    }

    pub fn post_json(&self, json: &str) {
        if !self.video.is_active() {
            if let Some(ref gl) = self.gl {
                gl.post_json(json);
            }
            if let Some(ref ph) = self.plugin_host {
                ph.send_json(json);
            }
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if self.video.is_active() {
            self.video.set_paused(paused);
        } else if let Some(ref gl) = self.gl {
            gl.set_paused(paused);
        }
        if let Some(ref ph) = self.plugin_host {
            ph.set_paused(paused);
        }
    }

    pub fn set_low_mode(&mut self, low: bool) {
        self.low_mode = low;
        if let Some(ref gl) = self.gl {
            gl.set_low_mode(low);
        }
        if let Some(ref ph) = self.plugin_host {
            ph.set_low_mode(low);
        }
    }

    pub fn tick_video(&self) {
        if self.video.is_active() {
            self.video.tick_loop();
        }
    }

    pub fn poll_plugin_health(&mut self) {
        let dead = self.plugin_host.as_mut().is_some_and(|ph| !ph.is_alive());
        if dead {
            if let Some(mut ph) = self.plugin_host.take() {
                log_write("[PLUGIN] Isolated plugin host exited; showing fallback shader");
                ph.shutdown();
            }
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(mut ph) = self.plugin_host.take() {
            ph.shutdown();
        }
        self.video.stop();
        self.gl = None;
        if !self.hwnd.0.is_null() {
            unsafe {
                // Destroys the GL surface child too.
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
            self.surface = HWND::default();
        }
    }
}

impl Drop for WallpaperWindow {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn ws_ex_topmost_flags() -> windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE {
    WS_EX_TOOLWINDOW
}

unsafe fn push_progman_workerw_bottom(progman: HWND) {
    if progman.0.is_null() {
        return;
    }
    let cls = to_wide("WorkerW");
    let mut cur = HWND::default();
    for _ in 0..8 {
        match FindWindowExW(progman, cur, PCWSTR(cls.as_ptr()), PCWSTR::null()) {
            Ok(w) if !w.0.is_null() => {
                let _ = SetWindowPos(
                    w,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                cur = w;
            }
            _ => break,
        }
    }
}

/// Evaluates whether the desktop on `monitor` is occluded (RDP, Battery Saver, fullscreen foreground,
/// or 8x6 multi-window grid coverage >= 95% normal / >= 80% eco mode).
/// Stops `EnumWindows` at `Progman`/`WorkerW` hosting `SHELLDLL_DefView` so `Win+D` windows behind desktop
/// never falsely pause the wallpaper.
pub fn check_auto_pause_reason(
    monitor: &MonitorRect,
    own_hwnds: &[isize],
    low_mode: bool,
) -> Option<&'static str> {
    unsafe {
        if GetSystemMetrics(SM_REMOTESESSION) != 0 {
            return Some("rdp");
        }
        let mut sps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut sps).is_ok() && sps.SystemStatusFlag == 1 {
            return Some("battery_saver");
        }

        // Fast foreground fullscreen check
        let fg = GetForegroundWindow();
        if !fg.0.is_null()
            && !is_desktop_or_shell_hwnd(fg)
            && !own_hwnds.contains(&(fg.0 as isize))
            && IsWindowVisible(fg).as_bool()
            && !IsIconic(fg).as_bool()
            && !is_window_cloaked(fg)
        {
            let rc = extended_window_rect(fg);
            if rc.left <= monitor.left + 2
                && rc.top <= monitor.top + 2
                && rc.right >= monitor.right - 2
                && rc.bottom >= monitor.bottom - 2
            {
                return Some("fullscreen");
            }
        }

        // 8x6 (48-point) multi-window coverage grid
        struct GridCtx<'a> {
            mon: &'a MonitorRect,
            own: &'a [isize],
            covered: [bool; 48],
            count: usize,
        }
        let mut ctx = GridCtx {
            mon: monitor,
            own: own_hwnds,
            covered: [false; 48],
            count: 0,
        };

        unsafe extern "system" fn enum_occ(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut GridCtx);
            // Stop at desktop layer so Win+D windows behind desktop don't count!
            if is_desktop_host_hwnd(hwnd) {
                return BOOL(0);
            }
            if ctx.own.contains(&(hwnd.0 as isize)) {
                return BOOL(1);
            }
            if !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || is_window_cloaked(hwnd)
            {
                return BOOL(1);
            }
            if is_shell_chrome_class(hwnd) {
                return BOOL(1);
            }
            let rc = extended_window_rect(hwnd);
            if rc.right <= ctx.mon.left
                || rc.left >= ctx.mon.right
                || rc.bottom <= ctx.mon.top
                || rc.top >= ctx.mon.bottom
            {
                return BOOL(1);
            }
            if (rc.right - rc.left) < 120 || (rc.bottom - rc.top) < 80 {
                return BOOL(1);
            }
            let w = ctx.mon.width() as f32;
            let h = ctx.mon.height() as f32;
            for gy in 0..6 {
                let py = ctx.mon.top + (((gy as f32 + 0.5) / 6.0) * h) as i32;
                if py < rc.top || py >= rc.bottom {
                    continue;
                }
                for gx in 0..8 {
                    let idx = gy * 8 + gx;
                    if ctx.covered[idx] {
                        continue;
                    }
                    let px = ctx.mon.left + (((gx as f32 + 0.5) / 8.0) * w) as i32;
                    if px >= rc.left && px < rc.right {
                        ctx.covered[idx] = true;
                        ctx.count += 1;
                    }
                }
            }
            if ctx.count >= 48 {
                BOOL(0)
            } else {
                BOOL(1)
            }
        }

        let _ = EnumWindows(Some(enum_occ), LPARAM(&mut ctx as *mut _ as isize));
        let threshold = if low_mode { 38 } else { 45 }; // ~80% vs ~94%
        if ctx.count >= threshold {
            return Some("occluded");
        }
        None
    }
}

/// Enumerates visible uncloaked non-minimized top-level windows for Window-Aware themes.
pub fn poll_windows_json(monitor: &MonitorRect, own_hwnds: &[isize]) -> String {
    struct WinCtx<'a> {
        mon: &'a MonitorRect,
        own: &'a [isize],
        rects: Vec<[i64; 5]>,
    }
    let mut ctx = WinCtx {
        mon: monitor,
        own: own_hwnds,
        rects: Vec::new(),
    };
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut WinCtx);
        if is_desktop_host_hwnd(hwnd) {
            return BOOL(0);
        }
        if ctx.rects.len() >= 16 || ctx.own.contains(&(hwnd.0 as isize)) {
            return BOOL(1);
        }
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_window_cloaked(hwnd) {
            return BOOL(1);
        }
        if is_shell_chrome_class(hwnd) {
            return BOOL(1);
        }
        let rc = extended_window_rect(hwnd);
        let l = rc.left.max(ctx.mon.left) - ctx.mon.left;
        let t = rc.top.max(ctx.mon.top) - ctx.mon.top;
        let r = rc.right.min(ctx.mon.right) - ctx.mon.left;
        let b = rc.bottom.min(ctx.mon.bottom) - ctx.mon.top;
        if r - l >= 120 && b - t >= 80 {
            ctx.rects
                .push([hwnd.0 as i64, l as i64, t as i64, r as i64, b as i64]);
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    serde_json::json!({
        "t": "windows",
        "r": ctx.rects,
    })
    .to_string()
}

unsafe fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetClassNameW(hwnd, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

unsafe fn is_desktop_host_hwnd(hwnd: HWND) -> bool {
    let cls = window_class_name(hwnd);
    if cls == "Progman" {
        return true;
    }
    if cls == "WorkerW" {
        let dv_cls = to_wide("SHELLDLL_DefView");
        if let Ok(dv) = FindWindowExW(
            hwnd,
            HWND::default(),
            PCWSTR(dv_cls.as_ptr()),
            PCWSTR::null(),
        ) {
            return !dv.0.is_null();
        }
    }
    false
}

unsafe fn window_title_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetWindowTextW(hwnd, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

unsafe fn is_shell_chrome_class(hwnd: HWND) -> bool {
    let cls = window_class_name(hwnd);
    if matches!(
        cls.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "NotifyIconOverflowWindow"
            | "DiyarDeskWallpaperGL"
            | "DiyarDeskGlSurface"
            | "DiyarDeskBlueLightOverlay"
    ) {
        return true;
    }
    let title = window_title_text(hwnd);
    matches!(
        title.as_str(),
        "DiyarDesk Ambxst Shell" | "DiyarDesk ML4W Shell" | "DiyarDesk Caelestia Shell"
    )
}

unsafe fn is_desktop_or_shell_hwnd(hwnd: HWND) -> bool {
    is_desktop_host_hwnd(hwnd) || is_shell_chrome_class(hwnd)
}

unsafe fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let ok = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut _ as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    ok.is_ok() && cloaked != 0
}

unsafe fn extended_window_rect(hwnd: HWND) -> RECT {
    let mut rc = RECT::default();
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut rc as *mut _ as *mut _,
        std::mem::size_of::<RECT>() as u32,
    )
    .is_ok()
    {
        return rc;
    }
    let _ = GetWindowRect(hwnd, &mut rc);
    rc
}

// ---------------------------------------------------------------------------
// Dedicated Low-Level Desktop Input Hook Thread (WH_MOUSE_LL + WH_KEYBOARD_LL)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum DesktopInputEvent {
    Mouse {
        kind: i32,
        screen_x: i32,
        screen_y: i32,
    },
    Key {
        kind: i32,
        vk: i32,
    },
}

struct HookShared {
    tx: mpsc::Sender<DesktopInputEvent>,
    text_focused: Arc<AtomicBool>,
    screensaver: bool,
}

static HOOK_SHARED: OnceLock<std::sync::Mutex<Option<HookShared>>> = OnceLock::new();

pub struct DesktopInputHook {
    thread_id: u32,
    text_focused: Arc<AtomicBool>,
}

impl DesktopInputHook {
    pub fn start(screensaver: bool) -> (Self, mpsc::Receiver<DesktopInputEvent>) {
        let (tx, rx) = mpsc::channel();
        let text_focused = Arc::new(AtomicBool::new(false));
        let (tid_tx, tid_rx) = mpsc::channel();

        let shared = HookShared {
            tx,
            text_focused: text_focused.clone(),
            screensaver,
        };
        let slot = HOOK_SHARED.get_or_init(|| std::sync::Mutex::new(None));
        if let Ok(mut g) = slot.lock() {
            *g = Some(shared);
        }

        std::thread::Builder::new()
            .name("diyardesk-input-hook".into())
            .spawn(move || unsafe {
                let tid = windows::Win32::System::Threading::GetCurrentThreadId();
                let _ = tid_tx.send(tid);
                let mouse_hook: HHOOK =
                    SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_ll_proc), None, 0)
                        .unwrap_or_default();
                let key_hook: HHOOK = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_ll_proc), None, 0)
                    .unwrap_or_default();

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                    if msg.message == WM_QUIT {
                        break;
                    }
                }
                if !mouse_hook.0.is_null() {
                    let _ = UnhookWindowsHookEx(mouse_hook);
                }
                if !key_hook.0.is_null() {
                    let _ = UnhookWindowsHookEx(key_hook);
                }
            })
            .ok();

        let thread_id = tid_rx.recv().unwrap_or(0);
        (
            Self {
                thread_id,
                text_focused,
            },
            rx,
        )
    }

    pub fn set_text_focused(&self, focused: bool) {
        self.text_focused.store(focused, Ordering::Relaxed);
    }

    pub fn stop(&self) {
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(slot) = HOOK_SHARED.get() {
            if let Ok(mut g) = slot.lock() {
                *g = None;
            }
        }
    }
}

impl Drop for DesktopInputHook {
    fn drop(&mut self) {
        self.stop();
    }
}

unsafe fn point_is_on_desktop(pt: POINT) -> bool {
    let hw = WindowFromPoint(pt);
    if hw.0.is_null() {
        return false;
    }
    let cls = window_class_name(hw);
    matches!(
        cls.as_str(),
        "Progman"
            | "WorkerW"
            | "SHELLDLL_DefView"
            | "SysListView32"
            | "DiyarDeskWallpaperGL"
            | GL_SURFACE_CLASS
    )
}

unsafe extern "system" fn mouse_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam.0 != 0 {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let kind = match msg {
            WM_MOUSEMOVE => 0,
            WM_LBUTTONDOWN => 1,
            WM_LBUTTONUP => 2,
            WM_RBUTTONDOWN => 3,
            WM_RBUTTONUP => 4,
            _ => -1,
        };
        if kind >= 0 {
            if let Some(slot) = HOOK_SHARED.get() {
                if let Ok(g) = slot.try_lock() {
                    if let Some(ref s) = *g {
                        if s.screensaver || point_is_on_desktop(info.pt) {
                            let _ = s.tx.send(DesktopInputEvent::Mouse {
                                kind,
                                screen_x: info.pt.x,
                                screen_y: info.pt.y,
                            });
                        }
                    }
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

unsafe extern "system" fn key_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam.0 != 0 {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let kind = match msg {
            WM_KEYDOWN => 0,
            WM_KEYUP => 1,
            _ => -1,
        };
        if kind >= 0 {
            if let Some(slot) = HOOK_SHARED.get() {
                if let Ok(g) = slot.try_lock() {
                    if let Some(ref s) = *g {
                        if s.screensaver || s.text_focused.load(Ordering::Relaxed) {
                            let _ = s.tx.send(DesktopInputEvent::Key {
                                kind,
                                vk: info.vkCode as i32,
                            });
                        }
                    }
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

pub fn cursor_pos() -> (i32, i32) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

pub fn get_window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassLongPtrW, GetClientRect, GetParent, GCL_STYLE,
    };

    /// Regression: OpenGL must never render straight into the (layered, on 24H2) wallpaper
    /// window — its output is not composed there and the desktop shows the system wallpaper.
    /// It renders into a plain, full-size `CS_OWNDC` child instead.
    #[test]
    fn gl_surface_is_plain_full_size_child_of_layered_wallpaper_window() {
        unsafe {
            let cls = ensure_wallpaper_class();
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let parent = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                320,
                200,
                HWND::default(),
                None,
                hinst,
                None,
            )
            .expect("parent window");
            let surface = create_gl_surface(parent, 320, 200).expect("GL surface child");

            assert_ne!(surface, parent);
            assert_eq!(GetParent(surface).unwrap_or_default(), parent);
            let ex = GetWindowLongPtrW(surface, GWL_EXSTYLE) as u32;
            assert_eq!(ex & WS_EX_LAYERED.0, 0, "GL surface must not be layered");
            let style = GetWindowLongPtrW(surface, GWL_STYLE) as u32;
            assert_ne!(style & WS_CHILD.0, 0);
            assert_ne!(style & WS_VISIBLE.0, 0);
            assert_ne!(GetClassLongPtrW(surface, GCL_STYLE) as u32 & CS_OWNDC.0, 0);
            let mut rc = RECT::default();
            let _ = GetClientRect(surface, &mut rc);
            assert_eq!((rc.right - rc.left, rc.bottom - rc.top), (320, 200));
            assert_eq!(window_class_name(surface), GL_SURFACE_CLASS);

            let _ = DestroyWindow(parent);
            assert!(
                !IsWindow(surface).as_bool(),
                "surface is destroyed with its parent"
            );
        }
    }
}
