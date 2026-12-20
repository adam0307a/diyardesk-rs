//! Native launcher shortcut hook (`Left Alt` solo tap, `Alt+Space`, `Win` solo tap, and
//! `Ctrl+Alt+Space` fallback), reliable shell window activation, fullscreen detection,
//! native app icon extraction, and inline math evaluation shared by all three pure-Rust
//! desktop shells (Ambxst, ML4W, Caelestia).

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThread, GetCurrentThreadId, SetThreadPriority,
    THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, RegisterHotKey, SendInput, SetActiveWindow, UnregisterHotKey,
    HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_LMENU, VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON,
    VK_RMENU, VK_RWIN, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::Shell::{
    SHGetFileInfoW, SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN, SHFILEINFOW,
    SHGFI_ICON, SHGFI_LARGEICON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CallNextHookEx, DestroyIcon, GetForegroundWindow, GetIconInfo, GetMessageW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, KillTimer, PeekMessageW,
    PostThreadMessageW, SetForegroundWindow, SetTimer, SetWindowPos, SetWindowsHookExW, ShowWindow,
    UnhookWindowsHookEx, HHOOK, HWND_TOPMOST, ICONINFO, KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW, WH_KEYBOARD_LL, WM_APP, WM_HOTKEY,
    WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
};

use crate::profile::log_write;
use crate::shells::sys::{allow_any_foreground, run_power_action};

const LLKHF_EXTENDED_FLAG: u32 = 0x0000_0001;
const LLKHF_INJECTED_FLAG: u32 = 0x0000_0010;
const VK_MENU_MASK: u16 = 0xE8;
const MAX_SOLO_TAP_MS: u32 = 1000;
const MAX_ALT_TAP_MS: u32 = 450;
const STALE_KEY_DOWN_MS: u32 = 1500;
const HOOK_REARM_INTERVAL_MS: u32 = 30_000;

const HOTKEY_LAUNCHER_ID: i32 = 0x4C57; // 'LW' - fallback Ctrl+Alt+Space
const HOTKEY_ALT_SPACE_ID: i32 = 0x4C41; // 'LA' - Alt+Space mode
const WM_APP_SUPER_TAP: u32 = WM_APP + 61;
const WM_APP_SYNC_HOOK: u32 = WM_APP + 62;
const WM_APP_LOCK_WORKSTATION: u32 = WM_APP + 63;

/// Selectable shortcut mode for opening/toggling the centered Rofi launcher in all 3 shells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LauncherKeyMode {
    /// Solo Left `Alt` tap (ignores `AltGr` / `RAlt`; keeps `Alt+Tab`, `Alt+1..5`, `Alt+F4`).
    Alt = 0,
    /// Native `Alt + Space` chord via `RegisterHotKey` (zero keyboard hook).
    AltSpace = 1,
    /// Solo `Win` (`LWin` / `RWin`) tap (keeps `Win+E`, `Win+R`, `Win+L`, etc.).
    Win = 2,
    /// Only the always-on `Ctrl + Alt + Space` fallback hotkey.
    Off = 3,
}

pub const LAUNCHER_KEY_PRESETS: &[(&str, &str)] = &[
    ("alt", "Alt"),
    ("alt_space", "Alt + Space"),
    ("win", "Win"),
    ("off", "Ctrl+Alt+Space"),
];

impl LauncherKeyMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "alt_space" | "alt+space" | "altspace" => Self::AltSpace,
            "win" | "super" => Self::Win,
            "off" | "none" | "disabled" => Self::Off,
            _ => Self::Alt,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::AltSpace,
            2 => Self::Win,
            3 => Self::Off,
            _ => Self::Alt,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Alt => "alt",
            Self::AltSpace => "alt_space",
            Self::Win => "win",
            Self::Off => "off",
        }
    }

    pub fn needs_ll_hook(self) -> bool {
        matches!(self, Self::Alt | Self::Win)
    }
}

// Lock-free atomics read by `super_key_ll_proc` so the low-level keyboard hook NEVER blocks
// on any mutex or hits Windows' 300 ms `LowLevelHooksTimeout`.
static HOOK_MODE: AtomicU8 = AtomicU8::new(LauncherKeyMode::Alt as u8);
static HOOK_PAUSED: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static WIN_DOWN: Cell<bool> = const { Cell::new(false) };
    static ACTIVE_WIN_VK: Cell<u32> = const { Cell::new(0) };
    static WIN_FORWARDED: Cell<bool> = const { Cell::new(false) };
    static WIN_DOWN_TICK: Cell<u32> = const { Cell::new(0) };
    static LAST_WIN_TICK: Cell<u32> = const { Cell::new(0) };
    static ALT_DOWN: Cell<bool> = const { Cell::new(false) };
    static ALT_OTHER: Cell<bool> = const { Cell::new(false) };
    static ALT_DOWN_TICK: Cell<u32> = const { Cell::new(0) };
    static LAST_ALT_TICK: Cell<u32> = const { Cell::new(0) };
}

/// Decision returned by `SoloAltTracker` for Left `Alt` (`VK_LMENU`) solo-tap mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AltAction {
    /// Pass key event straight to Windows (`Alt+Tab`, `Alt+1..5`, `Alt+F4`, `AltGr`, holds).
    PassThrough,
    /// Solo Left `Alt` tap completed: inject `[0xE8, LAlt UP]` to cancel app menu-bar focus,
    /// swallow physical `LAlt UP`, and toggle the shell launcher.
    MaskAndTrigger,
}

