//! Pure-Rust Windows Virtual Desktop workspace switcher, global `Alt+1..5` hotkeys,
//! and 60+ FPS Hyprland-style animated fullscreen workspace transitions
//! (`slide`, `slidevert`, `zoom`, `fade`, `off`).
//!
//! Ported from legacy `DesktopHost.cs` (`RefreshCaelestiaWorkspaceHotkeys`),
//! `CaelestiaSystem.cs` (`WinVirtualDesktopBridge`), `DesktopInterop.cs`
//! (`VirtualDesktopHelper`), and `Ml4wShellWindow.cs` / `CaelestiaShellWindow.cs`
//! (`PlayWorkspaceTransition`).

use crate::profile::log_write;
use crate::shells::sys::primary_monitor;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    ScreenToClient, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, SendInput, UnregisterHotKey, HOT_KEY_MODIFIERS, INPUT,
    INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VIRTUAL_KEY, VK_D, VK_LCONTROL, VK_LEFT,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RIGHT, VK_RMENU, VK_RSHIFT,
};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    PostMessageW, RegisterClassExW, SetWindowDisplayAffinity, ShowWindow, TranslateMessage,
    HWND_MESSAGE, MSG, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WM_APP, WM_HOTKEY, WM_QUIT,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

pub const MAX_WORKSPACES: usize = 5;

pub const WS_HOTKEY_PRESETS: &[(&str, &str)] = &[
    ("alt", "Alt + 1..5"),
    ("altshift", "Alt + Shift + 1..5"),
    ("ctrlaltf", "Ctrl + Alt + F1..F5"),
    ("off", "Off"),
];

pub const WS_TRANSITION_STYLES: &[(&str, &str)] = &[
    ("slide", "Slide (Hyprland)"),
    ("slidevert", "Vertical Slide"),
    ("zoom", "Zoom"),
    ("fade", "Fade"),
    ("off", "Off"),
];

const HOTKEY_ID_BASE: i32 = 10;
const WM_RELOAD_HOTKEYS: u32 = WM_APP + 0x41;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn normalize_hotkey_preset(raw: &str) -> &'static str {
    match raw.trim().to_lowercase().as_str() {
        "altshift" => "altshift",
        "ctrlaltf" => "ctrlaltf",
        "off" => "off",
        _ => "alt",
    }
}

pub fn normalize_transition_style(raw: &str) -> &'static str {
    match raw.trim().to_lowercase().as_str() {
        "slidevert" => "slidevert",
        "zoom" => "zoom",
        "fade" => "fade",
        "off" => "off",
        _ => "slide",
    }
}

/// Evaluates Hyprland's signature `cubic-bezier(0.16, 1.0, 0.30, 1.0)` curve cleanly.
pub fn hypr_ease_out(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    // Solve B_x(u) = x via 5 Newton-Raphson iterations for P1=(0.16, 1.0), P2=(0.30, 1.0).
    let (x1, y1, x2, y2) = (0.16_f32, 1.0_f32, 0.30_f32, 1.0_f32);
    let mut u = x;
    for _ in 0..5 {
        let mu = 1.0 - u;
        let bx = 3.0 * mu * mu * u * x1 + 3.0 * mu * u * u * x2 + u * u * u;
        let dbx = 3.0 * mu * mu * x1 + 6.0 * mu * u * (x2 - x1) + 3.0 * u * u * (1.0 - x2);
        if dbx.abs() < 1e-5 {
            break;
        }
        u = (u - (bx - x) / dbx).clamp(0.0, 1.0);
    }
    let mu = 1.0 - u;
    (3.0 * mu * mu * u * y1 + 3.0 * mu * u * u * y2 + u * u * u).clamp(0.0, 1.0)
}

/// Parses a 16-byte Windows Registry binary GUID (mixed-endian layout).
pub fn guid_from_le_bytes(b: &[u8]) -> Option<GUID> {
    if b.len() < 16 {
        return None;
    }
    let d1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let d2 = u16::from_le_bytes([b[4], b[5]]);
    let d3 = u16::from_le_bytes([b[6], b[7]]);
    let d4 = [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]];
    Some(GUID::from_values(d1, d2, d3, d4))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceState {
    pub count: usize,
    pub active: usize,
    pub current_guid: GUID,
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self {
            count: 1,
            active: 0,
            current_guid: GUID::zeroed(),
        }
    }
}

fn reg_read_binary(subkey: &str, value_name: &str) -> Option<Vec<u8>> {
    unsafe {
        let sk = to_wide(subkey);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sk.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let vn = to_wide(value_name);
        let mut size = 0u32;
        let ok =
            RegQueryValueExW(hkey, PCWSTR(vn.as_ptr()), None, None, None, Some(&mut size)).is_ok();
        let out = if ok && size > 0 && size <= 4096 {
            let mut buf = vec![0u8; size as usize];
            if RegQueryValueExW(
                hkey,
                PCWSTR(vn.as_ptr()),
                None,
                None,
                Some(buf.as_mut_ptr()),
                Some(&mut size),
            )
            .is_ok()
            {
                buf.truncate(size as usize);
                Some(buf)
            } else {
                None
            }
        } else {
            None
        };
        let _ = RegCloseKey(hkey);
        out
    }
}

