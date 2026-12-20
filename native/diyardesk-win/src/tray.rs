use crate::i18n::I18n;
use crate::profile::{log_write, InstallProfile};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::{mpsc, OnceLock};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    POINT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, VK_H, VK_LEFT,
    VK_P, VK_RIGHT, VK_T,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetCursorPos, LoadIconW, LoadImageW, PostMessageW, RegisterClassExW, SetForegroundWindow,
    TrackPopupMenu, HICON, IMAGE_ICON, LR_DEFAULTSIZE, LR_LOADFROMFILE, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, WM_APP,
    WM_DISPLAYCHANGE, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_POWERBROADCAST, WM_RBUTTONUP,
    WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};

const WM_TRAY_ICON: u32 = WM_APP + 10;
const TRAY_UID: u32 = 1;

pub const HOTKEY_MENU: i32 = 1;
pub const HOTKEY_SWITCHER: i32 = 2;
pub const HOTKEY_NEXT_THEME: i32 = 3;
pub const HOTKEY_PREV_THEME: i32 = 4;
pub const HOTKEY_TOGGLE_PAUSE: i32 = 5;

const CMD_OPEN_SETTINGS: u32 = 1001;
const CMD_OPEN_SWITCHER: u32 = 1002;
const CMD_NEXT_THEME: u32 = 1003;
const CMD_TOGGLE_PAUSE: u32 = 1004;
const CMD_TOGGLE_LOW_MODE: u32 = 1005;
const CMD_TOGGLE_AUTOSTART: u32 = 1006;
const CMD_RELOAD: u32 = 1007;
const CMD_EXIT: u32 = 1008;

const WTS_SESSION_LOCK: usize = 0x7;
const WTS_SESSION_UNLOCK: usize = 0x8;
const PBT_APMSUSPEND: usize = 0x4;
const PBT_APMRESUMEAUTOMATIC: usize = 0x12;

#[derive(Clone, Debug)]
pub enum TrayEvent {
    OpenSettings,
    OpenSwitcher,
    NextTheme,
    PrevTheme,
    ShowMenu,
    TogglePause,
    ToggleLowMode,
    ToggleAutoStart,
    Reload,
    Exit,
    DisplayChanged,
    SessionLocked(bool),
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Signals an already-running DiyarDesk instance via its named Win32 event.
pub fn signal_named_event(name: &str) -> bool {
    unsafe {
        let w = to_wide(name);
        match OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(w.as_ptr())) {
            Ok(h) => {
                let ok = SetEvent(h).is_ok();
                let _ = CloseHandle(h);
                ok
            }
            Err(_) => false,
        }
    }
}

/// Holds the single-instance mutex and named IPC wake events (`Exit`, `Menu`, `Settings`).
pub struct InstanceGuards {
    mutex: HANDLE,
    exit_event: HANDLE,
    menu_event: HANDLE,
    settings_event: HANDLE,
}

impl InstanceGuards {
    pub fn acquire(profile: &InstallProfile) -> Result<Option<Self>, String> {
        unsafe {
            let m_name = to_wide(&profile.mutex_name());
            let mutex = CreateMutexW(None, true, PCWSTR(m_name.as_ptr()))
                .map_err(|e| format!("CreateMutexW failed: {}", e))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(mutex);
                return Ok(None);
            }
            let make_ev = |name: &str| -> Result<HANDLE, String> {
                let w = to_wide(name);
                CreateEventW(None, false, false, PCWSTR(w.as_ptr()))
                    .map_err(|e| format!("CreateEventW({}) failed: {}", name, e))
            };
            let exit_event = make_ev(&profile.exit_event_name())?;
            let menu_event = make_ev(&profile.menu_event_name())?;
            let settings_event = make_ev(&profile.settings_event_name())?;
            Ok(Some(Self {
                mutex,
                exit_event,
                menu_event,
                settings_event,
            }))
        }
    }

    pub fn poll_exit(&self) -> bool {
        unsafe { WaitForSingleObject(self.exit_event, 0) == WAIT_OBJECT_0 }
    }

    pub fn poll_menu(&self) -> bool {
        unsafe { WaitForSingleObject(self.menu_event, 0) == WAIT_OBJECT_0 }
    }

    pub fn poll_settings(&self) -> bool {
        unsafe { WaitForSingleObject(self.settings_event, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for InstanceGuards {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.settings_event);
            let _ = CloseHandle(self.menu_event);
            let _ = CloseHandle(self.exit_event);
            let _ = CloseHandle(self.mutex);
        }
    }
}