/// Pure Left `Alt` (`VK_LMENU`) solo-tap state machine (unit-tested without Win32 hooks).
///
/// Only watches `VK_LMENU` (Left Alt) — never `VK_RMENU` (`AltGr`, essential for Turkish `@`,
/// `{`, `}`, `[`, `]`, `\`, `€`). `LAlt` down always passes through natively so `Alt+Tab`,
/// `Alt+1..5` workspace hotkeys, `Alt+F4`, and `Alt+Click` work with zero delay.
#[derive(Clone, Debug, Default)]
struct SoloAltTracker {
    alt_down: bool,
    other_key: bool,
    alt_down_tick: u32,
    last_alt_tick: u32,
}

impl SoloAltTracker {
    fn reset(&mut self) {
        self.alt_down = false;
        self.other_key = false;
    }

    // One positional flag per hook input keeps the ~50 table-style unit tests readable.
    #[allow(clippy::too_many_arguments)]
    fn on_key(
        &mut self,
        vk: u32,
        is_down: bool,
        is_up: bool,
        tick_ms: u32,
        other_mods_or_mouse: bool,
        enabled: bool,
        paused: bool,
    ) -> AltAction {
        if vk == VK_LMENU.0 as u32 {
            if is_down {
                if self.alt_down && tick_ms.wrapping_sub(self.last_alt_tick) > STALE_KEY_DOWN_MS {
                    self.reset();
                }
                if !self.alt_down {
                    if !enabled || paused {
                        return AltAction::PassThrough;
                    }
                    self.alt_down = true;
                    self.other_key = other_mods_or_mouse;
                    self.alt_down_tick = tick_ms;
                    self.last_alt_tick = tick_ms;
                } else {
                    self.last_alt_tick = tick_ms;
                }
                AltAction::PassThrough
            } else if is_up && self.alt_down {
                let solo = enabled
                    && !paused
                    && !self.other_key
                    && !other_mods_or_mouse
                    && tick_ms.wrapping_sub(self.alt_down_tick) <= MAX_ALT_TAP_MS;
                self.reset();
                if solo {
                    AltAction::MaskAndTrigger
                } else {
                    AltAction::PassThrough
                }
            } else {
                AltAction::PassThrough
            }
        } else if self.alt_down && is_down {
            self.other_key = true;
            AltAction::PassThrough
        } else {
            AltAction::PassThrough
        }
    }
}

/// Atomically injects `[0xE8 DOWN, 0xE8 UP, VK_LMENU UP]` so the foreground app drops menu-bar
/// activation (`SC_KEYMENU`) and OS key state releases Left `Alt` cleanly.
unsafe fn mask_and_release_lalt() -> bool {
    let alt_scan = MapVirtualKeyW(VK_LMENU.0 as u32, MAPVK_VK_TO_VSC) as u16;
    let make_kb = |vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [
        make_kb(VK_MENU_MASK, 0, KEYBD_EVENT_FLAGS(0)),
        make_kb(VK_MENU_MASK, 0, KEYEVENTF_KEYUP),
        make_kb(VK_LMENU.0, alt_scan, KEYEVENTF_KEYUP),
    ];
    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32
}

/// Hook decision returned by the pure `SoloWinTracker` state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HookAction {
    /// Pass the key event to Windows (`CallNextHookEx`).
    PassThrough,
    /// Swallow the key event (`return LRESULT(1)`): Windows never sees it.
    Swallow,
    /// Swallow the solo `Win` key-up AND toggle the shell's Rofi launcher.
    SwallowAndTrigger,
    /// Swallow `L` key-down on `Win+L` AND lock workstation directly (`LockWorkStation`).
    SwallowAndLock,
    /// A chord started while `Win` was held (`Win+E`, `Win+R`, `Win+Shift+S`, `Win+Arrow`, …):
    /// atomically inject `[win_vk DOWN, key DOWN]` via `SendInput` and swallow the un-chorded key.
    ReplayWinAndKey { win_vk: u16 },
}

/// Pure swallow-on-keydown + lazy-chord-replay state machine (unit-tested without Win32 hooks).
///
/// By swallowing `VK_LWIN` / `VK_RWIN` on `WM_KEYDOWN` and only forwarding it to Windows if
/// another key is pressed while held, a solo `Win` tap delivers ZERO Win-key events to Windows
/// (making it impossible for Windows 11 Start Menu to open on the 1st, 2nd, or Nth press!).
#[derive(Clone, Debug, Default)]
struct SoloWinTracker {
    win_down: bool,
    active_win_vk: u32,
    win_forwarded: bool,
    win_down_tick: u32,
    last_win_tick: u32,
}

impl SoloWinTracker {
    fn reset(&mut self) {
        self.win_down = false;
        self.active_win_vk = 0;
        self.win_forwarded = false;
    }