/// Reads the live Windows Virtual Desktop list and active desktop GUID from Registry
/// (works uniformly on Windows 10 and Windows 11 22H2 / 23H2 / 24H2 / 25H2).
pub fn get_virtual_desktop_state() -> WorkspaceState {
    const ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";
    let mut cur = reg_read_binary(ROOT, "CurrentVirtualDesktop")
        .and_then(|b| guid_from_le_bytes(&b))
        .unwrap_or_else(GUID::zeroed);

    if cur == GUID::zeroed() {
        // Fallback: Windows 10 stores CurrentVirtualDesktop under SessionInfo\<sid>\VirtualDesktops.
        const SESS_ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo";
        unsafe {
            let sk = to_wide(SESS_ROOT);
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sk.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
            .is_ok()
            {
                let mut idx = 0u32;
                loop {
                    let mut name = [0u16; 64];
                    let mut len = name.len() as u32;
                    if RegEnumKeyExW(
                        hkey,
                        idx,
                        windows::core::PWSTR(name.as_mut_ptr()),
                        &mut len,
                        None,
                        windows::core::PWSTR::null(),
                        None,
                        None,
                    )
                    .is_err()
                    {
                        break;
                    }
                    let sub = String::from_utf16_lossy(&name[..len as usize]);
                    let full = format!(r"{}\{}\VirtualDesktops", SESS_ROOT, sub);
                    if let Some(g) = reg_read_binary(&full, "CurrentVirtualDesktop")
                        .and_then(|b| guid_from_le_bytes(&b))
                    {
                        if g != GUID::zeroed() {
                            cur = g;
                            break;
                        }
                    }
                    idx += 1;
                }
                let _ = RegCloseKey(hkey);
            }
        }
    }

    let mut count = 1usize;
    let mut active = 0usize;
    if let Some(raw) = reg_read_binary(ROOT, "VirtualDesktopIDs") {
        let n = raw.len() / 16;
        if n >= 1 {
            count = n;
            for i in 0..n {
                if let Some(g) = guid_from_le_bytes(&raw[i * 16..(i + 1) * 16]) {
                    if g == cur {
                        active = i;
                        break;
                    }
                }
            }
        }
    }
    WorkspaceState {
        count,
        active,
        current_guid: cur,
    }
}

/// Pins a top-level window (such as a shell bar or transition overlay) onto the currently
/// active Windows Virtual Desktop using the documented `IVirtualDesktopManager` COM interface.
pub fn pin_window_to_current_desktop(hwnd_raw: isize, known_guid: Option<GUID>) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let guid = known_guid
        .filter(|g| *g != GUID::zeroed())
        .unwrap_or_else(|| get_virtual_desktop_state().current_guid);
    if guid == GUID::zeroed() {
        return false;
    }
    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let did_init = hr_init.is_ok();
        let res = (|| -> bool {
            let Ok(mgr) = CoCreateInstance::<_, IVirtualDesktopManager>(
                &VirtualDesktopManager,
                None,
                CLSCTX_ALL,
            ) else {
                return false;
            };
            let hwnd = HWND(hwnd_raw as *mut _);
            if let Ok(on_cur) = mgr.IsWindowOnCurrentVirtualDesktop(hwnd) {
                if on_cur.as_bool() {
                    return true;
                }
            }
            mgr.MoveWindowToDesktop(hwnd, &guid).is_ok()
        })();
        if did_init {
            CoUninitialize();
        }
        res
    }
}

// ---------------------------------------------------------------------------
// Direct COM fast-path for Windows 11 24H2/25H2 (`IVirtualDesktopManagerInternal24`)
// with automatic safe fallback to `SendInput` (`Ctrl+Win+D` / `Ctrl+Win+Left|Right`).
// ---------------------------------------------------------------------------

#[repr(C)]
struct IUnknownVtbl {
    query_interface: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const GUID,
        *mut *mut std::ffi::c_void,
    ) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
}

#[repr(C)]
struct IServiceProviderVtbl {
    base: IUnknownVtbl,
    query_service: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const GUID,
        *const GUID,
        *mut *mut std::ffi::c_void,
    ) -> HRESULT,
}

#[repr(C)]
struct IObjectArrayVtbl {
    base: IUnknownVtbl,
    get_count: unsafe extern "system" fn(*mut std::ffi::c_void, *mut u32) -> HRESULT,
    get_at: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        u32,
        *const GUID,
        *mut *mut std::ffi::c_void,
    ) -> HRESULT,
}

#[repr(C)]
struct IVirtualDesktop24Vtbl {
    base: IUnknownVtbl,
    is_view_visible: unsafe extern "system" fn(*mut std::ffi::c_void, isize, *mut i32) -> HRESULT,
    get_id: unsafe extern "system" fn(*mut std::ffi::c_void, *mut GUID) -> HRESULT,
}

#[repr(C)]
struct IVirtualDesktopManagerInternal24Vtbl {
    base: IUnknownVtbl,
    get_count: unsafe extern "system" fn(*mut std::ffi::c_void, *mut i32) -> HRESULT,
    move_view_to_desktop:
        unsafe extern "system" fn(*mut std::ffi::c_void, isize, *mut std::ffi::c_void) -> HRESULT,
    can_view_move_desktops:
        unsafe extern "system" fn(*mut std::ffi::c_void, isize, *mut i32) -> HRESULT,
    get_current_desktop:
        unsafe extern "system" fn(*mut std::ffi::c_void, *mut *mut std::ffi::c_void) -> HRESULT,
    get_desktops:
        unsafe extern "system" fn(*mut std::ffi::c_void, *mut *mut std::ffi::c_void) -> HRESULT,
    get_adjacent_desktop: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *mut std::ffi::c_void,
        i32,
        *mut *mut std::ffi::c_void,
    ) -> HRESULT,
    switch_desktop:
        unsafe extern "system" fn(*mut std::ffi::c_void, *mut std::ffi::c_void) -> HRESULT,
    switch_desktop_and_move_fg:
        unsafe extern "system" fn(*mut std::ffi::c_void, *mut std::ffi::c_void) -> HRESULT,
    create_desktop:
        unsafe extern "system" fn(*mut std::ffi::c_void, *mut *mut std::ffi::c_void) -> HRESULT,
    move_desktop:
        unsafe extern "system" fn(*mut std::ffi::c_void, *mut std::ffi::c_void, i32) -> HRESULT,
    remove_desktop: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *mut std::ffi::c_void,
        *mut std::ffi::c_void,
    ) -> HRESULT,
    find_desktop: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const GUID,
        *mut *mut std::ffi::c_void,
    ) -> HRESULT,
}