static TRAY_TX: OnceLock<std::sync::Mutex<Option<mpsc::Sender<TrayEvent>>>> = OnceLock::new();
static TRAY_CLASS_REG: OnceLock<()> = OnceLock::new();

pub struct TrayHost {
    pub hwnd: HWND,
    pub hotkeys_ok: bool,
    icon: HICON,
}

impl TrayHost {
    pub fn create() -> Result<(Self, mpsc::Receiver<TrayEvent>), String> {
        let (tx, rx) = mpsc::channel();
        let slot = TRAY_TX.get_or_init(|| std::sync::Mutex::new(None));
        if let Ok(mut g) = slot.lock() {
            *g = Some(tx);
        }

        let cls = to_wide("DiyarDeskTrayMsgWnd");
        TRAY_CLASS_REG.get_or_init(|| unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
        let title = to_wide("DiyarDesk Tray");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                HWND::default(),
                None,
                hinst,
                None,
            )
            .map_err(|e| format!("CreateWindowExW tray failed: {}", e))?
        };

        let icon = load_app_icon(hinst);
        unsafe {
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_UID,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_TRAY_ICON,
                hIcon: icon,
                ..Default::default()
            };
            copy_wide_into(&mut nid.szTip, "DiyarDesk");
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
            let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        }

        let mods = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0);
        let h1 = unsafe { RegisterHotKey(hwnd, HOTKEY_MENU, mods, VK_H.0 as u32).is_ok() };
        let _ = unsafe { RegisterHotKey(hwnd, HOTKEY_SWITCHER, mods, VK_T.0 as u32) };
        let _ = unsafe { RegisterHotKey(hwnd, HOTKEY_NEXT_THEME, mods, VK_RIGHT.0 as u32) };
        let _ = unsafe { RegisterHotKey(hwnd, HOTKEY_PREV_THEME, mods, VK_LEFT.0 as u32) };
        let _ = unsafe { RegisterHotKey(hwnd, HOTKEY_TOGGLE_PAUSE, mods, VK_P.0 as u32) };

        log_write(&format!("TrayHost ready (Ctrl+Alt+H={})", h1));
        Ok((
            Self {
                hwnd,
                hotkeys_ok: h1,
                icon,
            },
            rx,
        ))
    }

    pub fn show_balloon(&self, title: &str, body: &str) {
        unsafe {
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_UID,
                uFlags: NIF_INFO,
                dwInfoFlags: NIIF_INFO,
                ..Default::default()
            };
            copy_wide_into(&mut nid.szInfoTitle, title);
            copy_wide_into(&mut nid.szInfo, body);
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn popup_menu(
        &self,
        i18n: &I18n,
        paused: bool,
        low_mode: bool,
        autostart: bool,
    ) -> Option<TrayEvent> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let add_item = |id: u32, label: &str, checked: Option<bool>| {
                let w = to_wide(label);
                let mut flags = MF_STRING;
                if let Some(c) = checked {
                    flags |= if c { MF_CHECKED } else { MF_UNCHECKED };
                }
                let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(w.as_ptr()));
            };

            add_item(
                CMD_OPEN_SETTINGS,
                &i18n.ui_or("traySettings", "Settings…"),
                None,
            );
            add_item(
                CMD_OPEN_SWITCHER,
                &i18n.ui_or("trayThemeSwitcher", "Theme switcher (Ctrl+Alt+T)"),
                None,
            );
            add_item(
                CMD_NEXT_THEME,
                &format!("{} (Ctrl+Alt+→)", i18n.ui_or("trayNextTheme", "Next theme")),
                None,
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add_item(
                CMD_TOGGLE_PAUSE,
                &i18n.ui_or("trayPause", "Pause animation"),
                Some(paused),
            );
            add_item(
                CMD_TOGGLE_LOW_MODE,
                &i18n.ui_or("trayLowMode", "Low mode (Eco)"),
                Some(low_mode),
            );
            add_item(
                CMD_TOGGLE_AUTOSTART,
                &i18n.ui_or("trayAutostart", "Start with Windows"),
                Some(autostart),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add_item(CMD_RELOAD, &i18n.ui_or("trayReload", "Reload"), None);
            add_item(
                CMD_EXIT,
                &i18n.ui_or("trayExit", "Exit (restore wallpaper)"),
                None,
            );

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            )
            .0 as u32;
            let _ = PostMessageW(self.hwnd, 0, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);

            match cmd {
                CMD_OPEN_SETTINGS => Some(TrayEvent::OpenSettings),
                CMD_OPEN_SWITCHER => Some(TrayEvent::OpenSwitcher),
                CMD_NEXT_THEME => Some(TrayEvent::NextTheme),
                CMD_TOGGLE_PAUSE => Some(TrayEvent::TogglePause),
                CMD_TOGGLE_LOW_MODE => Some(TrayEvent::ToggleLowMode),
                CMD_TOGGLE_AUTOSTART => Some(TrayEvent::ToggleAutoStart),
                CMD_RELOAD => Some(TrayEvent::Reload),
                CMD_EXIT => Some(TrayEvent::Exit),
                _ => None,
            }
        }
    }

    pub fn shutdown(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = UnregisterHotKey(self.hwnd, HOTKEY_MENU);
                let _ = UnregisterHotKey(self.hwnd, HOTKEY_SWITCHER);
                let _ = UnregisterHotKey(self.hwnd, HOTKEY_NEXT_THEME);
                let _ = UnregisterHotKey(self.hwnd, HOTKEY_PREV_THEME);
                let _ = UnregisterHotKey(self.hwnd, HOTKEY_TOGGLE_PAUSE);
                let _ = WTSUnRegisterSessionNotification(self.hwnd);
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: self.hwnd,
                    uID: TRAY_UID,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        let _ = self.icon;
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn load_app_icon(hinst: HINSTANCE) -> HICON {
    unsafe {
        // 1. Embedded icon resource ID 1 (compiled by winresource from DesklandPreview.ico)
        #[allow(clippy::manual_dangling_ptr)]
        if let Ok(ic) = LoadIconW(hinst, PCWSTR(1usize as *const u16)) {
            if !ic.0.is_null() {
                return ic;
            }
        }
        // 2. Fallback: DesklandPreview.ico next to exe
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let ico = dir.join("DesklandPreview.ico");
                if ico.exists() {
                    let w = to_wide(&ico.to_string_lossy());
                    if let Ok(h) = LoadImageW(
                        None,
                        PCWSTR(w.as_ptr()),
                        IMAGE_ICON,
                        32,
                        32,
                        LR_LOADFROMFILE | LR_DEFAULTSIZE,
                    ) {
                        return HICON(h.0);
                    }
                }
            }
        }
        LoadIconW(
            None,
            windows::Win32::UI::WindowsAndMessaging::IDI_APPLICATION,
        )
        .unwrap_or_default()
    }
}