    // One positional flag per hook input keeps the ~50 table-style unit tests readable.
    #[allow(clippy::too_many_arguments)]
    fn on_key(
        &mut self,
        vk: u32,
        is_down: bool,
        is_up: bool,
        tick_ms: u32,
        modifiers_held: bool,
        enabled: bool,
        paused: bool,
    ) -> HookAction {
        let is_win = vk == VK_LWIN.0 as u32 || vk == VK_RWIN.0 as u32;
        if is_win {
            if is_down {
                // Recover cleanly if a previous Win key-up was lost (e.g. UAC / lock screen).
                if self.win_down
                    && (vk != self.active_win_vk
                        || tick_ms.wrapping_sub(self.last_win_tick) > STALE_KEY_DOWN_MS)
                {
                    self.reset();
                }
                if !self.win_down {
                    if !enabled || paused {
                        return HookAction::PassThrough;
                    }
                    self.win_down = true;
                    self.active_win_vk = vk;
                    self.win_down_tick = tick_ms;
                    self.last_win_tick = tick_ms;
                    if modifiers_held {
                        // Ctrl/Alt/Shift already held (e.g. Ctrl+Win+Left/Right): let OS handle natively.
                        self.win_forwarded = true;
                        return HookAction::PassThrough;
                    }
                    // Swallow solo Win key-down completely so Windows never arms Start Menu!
                    self.win_forwarded = false;
                    return HookAction::Swallow;
                }
                // Auto-repeat while Win is held down.
                self.last_win_tick = tick_ms;
                if self.win_forwarded {
                    HookAction::PassThrough
                } else {
                    HookAction::Swallow
                }
            } else if is_up && self.win_down && vk == self.active_win_vk {
                let forwarded = self.win_forwarded;
                let quick_tap = tick_ms.wrapping_sub(self.win_down_tick) <= MAX_SOLO_TAP_MS;
                self.reset();
                if forwarded {
                    // Win was forwarded for a chord (Win+E, etc.) — pass physical key-up to release it.
                    HookAction::PassThrough
                } else if enabled && !paused && quick_tap {
                    // Solo Win tap completed: swallow key-up too -> Windows saw ZERO Win events!
                    HookAction::SwallowAndTrigger
                } else {
                    // Long hold aborted (>1s) or paused mid-press: swallow unmatched key-up cleanly.
                    HookAction::Swallow
                }
            } else {
                HookAction::PassThrough
            }
        } else if self.win_down && !self.win_forwarded && is_down {
            // User held Win (swallowed) and just pressed a chord key!
            if vk == 0x4C /* 'L' */ && !modifiers_held {
                // Win+L: winlogon ignores injected Win+L for security, so lock directly and swallow 'l'.
                self.reset();
                return HookAction::SwallowAndLock;
            }
            let win_vk = self.active_win_vk as u16;
            self.win_forwarded = true;
            HookAction::ReplayWinAndKey { win_vk }
        } else {
            HookAction::PassThrough
        }
    }
}