unsafe fn com_release(ptr: *mut std::ffi::c_void) {
    if !ptr.is_null() {
        let vtbl = *(ptr as *const *const IUnknownVtbl);
        ((*vtbl).release)(ptr);
    }
}

/// Instant (<5ms) COM switch on Windows 11 24H2/25H2 (exact IID match; cleanly returns `None`
/// on other builds so the safe `SendInput` fallback takes over).
fn try_switch_direct_com(target_index: usize) -> Option<GUID> {
    let clsid_immersive = GUID::from_u128(0xC2F03A33_21F5_47FA_B4BB_156362A2F239);
    let clsid_vd_internal = GUID::from_u128(0xC5E0CDCA_7B6E_41B2_9FC4_D93975CC467B);
    let iid_service_provider = GUID::from_u128(0x6D5140C1_7436_11CE_8034_00AA006009FA);
    let iid_vd_mgr_24 = GUID::from_u128(0x53F5CA0B_158F_4124_900C_057158060B27);
    let iid_vd_24 = GUID::from_u128(0x3F07F4BE_B107_441A_AF0F_39D82529072C);

    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let did_init = hr_init.is_ok();
        let result = (|| -> Option<GUID> {
            let sp_unk: windows::core::IUnknown =
                CoCreateInstance(&clsid_immersive, None, CLSCTX_ALL).ok()?;
            let mut sp_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let raw_unk = windows::core::Interface::as_raw(&sp_unk);
            let unk_vtbl = *(raw_unk as *const *const IUnknownVtbl);
            if ((*unk_vtbl).query_interface)(raw_unk, &iid_service_provider, &mut sp_ptr).is_err()
                || sp_ptr.is_null()
            {
                return None;
            }

            let mut mgr_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let sp_vtbl = *(sp_ptr as *const *const IServiceProviderVtbl);
            let qs_hr = ((*sp_vtbl).query_service)(
                sp_ptr,
                &clsid_vd_internal,
                &iid_vd_mgr_24,
                &mut mgr_ptr,
            );
            com_release(sp_ptr);
            if qs_hr.is_err() || mgr_ptr.is_null() {
                return None;
            }

            let mgr_vtbl = *(mgr_ptr as *const *const IVirtualDesktopManagerInternal24Vtbl);
            let mut cnt = 0i32;
            if ((*mgr_vtbl).get_count)(mgr_ptr, &mut cnt).is_err() {
                com_release(mgr_ptr);
                return None;
            }
            let mut guard = 0;
            while (cnt as usize) <= target_index && (cnt as usize) < MAX_WORKSPACES && guard < 5 {
                guard += 1;
                let mut created: *mut std::ffi::c_void = std::ptr::null_mut();
                if ((*mgr_vtbl).create_desktop)(mgr_ptr, &mut created).is_ok() {
                    com_release(created);
                } else {
                    break;
                }
                let _ = ((*mgr_vtbl).get_count)(mgr_ptr, &mut cnt);
            }

            let mut arr_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            if ((*mgr_vtbl).get_desktops)(mgr_ptr, &mut arr_ptr).is_err() || arr_ptr.is_null() {
                com_release(mgr_ptr);
                return None;
            }
            let arr_vtbl = *(arr_ptr as *const *const IObjectArrayVtbl);
            let mut arr_cnt = 0u32;
            let mut target_guid = None;
            if ((*arr_vtbl).get_count)(arr_ptr, &mut arr_cnt).is_ok() && arr_cnt > 0 {
                let idx = (target_index as u32).min(arr_cnt - 1);
                let mut vd_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                if ((*arr_vtbl).get_at)(arr_ptr, idx, &iid_vd_24, &mut vd_ptr).is_ok()
                    && !vd_ptr.is_null()
                {
                    let vd_vtbl = *(vd_ptr as *const *const IVirtualDesktop24Vtbl);
                    let mut g = GUID::zeroed();
                    let _ = ((*vd_vtbl).get_id)(vd_ptr, &mut g);
                    if ((*mgr_vtbl).switch_desktop)(mgr_ptr, vd_ptr).is_ok() {
                        target_guid = Some(g);
                    }
                    com_release(vd_ptr);
                }
            }
            com_release(arr_ptr);
            com_release(mgr_ptr);
            target_guid
        })();
        if did_init {
            CoUninitialize();
        }
        result
    }
}