fn copy_wide_into(dst: &mut [u16], s: &str) {
    dst.fill(0);
    let max_chars = dst.len().saturating_sub(1);
    for (i, ch) in s.encode_utf16().take(max_chars).enumerate() {
        dst[i] = ch;
    }
}

fn emit_tray(ev: TrayEvent) {
    if let Some(slot) = TRAY_TX.get() {
        if let Ok(g) = slot.lock() {
            if let Some(ref tx) = *g {
                let _ = tx.send(ev);
            }
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP {
                emit_tray(TrayEvent::ShowMenu);
            } else if ev == WM_LBUTTONDBLCLK {
                emit_tray(TrayEvent::OpenSettings);
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HOTKEY_MENU => emit_tray(TrayEvent::ShowMenu),
                HOTKEY_SWITCHER => emit_tray(TrayEvent::OpenSwitcher),
                HOTKEY_NEXT_THEME => emit_tray(TrayEvent::NextTheme),
                HOTKEY_PREV_THEME => emit_tray(TrayEvent::PrevTheme),
                HOTKEY_TOGGLE_PAUSE => emit_tray(TrayEvent::TogglePause),
                _ => {}
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            emit_tray(TrayEvent::DisplayChanged);
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            if wparam.0 == WTS_SESSION_LOCK {
                emit_tray(TrayEvent::SessionLocked(true));
            } else if wparam.0 == WTS_SESSION_UNLOCK {
                emit_tray(TrayEvent::SessionLocked(false));
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wparam.0 == PBT_APMSUSPEND {
                emit_tray(TrayEvent::SessionLocked(true));
            } else if wparam.0 == PBT_APMRESUMEAUTOMATIC {
                emit_tray(TrayEvent::SessionLocked(false));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