/// Atomically injects `[win_vk DOWN, key_vk DOWN]` so standard Windows chords (`Win+E`, `Win+R`,
/// `Win+D`, `Win+Tab`, `Win+Shift+S`, `Win+Arrow`, `Win+1..9`, …) execute 100% natively even
/// though the initial `Win` key-down was swallowed.
unsafe fn replay_win_and_key_down(
    win_vk: u16,
    key_vk: u16,
    key_scan: u16,
    key_extended: bool,
) -> bool {
    let win_scan = MapVirtualKeyW(win_vk as u32, MAPVK_VK_TO_VSC) as u16;
    let key_flags = if key_extended {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    let make_kb = |vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [
        make_kb(win_vk, win_scan, KEYEVENTF_EXTENDEDKEY),
        make_kb(key_vk, key_scan, key_flags),
    ];
    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32
}

unsafe extern "system" fn super_key_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam.0 != 0 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if (kb.flags.0 & LLKHF_INJECTED_FLAG) == 0 {
            let msg = wparam.0 as u32;
            let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            if is_down || is_up {
                let vk = kb.vkCode;
                let mode = LauncherKeyMode::from_u8(HOOK_MODE.load(Ordering::Relaxed));
                let paused = HOOK_PAUSED.load(Ordering::Relaxed);

                match mode {
                    LauncherKeyMode::Alt => {
                        let key_held =
                            |v: VIRTUAL_KEY| (GetAsyncKeyState(v.0 as i32) as u16 & 0x8000) != 0;
                        let other_mods_or_mouse = if vk == VK_LMENU.0 as u32 {
                            key_held(VK_CONTROL)
                                || key_held(VK_SHIFT)
                                || key_held(VK_LWIN)
                                || key_held(VK_RWIN)
                                || key_held(VK_RMENU)
                                || key_held(VK_LBUTTON)
                                || key_held(VK_RBUTTON)
                                || key_held(VK_MBUTTON)
                        } else {
                            false
                        };
                        let mut tracker = SoloAltTracker {
                            alt_down: ALT_DOWN.with(Cell::get),
                            other_key: ALT_OTHER.with(Cell::get),
                            alt_down_tick: ALT_DOWN_TICK.with(Cell::get),
                            last_alt_tick: LAST_ALT_TICK.with(Cell::get),
                        };
                        let action = tracker.on_key(
                            vk,
                            is_down,
                            is_up,
                            kb.time,
                            other_mods_or_mouse,
                            true,
                            paused,
                        );
                        ALT_DOWN.with(|c| c.set(tracker.alt_down));
                        ALT_OTHER.with(|c| c.set(tracker.other_key));
                        ALT_DOWN_TICK.with(|c| c.set(tracker.alt_down_tick));
                        LAST_ALT_TICK.with(|c| c.set(tracker.last_alt_tick));

                        if action == AltAction::MaskAndTrigger {
                            let tid = HOOK_THREAD_ID.load(Ordering::Relaxed);
                            if tid != 0 {
                                let _ =
                                    PostThreadMessageW(tid, WM_APP_SUPER_TAP, WPARAM(0), LPARAM(0));
                            }
                            if mask_and_release_lalt() {
                                return LRESULT(1);
                            }
                        }
                    }
                    LauncherKeyMode::Win => {
                        let mods_held = if is_down {
                            (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0
                                || (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0
                                || (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0
                        } else {
                            false
                        };
                        let mut tracker = SoloWinTracker {
                            win_down: WIN_DOWN.with(Cell::get),
                            active_win_vk: ACTIVE_WIN_VK.with(Cell::get),
                            win_forwarded: WIN_FORWARDED.with(Cell::get),
                            win_down_tick: WIN_DOWN_TICK.with(Cell::get),
                            last_win_tick: LAST_WIN_TICK.with(Cell::get),
                        };
                        let action =
                            tracker.on_key(vk, is_down, is_up, kb.time, mods_held, true, paused);
                        WIN_DOWN.with(|c| c.set(tracker.win_down));
                        ACTIVE_WIN_VK.with(|c| c.set(tracker.active_win_vk));
                        WIN_FORWARDED.with(|c| c.set(tracker.win_forwarded));
                        WIN_DOWN_TICK.with(|c| c.set(tracker.win_down_tick));
                        LAST_WIN_TICK.with(|c| c.set(tracker.last_win_tick));

                        match action {
                            HookAction::PassThrough => {}
                            HookAction::Swallow => return LRESULT(1),
                            HookAction::SwallowAndTrigger => {
                                let tid = HOOK_THREAD_ID.load(Ordering::Relaxed);
                                if tid != 0 {
                                    let _ = PostThreadMessageW(
                                        tid,
                                        WM_APP_SUPER_TAP,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                                return LRESULT(1);
                            }
                            HookAction::SwallowAndLock => {
                                let tid = HOOK_THREAD_ID.load(Ordering::Relaxed);
                                if tid != 0 {
                                    let _ = PostThreadMessageW(
                                        tid,
                                        WM_APP_LOCK_WORKSTATION,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                                return LRESULT(1);
                            }
                            HookAction::ReplayWinAndKey { win_vk } => {
                                let ext = (kb.flags.0 & LLKHF_EXTENDED_FLAG) != 0;
                                if replay_win_and_key_down(
                                    win_vk,
                                    vk as u16,
                                    kb.scanCode as u16,
                                    ext,
                                ) {
                                    return LRESULT(1);
                                }
                                // UIPI blocked SendInput (elevated window): undo win_forwarded so key isn't lost.
                                WIN_FORWARDED.with(|c| c.set(false));
                            }
                        }
                    }
                    LauncherKeyMode::AltSpace | LauncherKeyMode::Off => {}
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

/// Intercepts the configured launcher shortcut (`Left Alt` solo tap, `Alt+Space`, `Win` solo tap)
/// plus the always-on `Ctrl+Alt+Space` fallback on a dedicated lightweight Win32 message-pump
/// thread, waking the shell's `egui::Context` immediately.
pub struct SuperKeyHook {
    rx: mpsc::Receiver<()>,
    thread_id: u32,
    join: Option<JoinHandle<()>>,
    mode: LauncherKeyMode,
}

impl SuperKeyHook {
    pub fn start(mode: LauncherKeyMode, wake_ctx: Option<eframe::egui::Context>) -> Self {
        let (tx, rx) = mpsc::channel();
        let (tid_tx, tid_rx) = mpsc::channel();

        HOOK_MODE.store(mode as u8, Ordering::Relaxed);
        HOOK_PAUSED.store(false, Ordering::Relaxed);

        let join = thread::Builder::new()
            .name("diyardesk-super-hook".into())
            .spawn(move || unsafe {
                // Every keyboard event waits on this thread: elevate priority (same as Lemxy/WinRust)
                // so heavy GPU/OpenGL frames never cause Windows' 300 ms LowLevelHooksTimeout drop.
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);

                // Force creation of the thread message queue before exposing `tid`.
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_NOREMOVE);

                let tid = GetCurrentThreadId();
                HOOK_THREAD_ID.store(tid, Ordering::Release);

                let hmod: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
                let init_mode = LauncherKeyMode::from_u8(HOOK_MODE.load(Ordering::Relaxed));
                let mut key_hook = if init_mode.needs_ll_hook() {
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(super_key_ll_proc), hmod, 0)
                        .unwrap_or_default()
                } else {
                    HHOOK::default()
                };

                let mut alt_space_ok = if init_mode == LauncherKeyMode::AltSpace {
                    let amods = HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_NOREPEAT.0);
                    RegisterHotKey(
                        HWND::default(),
                        HOTKEY_ALT_SPACE_ID,
                        amods,
                        VK_SPACE.0 as u32,
                    )
                    .is_ok()
                } else {
                    false
                };

                // Periodic 30 s hook self-heal timer (same technique as Lemxy/WinRust): if Windows
                // ever silently unhooks WH_KEYBOARD_LL during a system stall/resume, re-arm cleanly.
                let timer_id = SetTimer(HWND::default(), 0, HOOK_REARM_INTERVAL_MS, None);

                let mods = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_NOREPEAT.0);
                let hk_ok =
                    RegisterHotKey(HWND::default(), HOTKEY_LAUNCHER_ID, mods, VK_SPACE.0 as u32)
                        .is_ok();
                log_write(&format!(
                    "Shell SuperKeyHook ready (mode={}, hook={}, alt_space={}, ctrl_alt_space={})",
                    init_mode.as_str(),
                    !key_hook.0.is_null(),
                    alt_space_ok,
                    hk_ok
                ));
                let _ = tid_tx.send(tid);

                while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
                    match msg.message {
                        WM_QUIT => break,
                        WM_TIMER => {
                            let cur_mode =
                                LauncherKeyMode::from_u8(HOOK_MODE.load(Ordering::Relaxed));
                            if cur_mode.needs_ll_hook()
                                && !WIN_DOWN.with(Cell::get)
                                && !ALT_DOWN.with(Cell::get)
                            {
                                let fresh = SetWindowsHookExW(
                                    WH_KEYBOARD_LL,
                                    Some(super_key_ll_proc),
                                    hmod,
                                    0,
                                )
                                .unwrap_or_default();
                                if !fresh.0.is_null() {
                                    if !key_hook.0.is_null() {
                                        let _ = UnhookWindowsHookEx(key_hook);
                                    }
                                    key_hook = fresh;
                                }
                            }
                        }
                        WM_APP_SUPER_TAP => {
                            let cur_mode =
                                LauncherKeyMode::from_u8(HOOK_MODE.load(Ordering::Relaxed));
                            if cur_mode.needs_ll_hook() && !HOOK_PAUSED.load(Ordering::Relaxed) {
                                let _ = tx.send(());
                                if let Some(ref ctx) = wake_ctx {
                                    ctx.request_repaint();
                                }
                            }
                        }
                        WM_HOTKEY
                            if msg.wParam.0 as i32 == HOTKEY_LAUNCHER_ID
                                || msg.wParam.0 as i32 == HOTKEY_ALT_SPACE_ID =>
                        {
                            if !HOOK_PAUSED.load(Ordering::Relaxed) {
                                let _ = tx.send(());
                                if let Some(ref ctx) = wake_ctx {
                                    ctx.request_repaint();
                                }
                            }
                        }
                        WM_APP_LOCK_WORKSTATION => {
                            run_power_action("lock");
                        }
                        WM_APP_SYNC_HOOK => {
                            let want = LauncherKeyMode::from_u8(HOOK_MODE.load(Ordering::Relaxed));
                            WIN_DOWN.with(|c| c.set(false));
                            ACTIVE_WIN_VK.with(|c| c.set(0));
                            WIN_FORWARDED.with(|c| c.set(false));
                            ALT_DOWN.with(|c| c.set(false));
                            ALT_OTHER.with(|c| c.set(false));

                            if want.needs_ll_hook() && key_hook.0.is_null() {
                                key_hook = SetWindowsHookExW(
                                    WH_KEYBOARD_LL,
                                    Some(super_key_ll_proc),
                                    hmod,
                                    0,
                                )
                                .unwrap_or_default();
                            } else if !want.needs_ll_hook() && !key_hook.0.is_null() {
                                let _ = UnhookWindowsHookEx(key_hook);
                                key_hook = HHOOK::default();
                            }

                            let want_as = want == LauncherKeyMode::AltSpace;
                            if want_as && !alt_space_ok {
                                let amods = HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_NOREPEAT.0);
                                alt_space_ok = RegisterHotKey(
                                    HWND::default(),
                                    HOTKEY_ALT_SPACE_ID,
                                    amods,
                                    VK_SPACE.0 as u32,
                                )
                                .is_ok();
                            } else if !want_as && alt_space_ok {
                                let _ = UnregisterHotKey(HWND::default(), HOTKEY_ALT_SPACE_ID);
                                alt_space_ok = false;
                            }
                        }
                        _ => {}
                    }
                }

                if timer_id != 0 {
                    let _ = KillTimer(HWND::default(), timer_id);
                }
                if !key_hook.0.is_null() {
                    let _ = UnhookWindowsHookEx(key_hook);
                }
                if alt_space_ok {
                    let _ = UnregisterHotKey(HWND::default(), HOTKEY_ALT_SPACE_ID);
                }
                if hk_ok {
                    let _ = UnregisterHotKey(HWND::default(), HOTKEY_LAUNCHER_ID);
                }
                HOOK_THREAD_ID.store(0, Ordering::Release);
            })
            .ok();

        let thread_id = tid_rx.recv().unwrap_or(0);
        Self {
            rx,
            thread_id,
            join,
            mode,
        }
    }

    pub fn mode(&self) -> LauncherKeyMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: LauncherKeyMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        HOOK_MODE.store(mode as u8, Ordering::Relaxed);
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(
                    self.thread_id,
                    WM_APP_SYNC_HOOK,
                    WPARAM(mode as usize),
                    LPARAM(0),
                );
            }
        }
    }

    pub fn set_paused(&self, paused: bool) {
        HOOK_PAUSED.store(paused, Ordering::Relaxed);
    }

    /// Drains any pending launcher triggers (coalescing rapid double-taps into one toggle).
    pub fn poll_triggered(&self) -> bool {
        let mut fired = false;
        while self.rx.try_recv().is_ok() {
            fired = true;
        }
        fired
    }
}

impl Drop for SuperKeyHook {
    fn drop(&mut self) {
        HOOK_MODE.store(LauncherKeyMode::Off as u8, Ordering::Relaxed);
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            self.thread_id = 0;
        }
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
    }
}