fn send_key(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_ctrl_win_key(vk: VIRTUAL_KEY, extended: bool) {
    let ext = if extended {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    send_key(VK_LCONTROL, KEYBD_EVENT_FLAGS(0));
    send_key(VK_LWIN, KEYEVENTF_EXTENDEDKEY);
    send_key(vk, ext);
    thread::sleep(Duration::from_millis(24));
    send_key(vk, ext | KEYEVENTF_KEYUP);
    send_key(VK_LWIN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
    send_key(VK_LCONTROL, KEYEVENTF_KEYUP);
}

fn clear_blocking_modifiers() {
    let blockers = [VK_LMENU, VK_RMENU, VK_LSHIFT, VK_RSHIFT];
    for _ in 0..14 {
        let any_down = blockers
            .iter()
            .any(|vk| unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 });
        if !any_down {
            break;
        }
        thread::sleep(Duration::from_millis(14));
    }
    let mut cleared = false;
    for vk in blockers {
        if unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 } {
            send_key(vk, KEYEVENTF_KEYUP);
            cleared = true;
        }
    }
    if cleared {
        thread::sleep(Duration::from_millis(18));
    }
}

/// Switches Windows to virtual desktop `target_index` (0..4), auto-creating desktops if needed.
/// Uses instant COM fast-path when available, with automatic `Ctrl+Win` fallback.
pub fn switch_virtual_desktop(target_index: usize) -> GUID {
    let idx = target_index.min(MAX_WORKSPACES - 1);
    if let Some(g) = try_switch_direct_com(idx) {
        return g;
    }

    clear_blocking_modifiers();
    let mut st = get_virtual_desktop_state();
    let needed = (idx + 1).min(MAX_WORKSPACES).saturating_sub(st.count);
    for _ in 0..needed {
        let prev_cnt = st.count;
        send_ctrl_win_key(VK_D, false);
        for _ in 0..10 {
            thread::sleep(Duration::from_millis(35));
            st = get_virtual_desktop_state();
            if st.count > prev_cnt {
                break;
            }
        }
    }

    st = get_virtual_desktop_state();
    let diff = idx as isize - st.active as isize;
    let steps = diff.unsigned_abs().min(MAX_WORKSPACES);
    let arrow = if diff > 0 { VK_RIGHT } else { VK_LEFT };
    for i in 0..steps {
        send_ctrl_win_key(arrow, true);
        if i + 1 < steps {
            thread::sleep(Duration::from_millis(65));
        }
    }
    for _ in 0..8 {
        thread::sleep(Duration::from_millis(25));
        let cur = get_virtual_desktop_state();
        if cur.active == idx {
            return cur.current_guid;
        }
    }
    get_virtual_desktop_state().current_guid
}

// ---------------------------------------------------------------------------
// 60+ FPS Hyprland Fullscreen Workspace Transition Overlay (pure Win32 GDI DIB)
// ---------------------------------------------------------------------------

struct ScreenSurface {
    dc: HDC,
    bmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl ScreenSurface {
    unsafe fn new(w: i32, h: i32) -> Option<Self> {
        let scr_dc = GetDC(HWND::default());
        let dc = CreateCompatibleDC(scr_dc);
        let _ = ReleaseDC(HWND::default(), scr_dc);
        if dc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down BGRA
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        if bits_ptr.is_null() {
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(dc);
            return None;
        }
        let old_obj = SelectObject(dc, HGDIOBJ(bmp.0));
        let _ = SetStretchBltMode(dc, HALFTONE);
        Some(Self {
            dc,
            bmp,
            old_obj,
            bits: bits_ptr as *mut u8,
            w,
            h,
        })
    }

    unsafe fn capture_primary(&mut self, ox: i32, oy: i32) -> bool {
        let scr_dc = GetDC(HWND::default());
        let ok = BitBlt(
            self.dc,
            0,
            0,
            self.w,
            self.h,
            scr_dc,
            ox,
            oy,
            SRCCOPY | CAPTUREBLT,
        )
        .is_ok();
        let _ = ReleaseDC(HWND::default(), scr_dc);
        ok
    }

    unsafe fn slice(&self) -> &[u8] {
        std::slice::from_raw_parts(self.bits, (self.w as usize) * (self.h as usize) * 4)
    }

    unsafe fn slice_mut(&mut self) -> &mut [u8] {
        std::slice::from_raw_parts_mut(self.bits, (self.w as usize) * (self.h as usize) * 4)
    }

    unsafe fn fill_dark(&mut self, r: u8, g: u8, b: u8) {
        let px = self.slice_mut();
        for chunk in px.as_chunks_mut::<4>().0 {
            chunk[0] = b;
            chunk[1] = g;
            chunk[2] = r;
            chunk[3] = 255;
        }
    }
}

impl Drop for ScreenSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old_obj);
            let _ = DeleteObject(HGDIOBJ(self.bmp.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Blends `old_px` and `new_px` into `dst` (`t` in `0.0..=1.0`, `0` = old, `1` = new).
pub fn blend_bgra_frames(dst: &mut [u8], old_px: &[u8], new_px: &[u8], t: f32) {
    let a = (t.clamp(0.0, 1.0) * 256.0).round() as u32;
    let inv = 256 - a;
    let n = dst.len().min(old_px.len()).min(new_px.len());
    for i in 0..n {
        dst[i] = ((old_px[i] as u32 * inv + new_px[i] as u32 * a) >> 8) as u8;
    }
}

static TRANSITION_CLS: OnceLock<()> = OnceLock::new();

unsafe extern "system" fn transition_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn create_transition_window(x: i32, y: i32, w: i32, h: i32) -> Option<HWND> {
    let cls = to_wide("DiyarDeskWsTransitionWnd");
    TRANSITION_CLS.get_or_init(|| {
        let hinst = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(transition_wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
    let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
    let title = to_wide("DiyarDesk Workspace Transition");
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        PCWSTR(cls.as_ptr()),
        PCWSTR(title.as_ptr()),
        WS_POPUP,
        x,
        y,
        w,
        h,
        HWND::default(),
        None,
        hinst,
        None,
    )
    .ok()?;
    let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    Some(hwnd)
}

fn run_transition_worker(
    seq: u64,
    seq_atom: Arc<AtomicU64>,
    target: usize,
    dir: i32,
    style: &'static str,
    shell_hwnd: isize,
) {
    if style == "off" {
        let g = switch_virtual_desktop(target);
        if shell_hwnd != 0 {
            pin_window_to_current_desktop(shell_hwnd, Some(g));
        }
        return;
    }

    let mon = primary_monitor();
    let (ox, oy, w, h) = (
        mon.left,
        mon.top,
        mon.width().max(320),
        mon.height().max(240),
    );

    unsafe {
        let Some(mut old_surf) = ScreenSurface::new(w, h) else {
            let g = switch_virtual_desktop(target);
            if shell_hwnd != 0 {
                pin_window_to_current_desktop(shell_hwnd, Some(g));
            }
            return;
        };
        if !old_surf.capture_primary(ox, oy) {
            let g = switch_virtual_desktop(target);
            if shell_hwnd != 0 {
                pin_window_to_current_desktop(shell_hwnd, Some(g));
            }
            return;
        }
        let Some(mut new_surf) = ScreenSurface::new(w, h) else {
            let g = switch_virtual_desktop(target);
            if shell_hwnd != 0 {
                pin_window_to_current_desktop(shell_hwnd, Some(g));
            }
            return;
        };
        let Some(mut back_surf) = ScreenSurface::new(w, h) else {
            let g = switch_virtual_desktop(target);
            if shell_hwnd != 0 {
                pin_window_to_current_desktop(shell_hwnd, Some(g));
            }
            return;
        };

        let Some(overlay) = create_transition_window(ox, oy, w, h) else {
            let g = switch_virtual_desktop(target);
            if shell_hwnd != 0 {
                pin_window_to_current_desktop(shell_hwnd, Some(g));
            }
            return;
        };

        // 1. Hold old screen cleanly on top while Windows performs the virtual desktop switch.
        let _ = ShowWindow(overlay, SW_SHOWNOACTIVATE);
        let wnd_dc = GetDC(overlay);
        let _ = BitBlt(wnd_dc, 0, 0, w, h, old_surf.dc, 0, 0, SRCCOPY);
        let _ = ReleaseDC(overlay, wnd_dc);

        // 2. Switch real Windows Virtual Desktop + bring both overlay & shell onto the new desktop.
        let new_guid = switch_virtual_desktop(target);
        if seq_atom.load(Ordering::Relaxed) != seq {
            let _ = DestroyWindow(overlay);
            return;
        }
        pin_window_to_current_desktop(overlay.0 as isize, Some(new_guid));
        if shell_hwnd != 0 {
            pin_window_to_current_desktop(shell_hwnd, Some(new_guid));
        }

        // Wait 2 DWM frames so new desktop's windows finish painting before capturing new_surf.
        thread::sleep(Duration::from_millis(36));
        let got_new = new_surf.capture_primary(ox, oy);

        // 3. Play 60+ FPS Hyprland cubic-bezier(0.16, 1.0, 0.30, 1.0) transition!
        let dur_ms: f32 = match style {
            "slide" | "slidevert" => 310.0,
            "zoom" => 280.0,
            _ => 220.0,
        };
        let t0 = Instant::now();
        let gap = 14i32;

        loop {
            if seq_atom.load(Ordering::Relaxed) != seq {
                break;
            }
            let elapsed_ms = t0.elapsed().as_secs_f32() * 1000.0;
            let raw_t = (elapsed_ms / dur_ms).clamp(0.0, 1.0);
            let e = hypr_ease_out(raw_t);

            match style {
                "slide" if got_new => {
                    back_surf.fill_dark(10, 11, 14);
                    let step = (w + gap) as f32;
                    let old_x = (-dir as f32 * e * step).round() as i32;
                    let new_x = (dir as f32 * (1.0 - e) * step).round() as i32;
                    let _ = BitBlt(back_surf.dc, old_x, 0, w, h, old_surf.dc, 0, 0, SRCCOPY);
                    let _ = BitBlt(back_surf.dc, new_x, 0, w, h, new_surf.dc, 0, 0, SRCCOPY);
                }
                "slidevert" if got_new => {
                    back_surf.fill_dark(10, 11, 14);
                    let step = (h + gap) as f32;
                    let old_y = (-dir as f32 * e * step).round() as i32;
                    let new_y = (dir as f32 * (1.0 - e) * step).round() as i32;
                    let _ = BitBlt(back_surf.dc, 0, old_y, w, h, old_surf.dc, 0, 0, SRCCOPY);
                    let _ = BitBlt(back_surf.dc, 0, new_y, w, h, new_surf.dc, 0, 0, SRCCOPY);
                }
                "zoom" if got_new => {
                    // Scale incoming desktop 1.07 -> 1.0 with slight horizontal slide, then cross-fade.
                    let sc = 1.07 - 0.07 * e;
                    let dw = (w as f32 * sc).round() as i32;
                    let dh = (h as f32 * sc).round() as i32;
                    let dx = (w - dw) / 2 + (dir as f32 * (1.0 - e) * 72.0).round() as i32;
                    let dy = (h - dh) / 2;
                    back_surf.fill_dark(10, 11, 14);
                    let _ = StretchBlt(
                        back_surf.dc,
                        dx,
                        dy,
                        dw,
                        dh,
                        new_surf.dc,
                        0,
                        0,
                        w,
                        h,
                        SRCCOPY,
                    );
                    let scaled_new = back_surf.slice().to_vec();
                    blend_bgra_frames(back_surf.slice_mut(), old_surf.slice(), &scaled_new, e);
                }
                _ if got_new => {
                    // Smooth cross-fade
                    blend_bgra_frames(back_surf.slice_mut(), old_surf.slice(), new_surf.slice(), e);
                }
                _ => break,
            }

            let wnd_dc = GetDC(overlay);
            let _ = BitBlt(wnd_dc, 0, 0, w, h, back_surf.dc, 0, 0, SRCCOPY);
            let _ = ReleaseDC(overlay, wnd_dc);

            if raw_t >= 1.0 {
                break;
            }
            thread::sleep(Duration::from_millis(8));
        }

        let _ = DestroyWindow(overlay);
    }
}

// ---------------------------------------------------------------------------
// Global `Alt+1..5` Hotkey Thread + Unified Shell `WorkspaceController`
// ---------------------------------------------------------------------------

struct HotkeyThreadShared {
    preset: Mutex<&'static str>,
    tx: mpsc::Sender<usize>,
    wake_ctx: Option<eframe::egui::Context>,
}

static HOTKEY_CLS: OnceLock<()> = OnceLock::new();
static HOTKEY_STATE: OnceLock<Mutex<Option<Arc<HotkeyThreadShared>>>> = OnceLock::new();

fn hotkey_spec(preset: &str) -> Option<(HOT_KEY_MODIFIERS, [u32; MAX_WORKSPACES])> {
    match preset {
        "off" => None,
        "altshift" => Some((
            HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0),
            [0x31, 0x32, 0x33, 0x34, 0x35], // 1..5
        )),
        "ctrlaltf" => Some((
            HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_NOREPEAT.0),
            [0x70, 0x71, 0x72, 0x73, 0x74], // F1..F5
        )),
        _ => Some((
            HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_NOREPEAT.0),
            [0x31, 0x32, 0x33, 0x34, 0x35], // Alt+1..5
        )),
    }
}

unsafe fn apply_hotkeys(hwnd: HWND, preset: &str) {
    for i in 0..MAX_WORKSPACES {
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID_BASE + i as i32);
    }
    let Some((mods, keys)) = hotkey_spec(preset) else {
        log_write("Shell workspace hotkeys disabled (off)");
        return;
    };
    let mut ok_count = 0usize;
    for (i, &vk) in keys.iter().enumerate() {
        if RegisterHotKey(hwnd, HOTKEY_ID_BASE + i as i32, mods, vk).is_ok() {
            ok_count += 1;
        }
    }
    log_write(&format!(
        "Shell workspace hotkeys ({}): {}/{} registered",
        preset, ok_count, MAX_WORKSPACES
    ));
}

unsafe extern "system" fn ws_hotkey_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            let id = wparam.0 as i32;
            if (HOTKEY_ID_BASE..HOTKEY_ID_BASE + MAX_WORKSPACES as i32).contains(&id) {
                let idx = (id - HOTKEY_ID_BASE) as usize;
                if let Some(slot) = HOTKEY_STATE.get() {
                    if let Ok(g) = slot.lock() {
                        if let Some(shared) = g.as_ref() {
                            let _ = shared.tx.send(idx);
                            if let Some(ctx) = &shared.wake_ctx {
                                ctx.request_repaint();
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_RELOAD_HOTKEYS => {
            let preset = HOTKEY_STATE
                .get()
                .and_then(|s| s.lock().ok())
                .and_then(|g| g.as_ref().and_then(|sh| sh.preset.lock().ok().map(|p| *p)))
                .unwrap_or("alt");
            apply_hotkeys(hwnd, preset);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Turns mouse-wheel and touchpad scrolling (egui points; one wheel notch is ~40) into single
/// workspace steps, like scrolling over the workspaces module of a Linux bar. Small touchpad
/// deltas add up to a step, a direction change starts over, and steps are spaced out so a
/// fast flick does not race through every workspace.
#[derive(Debug, Default)]
pub struct WheelStepper {
    acc: f32,
    last_input: Option<Instant>,
    last_step: Option<Instant>,
}

impl WheelStepper {
    const NOTCH: f32 = 24.0;
    const IDLE_RESET: Duration = Duration::from_millis(400);
    const COOLDOWN: Duration = Duration::from_millis(180);

    /// `delta` is egui's vertical scroll (positive = wheel pushed forward / up). Returns +1
    /// (next workspace) for forward, -1 (previous) for backward, or 0.
    pub fn feed(&mut self, delta: f32, now: Instant) -> i32 {
        if delta == 0.0 {
            return 0;
        }
        let idle = self
            .last_input
            .is_none_or(|t| now.saturating_duration_since(t) > Self::IDLE_RESET);
        if idle || (self.acc != 0.0 && self.acc.signum() != delta.signum()) {
            self.acc = 0.0;
        }
        self.last_input = Some(now);
        self.acc += delta;
        if self.acc.abs() < Self::NOTCH {
            return 0;
        }
        let dir = if self.acc > 0.0 { 1 } else { -1 };
        self.acc = 0.0;
        if self
            .last_step
            .is_some_and(|t| now.saturating_duration_since(t) < Self::COOLDOWN)
        {
            return 0;
        }
        self.last_step = Some(now);
        dir
    }
}

/// Whether the mouse is over `rect` (egui points) of the shell window `hwnd`.
///
/// After a desktop switch the shell window is moved to the new virtual desktop and egui
/// forgets the pointer until the mouse moves again, so a second wheel turn without moving the
/// mouse would be ignored. Asking Windows for the cursor position covers that gap.
pub fn pointer_over_rect(
    resp: &eframe::egui::Response,
    rect: eframe::egui::Rect,
    hwnd: Option<isize>,
) -> bool {
    if resp.contains_pointer() {
        return true;
    }
    let Some(h) = hwnd.filter(|h| *h != 0) else {
        return false;
    };
    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_err() || !ScreenToClient(HWND(h as *mut _), &mut pt).as_bool() {
            return false;
        }
    }
    let ppp = resp.ctx.pixels_per_point().max(0.1);
    rect.contains(eframe::egui::pos2(pt.x as f32 / ppp, pt.y as f32 / ppp))
}

/// Manages real Windows Virtual Desktop switching, `Alt+1..5` global hotkeys, window pinning
/// across desktops, and 60+ FPS Hyprland fullscreen transitions for any desktop shell.
pub struct WorkspaceController {
    active_ws: usize,
    ws_count: usize,
    last_guid: GUID,
    hotkey_preset: &'static str,
    transition_style: &'static str,
    rx: mpsc::Receiver<usize>,
    shared: Arc<HotkeyThreadShared>,
    hotkey_hwnd: Arc<Mutex<isize>>,
    transition_seq: Arc<AtomicU64>,
    last_sync: Instant,
    last_switch: Instant,
    wheel: WheelStepper,
}

impl WorkspaceController {
    pub fn new(
        hotkey_preset_raw: &str,
        transition_style_raw: &str,
        wake_ctx: Option<eframe::egui::Context>,
    ) -> Self {
        let hotkey_preset = normalize_hotkey_preset(hotkey_preset_raw);
        let transition_style = normalize_transition_style(transition_style_raw);
        let st = get_virtual_desktop_state();

        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(HotkeyThreadShared {
            preset: Mutex::new(hotkey_preset),
            tx,
            wake_ctx,
        });
        let slot = HOTKEY_STATE.get_or_init(|| Mutex::new(None));
        if let Ok(mut g) = slot.lock() {
            *g = Some(shared.clone());
        }

        let hotkey_hwnd = Arc::new(Mutex::new(0isize));
        let hwnd_slot = hotkey_hwnd.clone();
        let init_preset = hotkey_preset;
        thread::spawn(move || unsafe {
            let cls = to_wide("DiyarDeskWsHotkeyWnd");
            HOTKEY_CLS.get_or_init(|| {
                let hinst = GetModuleHandleW(None).unwrap_or_default().into();
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(ws_hotkey_wnd_proc),
                    hInstance: hinst,
                    lpszClassName: PCWSTR(cls.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);
            });
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let title = to_wide("DiyarDesk Workspace Hotkeys");
            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                hinst,
                None,
            ) else {
                return;
            };
            if let Ok(mut g) = hwnd_slot.lock() {
                *g = hwnd.0 as isize;
            }
            apply_hotkeys(hwnd, init_preset);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            for i in 0..MAX_WORKSPACES {
                let _ = UnregisterHotKey(hwnd, HOTKEY_ID_BASE + i as i32);
            }
            let _ = DestroyWindow(hwnd);
        });

        Self {
            active_ws: st.active.min(MAX_WORKSPACES - 1),
            ws_count: st.count,
            last_guid: st.current_guid,
            hotkey_preset,
            transition_style,
            rx,
            shared,
            hotkey_hwnd,
            transition_seq: Arc::new(AtomicU64::new(0)),
            last_sync: Instant::now(),
            last_switch: Instant::now() - Duration::from_secs(5),
            wheel: WheelStepper::default(),
        }
    }

    pub fn active(&self) -> usize {
        self.active_ws
    }

    pub fn count(&self) -> usize {
        self.ws_count
    }

    pub fn hotkey_preset(&self) -> &'static str {
        self.hotkey_preset
    }

    pub fn transition_style(&self) -> &'static str {
        self.transition_style
    }

    pub fn set_hotkey_preset(&mut self, raw: &str) {
        let next = normalize_hotkey_preset(raw);
        if next == self.hotkey_preset {
            return;
        }
        self.hotkey_preset = next;
        if let Ok(mut g) = self.shared.preset.lock() {
            *g = next;
        }
        if let Ok(h) = self.hotkey_hwnd.lock() {
            if *h != 0 {
                unsafe {
                    let _ =
                        PostMessageW(HWND(*h as *mut _), WM_RELOAD_HOTKEYS, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    pub fn set_transition_style(&mut self, raw: &str) {
        self.transition_style = normalize_transition_style(raw);
    }

    /// Switches to workspace `target` (0..4) with a Hyprland animated transition and pins the
    /// shell window onto the new desktop.
    /// Mouse wheel / touchpad scroll over a shell's workspace indicator: pushing the wheel
    /// forward goes to the next workspace, pulling it back to the previous one, staying within
    /// the `shown` workspaces.
    pub fn scroll(&mut self, delta_y: f32, shown: usize, shell_hwnd: Option<isize>) {
        let step = self.wheel.feed(delta_y, Instant::now());
        if step == 0 {
            return;
        }
        let last = shown.clamp(1, MAX_WORKSPACES) - 1;
        let cur = self.active_ws.min(last);
        let target = (cur as i32 + step).clamp(0, last as i32) as usize;
        if target != cur {
            self.switch_to(target, shell_hwnd);
        }
    }

    pub fn switch_to(&mut self, target: usize, shell_hwnd: Option<isize>) {
        let idx = target.min(MAX_WORKSPACES - 1);
        let prev = self.active_ws;
        if idx == prev && self.last_switch.elapsed() < Duration::from_millis(250) {
            return;
        }
        let dir = if idx >= prev { 1 } else { -1 };
        let same = idx == prev;
        self.active_ws = idx;
        self.last_switch = Instant::now();
        if same {
            return;
        }

        let seq = self.transition_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let seq_atom = self.transition_seq.clone();
        let style = self.transition_style;
        let sh = shell_hwnd.unwrap_or(0);
        thread::spawn(move || {
            run_transition_worker(seq, seq_atom, idx, dir, style, sh);
        });
    }

    /// Drains global `Alt+1..5` hotkey presses and keeps the shell window pinned to the
    /// active desktop when the user switches via native `Win+Ctrl+Left/Right`.
    /// Returns `true` if a workspace switch occurred.
    pub fn poll(&mut self, shell_hwnd: Option<isize>) -> bool {
        let mut switched = false;
        let mut latest_target = None;
        while let Ok(idx) = self.rx.try_recv() {
            latest_target = Some(idx);
        }
        if let Some(idx) = latest_target {
            self.switch_to(idx, shell_hwnd);
            switched = true;
        }

        // Sync with external desktop switches (e.g. Win+Ctrl+Left/Right) once our own animation settles.
        if self.last_switch.elapsed() > Duration::from_millis(600)
            && self.last_sync.elapsed() >= Duration::from_millis(650)
        {
            self.last_sync = Instant::now();
            let st = get_virtual_desktop_state();
            self.ws_count = st.count;
            if st.current_guid != GUID::zeroed() && st.current_guid != self.last_guid {
                self.last_guid = st.current_guid;
                self.active_ws = st.active.min(MAX_WORKSPACES - 1);
                if let Some(h) = shell_hwnd {
                    pin_window_to_current_desktop(h, Some(st.current_guid));
                }
                switched = true;
            }
        }
        switched
    }
}

impl Drop for WorkspaceController {
    fn drop(&mut self) {
        if let Ok(h) = self.hotkey_hwnd.lock() {
            if *h != 0 {
                unsafe {
                    let _ = PostMessageW(HWND(*h as *mut _), WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
        }
        if let Some(slot) = HOTKEY_STATE.get() {
            if let Ok(mut g) = slot.lock() {
                *g = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_stepper_turns_notches_and_touchpad_into_single_steps() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut w = WheelStepper::default();
        // Wheel pushed forward = next workspace, pulled back = previous.
        assert_eq!(w.feed(40.0, ms(0)), 1);
        assert_eq!(w.feed(-40.0, ms(300)), -1);
        // A second notch right away waits out the cooldown.
        assert_eq!(w.feed(-40.0, ms(350)), 0);
        assert_eq!(w.feed(-40.0, ms(600)), -1);
        // Touchpad: small deltas add up to one step.
        let mut w = WheelStepper::default();
        assert_eq!(w.feed(8.0, ms(0)), 0);
        assert_eq!(w.feed(8.0, ms(16)), 0);
        assert_eq!(w.feed(9.0, ms(32)), 1);
        // A direction change starts over; a pause drops leftovers.
        assert_eq!(w.feed(10.0, ms(400)), 0);
        assert_eq!(w.feed(-10.0, ms(416)), 0);
        assert_eq!(w.feed(-20.0, ms(1000)), 0);
        assert_eq!(w.feed(0.0, ms(1010)), 0);
    }

    #[test]
    fn hypr_bezier_easing_is_monotonic_and_fast_out() {
        assert_eq!(hypr_ease_out(0.0), 0.0);
        assert_eq!(hypr_ease_out(1.0), 1.0);
        let q = hypr_ease_out(0.25);
        let half = hypr_ease_out(0.5);
        assert!(q > 0.55 && q < 0.95, "quarter easing={q}");
        assert!(half > q && half < 1.0, "half easing={half}");
    }

    #[test]
    fn guid_le_bytes_round_trip() {
        let raw = [
            0x78, 0x56, 0x34, 0x12, 0xBC, 0x9A, 0xF0, 0xDE, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66,
            0x77, 0x88,
        ];
        let g = guid_from_le_bytes(&raw).unwrap();
        assert_eq!(g.data1, 0x12345678);
        assert_eq!(g.data2, 0x9ABC);
        assert_eq!(g.data3, 0xDEF0);
        assert_eq!(g.data4, [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
        assert!(guid_from_le_bytes(&raw[..10]).is_none());
    }

    #[test]
    fn hotkey_and_transition_normalizers_handle_all_presets() {
        assert_eq!(normalize_hotkey_preset("ALT"), "alt");
        assert_eq!(normalize_hotkey_preset("altshift"), "altshift");
        assert_eq!(normalize_hotkey_preset("ctrlaltf"), "ctrlaltf");
        assert_eq!(normalize_hotkey_preset("off"), "off");
        assert_eq!(normalize_hotkey_preset("unknown"), "alt");

        assert_eq!(normalize_transition_style("slide"), "slide");
        assert_eq!(normalize_transition_style("slidevert"), "slidevert");
        assert_eq!(normalize_transition_style("zoom"), "zoom");
        assert_eq!(normalize_transition_style("fade"), "fade");
        assert_eq!(normalize_transition_style("off"), "off");
        assert_eq!(normalize_transition_style("invalid"), "slide");

        assert!(hotkey_spec("off").is_none());
        let (mods, keys) = hotkey_spec("alt").unwrap();
        assert_eq!(mods.0 & MOD_ALT.0, MOD_ALT.0);
        assert_eq!(keys, [0x31, 0x32, 0x33, 0x34, 0x35]);
    }

    #[test]
    fn bgra_blend_hits_endpoints_and_midpoint() {
        let old = [0u8, 100, 200, 255];
        let new = [200u8, 100, 0, 255];
        let mut out = [0u8; 4];
        blend_bgra_frames(&mut out, &old, &new, 0.0);
        assert_eq!(out, old);
        blend_bgra_frames(&mut out, &old, &new, 1.0);
        assert_eq!(out, new);
        blend_bgra_frames(&mut out, &old, &new, 0.5);
        assert_eq!(out, [100, 100, 100, 255]);
    }
}