/// Reliably brings a shell window to the foreground so keyboard typing goes immediately into
/// its launcher search box, even when another application currently holds foreground lock.
pub fn activate_shell_window(raw_hwnd: Option<isize>) {
    let Some(raw) = raw_hwnd else {
        return;
    };
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut _);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        allow_any_foreground();
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        let fg = GetForegroundWindow();
        let self_tid = GetCurrentThreadId();
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let attached = fg_tid != 0
            && fg_tid != self_tid
            && AttachThreadInput(self_tid, fg_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetActiveWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(self_tid, fg_tid, false);
        }
    }
}

/// Captures the current foreground window (if it does not belong to `self_pid`) so focus can
/// be restored cleanly when the launcher is dismissed with `Win` or `Esc`.
pub fn capture_other_foreground(self_pid: u32) -> Option<isize> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || !IsWindowVisible(fg).as_bool() {
            return None;
        }
        let mut wpid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut wpid));
        if wpid == 0 || wpid == self_pid {
            return None;
        }
        Some(fg.0 as isize)
    }
}

/// Restores focus back to a previously foregrounded app window after closing the launcher.
pub fn restore_foreground_window(raw_hwnd: Option<isize>) {
    let Some(raw) = raw_hwnd else {
        return;
    };
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut _);
    unsafe {
        if IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool()
        {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

/// Returns `true` ONLY during genuine exclusive Direct3D fullscreen games
/// (`QUNS_RUNNING_D3D_FULL_SCREEN`) owned by another process. Never pauses on our own shell,
/// desktop, UWP, or borderless/maximized apps when `Hide Taskbar` is enabled.
pub fn is_foreground_fullscreen(self_pid: u32) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.0.is_null() {
            let mut wpid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut wpid));
            if wpid == self_pid {
                return false;
            }
        }
        matches!(
            SHQueryUserNotificationState(),
            Ok(state) if state == QUNS_RUNNING_D3D_FULL_SCREEN
        )
    }
}

/// Helper to launch a URI or executable via `ShellExecuteW` without flashing a console window.
pub fn shell_execute_open(target: &str) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::ShellExecuteW;

    let t = target.trim();
    if t.is_empty() {
        return false;
    }
    let op: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
    let file: Vec<u16> = OsStr::new(t).encode_wide().chain(Some(0)).collect();
    unsafe {
        let res = ShellExecuteW(
            HWND::default(),
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOW,
        );
        (res.0 as isize) > 32
    }
}

// ---------------------------------------------------------------------------
// Native Windows App Icon Extractor (SHGetFileInfoW -> egui TextureHandle)
// ---------------------------------------------------------------------------

/// Lazily extracts and caches crisp native 32x32 Windows shell icons (`.lnk`, `.exe`, system
/// binaries) for Rofi launcher rows, with zero GDI leaks and zero startup overhead.
#[derive(Default)]
pub struct AppIconCache {
    textures: HashMap<String, Option<TextureHandle>>,
}

impl AppIconCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops every cached icon texture (egui frees them on the next frame).
    pub fn clear(&mut self) {
        self.textures.clear();
        self.textures.shrink_to_fit();
    }

    pub fn get(&mut self, ctx: &egui::Context, path: &Path) -> Option<TextureHandle> {
        let key = path.to_string_lossy().to_lowercase();
        if let Some(hit) = self.textures.get(&key) {
            return hit.clone();
        }
        if self.textures.len() > 160 {
            self.textures.clear();
        }
        let tex = resolve_icon_source(path)
            .and_then(|src| extract_win_icon_rgba(&src))
            .map(|img| ctx.load_texture(format!("app_ico_{}", key), img, TextureOptions::LINEAR));
        self.textures.insert(key, tex.clone());
        tex
    }
}

fn resolve_icon_source(path: &Path) -> Option<PathBuf> {
    let raw = path.to_string_lossy();
    if raw.starts_with("ms-") {
        return None;
    }
    if path.exists() {
        return Some(path.to_path_buf());
    }
    let name = raw.as_ref();
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut candidates = vec![
        PathBuf::from(&windir).join("System32").join(name),
        PathBuf::from(&windir).join(name),
    ];
    if name.eq_ignore_ascii_case("powershell.exe") {
        candidates
            .push(PathBuf::from(&windir).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join(r"Microsoft\WindowsApps")
                .join(name),
        );
    }
    candidates.into_iter().find(|c| c.exists())
}

fn extract_win_icon_rgba(path: &Path) -> Option<ColorImage> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    let wide: Vec<u16> = OsStr::new(path).encode_wide().chain(Some(0)).collect();
    unsafe {
        let mut sfi = SHFILEINFOW::default();
        let rc = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if rc == 0 || sfi.hIcon.0.is_null() {
            return None;
        }
        let hicon = sfi.hIcon;
        let mut ii = ICONINFO::default();
        let ok = GetIconInfo(hicon, &mut ii).is_ok();
        let mut result = None;
        if ok && !ii.hbmColor.0.is_null() {
            let mut bm = BITMAP::default();
            if GetObjectW(
                HGDIOBJ(ii.hbmColor.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut _),
            ) > 0
                && bm.bmWidth > 0
                && bm.bmHeight > 0
                && bm.bmWidth <= 256
                && bm.bmHeight <= 256
            {
                let w = bm.bmWidth as usize;
                let h = bm.bmHeight as usize;
                let mut bi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w as i32,
                        biHeight: -(h as i32), // top-down DIB
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let hdc = GetDC(HWND::default());
                if !hdc.0.is_null() {
                    let mut bgra = vec![0u8; w * h * 4];
                    let lines = GetDIBits(
                        hdc,
                        ii.hbmColor,
                        0,
                        h as u32,
                        Some(bgra.as_mut_ptr() as *mut _),
                        &mut bi,
                        DIB_RGB_COLORS,
                    );
                    if lines > 0 {
                        let has_alpha = bgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
                        let mut mask_buf = Vec::new();
                        if !has_alpha && !ii.hbmMask.0.is_null() {
                            mask_buf.resize(w * h * 4, 0u8);
                            let _ = GetDIBits(
                                hdc,
                                ii.hbmMask,
                                0,
                                h as u32,
                                Some(mask_buf.as_mut_ptr() as *mut _),
                                &mut bi,
                                DIB_RGB_COLORS,
                            );
                        }
                        let mut rgba = vec![0u8; w * h * 4];
                        for i in 0..(w * h) {
                            let o = i * 4;
                            rgba[o] = bgra[o + 2];
                            rgba[o + 1] = bgra[o + 1];
                            rgba[o + 2] = bgra[o];
                            rgba[o + 3] = if has_alpha {
                                bgra[o + 3]
                            } else if !mask_buf.is_empty() {
                                if mask_buf[o] == 0 {
                                    255
                                } else {
                                    0
                                }
                            } else {
                                255
                            };
                        }
                        result = Some(ColorImage::from_rgba_unmultiplied([w, h], &rgba));
                    }
                    let _ = ReleaseDC(HWND::default(), hdc);
                }
            }
        }
        if !ii.hbmColor.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
        }
        if !ii.hbmMask.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
        }
        let _ = DestroyIcon(hicon);
        result
    }
}

/// Checks F1..F7 quick-launch keys (ported from ML4W Walker launcher) and returns `Some(0..=6)`.
pub fn consume_quick_fkey(ctx: &egui::Context) -> Option<usize> {
    const FKEYS: [egui::Key; 7] = [
        egui::Key::F1,
        egui::Key::F2,
        egui::Key::F3,
        egui::Key::F4,
        egui::Key::F5,
        egui::Key::F6,
        egui::Key::F7,
    ];
    ctx.input_mut(|i| {
        for (idx, k) in FKEYS.iter().enumerate() {
            if i.consume_key(egui::Modifiers::NONE, *k) {
                return Some(idx);
            }
        }
        None
    })
}

// ---------------------------------------------------------------------------
// Inline Math Evaluator (ported from v0.5.7 `WinExpressionEvaluator`)
// ---------------------------------------------------------------------------

/// Evaluates simple arithmetic expressions such as `2+2`, `=15*4`, `>calc sqrt(144)`,
/// `2^10`, `sin(pi/2)` for inline calculator results inside the shell launchers.
pub fn eval_math(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (expr, explicit) = if let Some(rest) = trimmed.strip_prefix('=') {
        (rest.trim(), true)
    } else if trimmed.len() >= 6 && trimmed[..6].eq_ignore_ascii_case(">calc ") {
        (trimmed[6..].trim(), true)
    } else {
        (trimmed, false)
    };
    if expr.is_empty() {
        return None;
    }
    if !explicit {
        let has_digit = expr.bytes().any(|b| b.is_ascii_digit());
        let has_op = expr
            .bytes()
            .any(|b| matches!(b, b'+' | b'-' | b'*' | b'/' | b'^' | b'%' | b'('));
        if !has_digit || !has_op {
            return None;
        }
    }
    let mut parser = MathParser {
        bytes: expr.as_bytes(),
        pos: 0,
    };
    let val = parser.parse_add_sub()?;
    parser.skip_ws();
    if parser.pos < parser.bytes.len() || !val.is_finite() {
        return None;
    }
    if (val - val.round()).abs() < 1e-10 && val.abs() < 1e14 {
        Some(format!("{}", val.round() as i64))
    } else {
        let s = format!("{:.6}", val);
        let s = s.trim_end_matches('0').trim_end_matches('.');
        Some(if s == "-0" { "0".into() } else { s.into() })
    }
}

struct MathParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> MathParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_add_sub(&mut self) -> Option<f64> {
        let mut v = self.parse_mul_div()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    v += self.parse_mul_div()?;
                }
                Some(b'-') => {
                    self.pos += 1;
                    v -= self.parse_mul_div()?;
                }
                _ => break,
            }
        }
        Some(v)
    }

    fn parse_mul_div(&mut self) -> Option<f64> {
        let mut v = self.parse_pow()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    v *= self.parse_pow()?;
                }
                Some(b'/') => {
                    self.pos += 1;
                    let d = self.parse_pow()?;
                    if d == 0.0 {
                        return None;
                    }
                    v /= d;
                }
                Some(b'%') => {
                    self.pos += 1;
                    let d = self.parse_pow()?;
                    if d == 0.0 {
                        return None;
                    }
                    v %= d;
                }
                _ => break,
            }
        }
        Some(v)
    }

    fn parse_pow(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        self.skip_ws();
        if self.peek() == Some(b'^') {
            self.pos += 1;
            let exp = self.parse_pow()?;
            Some(base.powf(exp))
        } else {
            Some(base)
        }
    }

    fn parse_unary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(b'-') => {
                self.pos += 1;
                Some(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        self.skip_ws();
        let b = self.peek()?;
        if b == b'(' {
            self.pos += 1;
            let inner = self.parse_add_sub()?;
            self.skip_ws();
            if self.peek() != Some(b')') {
                return None;
            }
            self.pos += 1;
            return Some(inner);
        }
        if b.is_ascii_alphabetic() {
            let start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_alphabetic() {
                self.pos += 1;
            }
            let ident = std::str::from_utf8(&self.bytes[start..self.pos])
                .ok()?
                .to_ascii_lowercase();
            if ident == "pi" {
                return Some(std::f64::consts::PI);
            }
            if ident == "e" {
                return Some(std::f64::consts::E);
            }
            self.skip_ws();
            if self.peek() != Some(b')') && self.peek() == Some(b'(') {
                self.pos += 1;
                let arg = self.parse_add_sub()?;
                self.skip_ws();
                if self.peek() != Some(b')') {
                    return None;
                }
                self.pos += 1;
                return match ident.as_str() {
                    "sqrt" => Some(arg.sqrt()),
                    "abs" => Some(arg.abs()),
                    "sin" => Some(arg.sin()),
                    "cos" => Some(arg.cos()),
                    "tan" => Some(arg.tan()),
                    "log" => Some(arg.log10()),
                    "ln" => Some(arg.ln()),
                    "round" => Some(arg.round()),
                    "floor" => Some(arg.floor()),
                    "ceil" => Some(arg.ceil()),
                    _ => None,
                };
            }
            return None;
        }
        let start = self.pos;
        let mut has_dot = false;
        while self.pos < self.bytes.len() {
            let c = self.bytes[self.pos];
            if c.is_ascii_digit() {
                self.pos += 1;
            } else if c == b'.' && !has_dot {
                has_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return None;
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f64>()
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_win_tap_swallows_completely_and_chords_replay_cleanly() {
        let mut tr = SoloWinTracker::default();
        let lwin = VK_LWIN.0 as u32;
        let rwin = VK_RWIN.0 as u32;

        // 1st solo LWin tap -> both down & up SWALLOWED (Windows sees ZERO events!) + triggers
        assert_eq!(
            tr.on_key(lwin, true, false, 1000, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(lwin, false, true, 1120, false, true, false),
            HookAction::SwallowAndTrigger
        );

        // 2nd solo LWin tap (closing launcher) -> STILL completely swallowed!
        assert_eq!(
            tr.on_key(lwin, true, false, 1500, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(lwin, false, true, 1600, false, true, false),
            HookAction::SwallowAndTrigger
        );

        // Solo RWin tap -> swallowed + triggers
        assert_eq!(
            tr.on_key(rwin, true, false, 2000, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(rwin, false, true, 2080, false, true, false),
            HookAction::SwallowAndTrigger
        );

        // Win + E chord -> LWin swallowed on down, E triggers atomic ReplayWinAndKey, then LWin UP passes through!
        assert_eq!(
            tr.on_key(lwin, true, false, 3000, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(0x45 /* E */, true, false, 3050, false, true, false),
            HookAction::ReplayWinAndKey {
                win_vk: lwin as u16
            }
        );
        assert_eq!(
            tr.on_key(0x45, false, true, 3100, false, true, false),
            HookAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lwin, false, true, 3150, false, true, false),
            HookAction::PassThrough
        );

        // Win + L chord -> locks workstation cleanly and swallows 'l'
        assert_eq!(
            tr.on_key(lwin, true, false, 3500, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(0x4C /* L */, true, false, 3540, false, true, false),
            HookAction::SwallowAndLock
        );

        // Ctrl+Win (modifiers already held) -> passes straight through natively
        assert_eq!(
            tr.on_key(lwin, true, false, 4000, true, true, false),
            HookAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lwin, false, true, 4080, true, true, false),
            HookAction::PassThrough
        );

        // Held > 1000ms (with auto-repeats) -> repeats & release swallowed cleanly, NO trigger
        assert_eq!(
            tr.on_key(lwin, true, false, 5000, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(lwin, true, false, 5400, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(lwin, true, false, 5800, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(lwin, false, true, 6200, false, true, false),
            HookAction::Swallow
        );

        // Disabled or fullscreen paused -> passes straight through untouched
        assert_eq!(
            tr.on_key(lwin, true, false, 7000, false, false, false),
            HookAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lwin, false, true, 7050, false, false, false),
            HookAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lwin, true, false, 8000, false, true, true),
            HookAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lwin, false, true, 8050, false, true, true),
            HookAction::PassThrough
        );

        // Stale recovery after missed key-up (e.g. UAC)
        assert_eq!(
            tr.on_key(lwin, true, false, 9000, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(lwin, true, false, 14000, false, true, false),
            HookAction::Swallow
        );
        assert_eq!(
            tr.on_key(lwin, false, true, 14090, false, true, false),
            HookAction::SwallowAndTrigger
        );
    }

    #[test]
    fn solo_lalt_tap_triggers_while_alt_chords_and_altgr_pass_through() {
        let mut tr = SoloAltTracker::default();
        let lalt = VK_LMENU.0 as u32;
        let ralt = VK_RMENU.0 as u32;

        // 1st solo Left Alt tap -> down passes through, quick up masks menu bar & triggers
        assert_eq!(
            tr.on_key(lalt, true, false, 1000, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lalt, false, true, 1110, false, true, false),
            AltAction::MaskAndTrigger
        );

        // 2nd solo Left Alt tap -> cleanly triggers again
        assert_eq!(
            tr.on_key(lalt, true, false, 1500, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lalt, false, true, 1590, false, true, false),
            AltAction::MaskAndTrigger
        );

        // Alt+Tab and Alt+1 (workspace switch) -> NEVER trigger launcher
        assert_eq!(
            tr.on_key(lalt, true, false, 2000, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(0x09 /* Tab */, true, false, 2040, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(0x09, false, true, 2090, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lalt, false, true, 2130, false, true, false),
            AltAction::PassThrough
        );

        // Right Alt / AltGr (Turkish @, {, }, [, ], \, €) -> completely ignored
        assert_eq!(
            tr.on_key(ralt, true, false, 3000, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(ralt, false, true, 3080, false, true, false),
            AltAction::PassThrough
        );

        // Long hold (> 450 ms) or mouse/other mod held -> does NOT trigger
        assert_eq!(
            tr.on_key(lalt, true, false, 4000, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lalt, false, true, 4600, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lalt, true, false, 5000, true, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lalt, false, true, 5080, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(lalt, true, false, 6000, false, true, false),
            AltAction::PassThrough
        );
        assert_eq!(
            tr.on_key(
                lalt, false, true, 6090, true, /* mouse held */
                true, false
            ),
            AltAction::PassThrough
        );
    }

    #[test]
    fn eval_math_handles_arithmetic_and_functions() {
        assert_eq!(eval_math("2+2").as_deref(), Some("4"));
        assert_eq!(eval_math("= 15 * 4").as_deref(), Some("60"));
        assert_eq!(eval_math("2^10").as_deref(), Some("1024"));
        assert_eq!(eval_math("sqrt(144) + 8").as_deref(), Some("20"));
        assert_eq!(eval_math(">calc (10 + 5) / 3").as_deref(), Some("5"));
        assert_eq!(eval_math("1 / 4").as_deref(), Some("0.25"));
        // Plain app names or single numbers without `=` should NOT evaluate as math
        assert_eq!(eval_math("notepad"), None);
        assert_eq!(eval_math("42"), None);
        assert_eq!(eval_math("=42").as_deref(), Some("42"));
        assert_eq!(eval_math("1 / 0"), None);
    }
}
