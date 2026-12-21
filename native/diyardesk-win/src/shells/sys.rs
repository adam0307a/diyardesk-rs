//! Shared Windows desktop shell primitives:
//! - Master volume control (Core Audio `IAudioEndpointVolume`)
//! - Windows Taskbar hide/restore (`Shell_TrayWnd` / `Shell_SecondaryTrayWnd`)
//! - Start Menu app indexer & launcher
//! - Foreground & visible window tracker + session power actions
//! - Click-through warm amber Blue Light Filter overlay (`BlueLightOverlay`)
//! - Hyprland-style outer/inner window gaps & Master-Stack Auto-Tiling (`HyprGapsManager`)

use crate::wallpaper::{enumerate_monitors, MonitorRect};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CombineRgn, CreatePolygonRgn, CreateRectRgn, CreateRoundRectRgn, CreateSolidBrush,
    DeleteObject, EndPaint, FillRect, SetWindowRgn, ALTERNATE, HGDIOBJ, HRGN, PAINTSTRUCT, RGN_OR,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eConsole, eMultimedia, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETSTATE, ABM_NEW, ABM_QUERYPOS,
    ABM_REMOVE, ABM_SETPOS, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows, FindWindowW, GetClassNameW,
    GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    PostMessageW, RegisterClassExW, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos,
    ShowWindow, ShowWindowAsync, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, HWND_TOPMOST, LWA_ALPHA,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, WM_CLOSE, WM_PAINT,
    WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP, WS_THICKFRAME,
};

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

// ---------------------------------------------------------------------------
// 1. Master Audio Volume Controller (IAudioEndpointVolume)
// ---------------------------------------------------------------------------

pub struct ShellAudioController {
    enumerator: Option<IMMDeviceEnumerator>,
    endpoint: Option<IAudioEndpointVolume>,
    device_id: String,
    last_verify: Instant,
}

impl ShellAudioController {
    pub fn new() -> Self {
        let mut s = Self {
            enumerator: None,
            endpoint: None,
            device_id: String::new(),
            last_verify: Instant::now() - Duration::from_secs(10),
        };
        s.ensure_endpoint(true);
        s
    }

    unsafe fn device_id_string(dev: &IMMDevice) -> String {
        dev.GetId()
            .ok()
            .map(|pw| {
                let s = pw.to_string().unwrap_or_default();
                CoTaskMemFree(Some(pw.0 as *const _));
                s
            })
            .unwrap_or_default()
    }

    /// Re-verifies the current Windows default playback device so plugging in USB/Bluetooth
    /// headphones or switching audio output immediately retargets volume/mute controls.
    fn ensure_endpoint(&mut self, force: bool) {
        let min_gap = if force {
            Duration::from_millis(150)
        } else {
            Duration::from_millis(750)
        };
        if self.endpoint.is_some() && self.last_verify.elapsed() < min_gap {
            return;
        }
        self.last_verify = Instant::now();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            if self.enumerator.is_none() {
                self.enumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok();
            }
            let Some(ref en) = self.enumerator else {
                return;
            };
            let dev = en
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .or_else(|_| en.GetDefaultAudioEndpoint(eRender, eMultimedia));
            match dev {
                Ok(dev) => {
                    let cur_id = Self::device_id_string(&dev);
                    if self.endpoint.is_some()
                        && !cur_id.is_empty()
                        && cur_id.eq_ignore_ascii_case(&self.device_id)
                    {
                        return;
                    }
                    match dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                        Ok(ep) => {
                            self.endpoint = Some(ep);
                            self.device_id = cur_id;
                        }
                        Err(_) => {
                            self.endpoint = None;
                            self.device_id.clear();
                        }
                    }
                }
                Err(_) => {
                    self.endpoint = None;
                    self.device_id.clear();
                }
            }
        }
    }

    unsafe fn apply_to_multimedia_if_different(&self, vol: Option<f32>, mute: Option<bool>) {
        let Some(ref en) = self.enumerator else {
            return;
        };
        let Ok(mm_dev) = en.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
            return;
        };
        let mm_id = Self::device_id_string(&mm_dev);
        if mm_id.is_empty() || mm_id.eq_ignore_ascii_case(&self.device_id) {
            return;
        }
        let Ok(ep) = mm_dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else {
            return;
        };
        let ctx = GUID::zeroed();
        if let Some(v) = vol {
            let _ = ep.SetMasterVolumeLevelScalar(v, &ctx);
            if v > 0.005 && ep.GetMute().map(|b| b.as_bool()).unwrap_or(false) {
                let _ = ep.SetMute(false, &ctx);
            }
        }
        if let Some(m) = mute {
            let _ = ep.SetMute(m, &ctx);
        }
    }

    pub fn get_volume_and_mute(&mut self) -> (f32, bool) {
        for attempt in 0..2 {
            self.ensure_endpoint(attempt > 0);
            if let Some(ref ep) = self.endpoint {
                unsafe {
                    if let (Ok(vol), Ok(mute)) = (ep.GetMasterVolumeLevelScalar(), ep.GetMute()) {
                        return (vol.clamp(0.0, 1.0), mute.as_bool());
                    }
                }
                self.endpoint = None;
                self.device_id.clear();
            }
        }
        (0.5, false)
    }

    pub fn set_volume(&mut self, scalar: f32) {
        let clamped = scalar.clamp(0.0, 1.0);
        let ctx = GUID::zeroed();
        for attempt in 0..2 {
            self.ensure_endpoint(true);
            if let Some(ref ep) = self.endpoint {
                unsafe {
                    if ep.SetMasterVolumeLevelScalar(clamped, &ctx).is_ok() {
                        if clamped > 0.005 && ep.GetMute().map(|b| b.as_bool()).unwrap_or(false) {
                            let _ = ep.SetMute(false, &ctx);
                        }
                        self.apply_to_multimedia_if_different(Some(clamped), None);
                        return;
                    }
                }
                self.endpoint = None;
                self.device_id.clear();
                if attempt == 0 {
                    self.last_verify = Instant::now() - Duration::from_secs(10);
                }
            }
        }
    }

    pub fn set_mute(&mut self, mute: bool) {
        let ctx = GUID::zeroed();
        for attempt in 0..2 {
            self.ensure_endpoint(true);
            if let Some(ref ep) = self.endpoint {
                unsafe {
                    if ep.SetMute(mute, &ctx).is_ok() {
                        self.apply_to_multimedia_if_different(None, Some(mute));
                        return;
                    }
                }
                self.endpoint = None;
                self.device_id.clear();
                if attempt == 0 {
                    self.last_verify = Instant::now() - Duration::from_secs(10);
                }
            }
        }
    }
}

impl Default for ShellAudioController {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// 2. Windows Taskbar Controller (Safe RAII restore on Drop)
// ---------------------------------------------------------------------------

pub struct ShellTaskbarController {
    hidden: bool,
    saved_auto_hide: Option<bool>,
    hidden_hwnds: HashSet<isize>,
}

impl ShellTaskbarController {
    pub fn new() -> Self {
        Self {
            hidden: false,
            saved_auto_hide: None,
            hidden_hwnds: HashSet::new(),
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    fn find_taskbar_windows() -> (Option<HWND>, Vec<HWND>) {
        let mut list: Vec<HWND> = Vec::new();
        let primary = unsafe {
            let w = to_wide("Shell_TrayWnd");
            FindWindowW(PCWSTR(w.as_ptr()), PCWSTR::null())
                .ok()
                .filter(|h| !h.0.is_null())
        };
        if let Some(h) = primary {
            list.push(h);
        }
        struct Ctx {
            list: Vec<HWND>,
        }
        let mut ctx = Ctx { list };
        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut Ctx);
            if !hwnd.0.is_null() && !ctx.list.contains(&hwnd) {
                let cls = window_class(hwnd);
                if cls == "Shell_SecondaryTrayWnd" {
                    ctx.list.push(hwnd);
                }
            }
            BOOL(1)
        }
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
        }
        (primary, ctx.list)
    }

    unsafe fn apply_auto_hide(tray: HWND, auto_hide: bool) {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: tray,
            lParam: LPARAM(if auto_hide { ABS_AUTOHIDE as isize } else { 0 }),
            ..Default::default()
        };
        let _ = SHAppBarMessage(ABM_SETSTATE, &mut abd);
    }

    pub fn set_hidden(&mut self, hide: bool) {
        if self.hidden == hide && (!hide || !self.hidden_hwnds.is_empty()) {
            return;
        }
        self.hidden = hide;
        let (primary, wins) = Self::find_taskbar_windows();
        unsafe {
            if hide {
                if self.saved_auto_hide.is_none() {
                    if let Some(tray) = primary {
                        let mut abd = APPBARDATA {
                            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                            hWnd: tray,
                            ..Default::default()
                        };
                        let st = SHAppBarMessage(ABM_GETSTATE, &mut abd);
                        let orig = (st & ABS_AUTOHIDE as usize) != 0;
                        self.saved_auto_hide = Some(orig);
                        if !orig {
                            Self::apply_auto_hide(tray, true);
                        }
                    }
                }
                for h in wins {
                    let _ = ShowWindow(h, SW_HIDE);
                    let _ = ShowWindowAsync(h, SW_HIDE);
                    self.hidden_hwnds.insert(h.0 as isize);
                }
            } else {
                for h in wins {
                    let _ = ShowWindowAsync(h, SW_SHOW);
                }
                for raw in self.hidden_hwnds.drain() {
                    let h = HWND(raw as *mut _);
                    if IsWindow(h).as_bool() {
                        let _ = ShowWindowAsync(h, SW_SHOW);
                    }
                }
                if let Some(orig) = self.saved_auto_hide.take() {
                    if let Some(tray) = primary {
                        if !orig {
                            Self::apply_auto_hide(tray, false);
                        }
                    }
                }
            }
        }
    }

    /// Re-hides `Shell_TrayWnd` / `Shell_SecondaryTrayWnd` (and re-applies `ABS_AUTOHIDE`)
    /// if Explorer pops the taskbar back up on hover, notification, or restart.
    pub fn enforce_hidden(&mut self) {
        if !self.hidden {
            return;
        }
        let (primary, wins) = Self::find_taskbar_windows();
        let any_vis = unsafe { wins.iter().any(|&h| IsWindowVisible(h).as_bool()) };
        if !any_vis {
            return;
        }
        unsafe {
            if let Some(tray) = primary {
                Self::apply_auto_hide(tray, true);
            }
            for h in wins {
                let _ = ShowWindow(h, SW_HIDE);
                let _ = ShowWindowAsync(h, SW_HIDE);
                self.hidden_hwnds.insert(h.0 as isize);
            }
        }
    }
}

impl Default for ShellTaskbarController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ShellTaskbarController {
    fn drop(&mut self) {
        if self.hidden {
            self.set_hidden(false);
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Start Menu App Indexer & Launcher
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub name: String,
    pub subtitle: String,
    pub path: PathBuf,
    search_key: String,
}

pub struct AppIndexer {
    entries: Vec<AppEntry>,
}

impl AppIndexer {
    pub fn scan() -> Self {
        let mut seen = HashSet::new();
        let mut entries = Vec::new();

        // Windows built-in utilities & system apps (ported from v0.5.7 WinAppIndexer,
        // with EN + TR search keywords so both languages match instantly).
        let builtins: &[(&str, &str, &str, &str)] = &[
            (
                "Settings",
                "Windows System Settings",
                "ms-settings:",
                "ayarlar system settings",
            ),
            (
                "File Explorer",
                "Browse files & folders",
                "explorer.exe",
                "dosya gezgini explorer files",
            ),
            (
                "Task Manager",
                "Processes & performance",
                "taskmgr.exe",
                "gorev yoneticisi görev yöneticisi taskmgr",
            ),
            (
                "Windows Terminal",
                "Command line & shells",
                "wt.exe",
                "terminal wt console konsol",
            ),
            (
                "PowerShell",
                "Windows PowerShell",
                "powershell.exe",
                "powershell ps shell",
            ),
            (
                "Command Prompt",
                "cmd.exe console",
                "cmd.exe",
                "cmd komut istemi command prompt",
            ),
            (
                "Notepad",
                "Plain text editor",
                "notepad.exe",
                "not defteri notepad editor",
            ),
            (
                "Calculator",
                "Windows Calculator",
                "calc.exe",
                "hesap makinesi calc calculator",
            ),
            (
                "Paint",
                "Image editor",
                "mspaint.exe",
                "paint mspaint resim",
            ),
            (
                "Snipping Tool",
                "Screen capture",
                "ms-screenclip:",
                "ekran alintisi ekran alıntısı snip screenshot",
            ),
            (
                "Control Panel",
                "Classic system settings",
                "control.exe",
                "denetim masasi denetim masası control panel",
            ),
        ];
        for &(name, sub, target, extra_kw) in builtins {
            let low = name.to_lowercase();
            if seen.insert(low) {
                entries.push(AppEntry {
                    name: name.to_string(),
                    subtitle: sub.to_string(),
                    path: PathBuf::from(target),
                    search_key: format!("{} {} {} {}", name, sub, target, extra_kw).to_lowercase(),
                });
            }
        }

        let mut dirs = Vec::new();
        if let Ok(pd) = std::env::var("ProgramData") {
            dirs.push(PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"));
        }
        if let Ok(ad) = std::env::var("APPDATA") {
            dirs.push(PathBuf::from(ad).join(r"Microsoft\Windows\Start Menu\Programs"));
        }
        for d in dirs {
            collect_shortcuts(&d, &mut seen, &mut entries, 0);
        }
        entries.sort_by_key(|a| a.name.to_lowercase());
        Self { entries }
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<&AppEntry> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return self.entries.iter().take(limit).collect();
        }
        let mut scored: Vec<(i32, &AppEntry)> = self
            .entries
            .iter()
            .filter_map(|e| {
                let sc = score_app_match(&e.name.to_lowercase(), &e.search_key, &q);
                (sc > 0).then_some((sc, e))
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
        });
        scored.into_iter().take(limit).map(|(_, e)| e).collect()
    }

    pub fn launch(path: &Path) {
        let target = path.to_string_lossy();
        if !crate::shells::launcher::shell_execute_open(&target) {
            let _ = Command::new("cmd")
                .args(["/C", "start", "", &target])
                .spawn();
        }
    }
}

fn score_app_match(name: &str, full: &str, q: &str) -> i32 {
    if name == q {
        return 1000;
    }
    if name.starts_with(q) {
        return 700 - name.len().min(200) as i32;
    }
    if let Some(idx) = name.find(q) {
        return 500 - (idx as i32) * 3;
    }
    if full.contains(q) {
        return 260;
    }
    // Fuzzy ordered-character subsequence match (e.g. "vsc" -> "Visual Studio Code").
    let mut q_chars = q.chars();
    let mut next_q = q_chars.next();
    for c in name.chars() {
        if let Some(qc) = next_q {
            if c == qc {
                next_q = q_chars.next();
            }
        } else {
            break;
        }
    }
    if next_q.is_none() {
        (150 - name.len().min(120) as i32).max(10)
    } else {
        0
    }
}

fn collect_shortcuts(
    dir: &Path,
    seen: &mut HashSet<String>,
    out: &mut Vec<AppEntry>,
    depth: usize,
) {
    if depth > 4 || out.len() >= 500 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let folder_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.eq_ignore_ascii_case("Programs"))
        .unwrap_or("Application");
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_shortcuts(&p, seen, out, depth + 1);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("exe"))
            .unwrap_or(false)
        {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                let low = stem.to_lowercase();
                if !low.contains("uninstall")
                    && !low.contains("readme")
                    && !low.contains("help")
                    && !low.contains("manual")
                    && !low.contains("website")
                    && seen.insert(low)
                {
                    let name = stem.to_string();
                    let search_key = format!("{} {}", name, folder_name).to_lowercase();
                    out.push(AppEntry {
                        name,
                        subtitle: folder_name.to_string(),
                        path: p,
                        search_key,
                    });
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Foreground Window, Running Windows, Disk Usage & Session Power
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct RunningWindow {
    pub hwnd: isize,
    pub title: String,
    pub is_foreground: bool,
    /// The owning process's executable, for its app icon.
    pub exe: Option<PathBuf>,
}

pub(crate) fn process_exe_path(pid: u32) -> Option<PathBuf> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
                .is_ok();
        let _ = CloseHandle(h);
        ok.then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

pub fn foreground_window_title() -> String {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return String::new();
        }
        window_title(fg)
    }
}

pub fn list_running_windows(self_pid: u32, max_count: usize) -> Vec<RunningWindow> {
    struct Ctx {
        self_pid: u32,
        fg: HWND,
        max_count: usize,
        out: Vec<RunningWindow>,
    }
    let mut ctx = Ctx {
        self_pid,
        fg: unsafe { GetForegroundWindow() },
        max_count,
        out: Vec::new(),
    };
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if ctx.out.len() >= ctx.max_count {
            return BOOL(0);
        }
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.self_pid {
            return BOOL(1);
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 && (ex & WS_EX_APPWINDOW.0) == 0 {
            return BOOL(1);
        }
        let title = window_title(hwnd);
        if title.is_empty() || is_shell_class(&window_class(hwnd)) {
            return BOOL(1);
        }
        ctx.out.push(RunningWindow {
            hwnd: hwnd.0 as isize,
            title,
            is_foreground: hwnd == ctx.fg,
            exe: process_exe_path(pid),
        });
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.out
}

/// Dock click: brings the window up, or minimises it when it was already the active window
/// (as on Linux docks and the Windows taskbar).
pub fn activate_or_minimize(hwnd_raw: isize, was_active: bool) {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return;
        }
        if was_active && !IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
            return;
        }
    }
    focus_window(hwnd_raw);
}

/// Asks the window to close, as its own close button would.
pub fn close_window(hwnd_raw: isize) {
    unsafe {
        let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// A window's rectangle in physical screen pixels.
pub fn window_rect(hwnd_raw: isize) -> Option<RECT> {
    let mut rc = RECT::default();
    unsafe { GetWindowRect(HWND(hwnd_raw as *mut _), &mut rc).ok()? };
    (rc.right > rc.left && rc.bottom > rc.top).then_some(rc)
}

/// The primary monitor's work area (without the taskbar), in physical pixels.
pub fn primary_work_area() -> RECT {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut rc = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if ok && rc.right > rc.left && rc.bottom > rc.top {
        rc
    } else {
        let m = primary_monitor();
        RECT {
            left: m.left,
            top: m.top,
            right: m.right,
            bottom: m.bottom,
        }
    }
}

/// Whether an app window (visible, not minimised, not this process) overlaps `area`
/// (physical pixels): the dock's "hide when a window covers it".
pub fn app_window_overlaps(self_pid: u32, area: RECT) -> bool {
    struct Ctx {
        self_pid: u32,
        area: RECT,
        hit: bool,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_cloaked(hwnd) {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.self_pid {
            return BOOL(1);
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 && (ex & WS_EX_APPWINDOW.0) == 0 {
            return BOOL(1);
        }
        if window_title(hwnd).is_empty() || is_shell_class(&window_class(hwnd)) {
            return BOOL(1);
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return BOOL(1);
        }
        let a = ctx.area;
        if rc.left < a.right && rc.right > a.left && rc.top < a.bottom && rc.bottom > a.top {
            ctx.hit = true;
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut ctx = Ctx {
        self_pid,
        area,
        hit: false,
    };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.hit
}

pub fn focus_window(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if IsWindow(hwnd).as_bool() {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

// ---------------------------------------------------------------------------
// Desktop work-area reservation (Win32 AppBar)
// ---------------------------------------------------------------------------

/// Screen edge a shell bar docks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppBarEdge {
    Left,
    Top,
    Right,
    Bottom,
}

impl AppBarEdge {
    fn abe(self) -> u32 {
        match self {
            AppBarEdge::Left => ABE_LEFT,
            AppBarEdge::Top => ABE_TOP,
            AppBarEdge::Right => ABE_RIGHT,
            AppBarEdge::Bottom => ABE_BOTTOM,
        }
    }
}

/// Docked rectangle of `thickness` pixels along `edge` of `mon` (physical pixels).
pub fn appbar_rect(mon: &MonitorRect, edge: AppBarEdge, thickness: i32) -> RECT {
    let t = thickness.max(1);
    let mut rc = RECT {
        left: mon.left,
        top: mon.top,
        right: mon.right,
        bottom: mon.bottom,
    };
    match edge {
        AppBarEdge::Top => rc.bottom = rc.top + t,
        AppBarEdge::Bottom => rc.top = rc.bottom - t,
        AppBarEdge::Left => rc.right = rc.left + t,
        AppBarEdge::Right => rc.left = rc.right - t,
    }
    rc
}

/// Registers a shell bar window as a Windows AppBar so maximized windows and desktop icons
/// stay clear of it (like the taskbar). The reservation is released on `release()` / drop,
/// and Explorer also drops it automatically once the window is destroyed.
pub struct AppBarReservation {
    hwnd: isize,
    applied: Option<(AppBarEdge, i32, RECT)>,
}

const WM_SHELL_APPBAR: u32 = 0x8000 + 0x51; // WM_APP + 0x51 (notifications are ignored)

impl AppBarReservation {
    pub fn new() -> Self {
        Self {
            hwnd: 0,
            applied: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.hwnd != 0
    }

    /// Reserves `thickness_px` along `edge` of the primary monitor for `hwnd`. Idempotent:
    /// only talks to the shell when the window, edge, size or monitor geometry changes.
    /// Returns the docked rectangle actually granted (physical pixels).
    pub fn ensure(&mut self, hwnd: isize, edge: AppBarEdge, thickness_px: i32) -> Option<RECT> {
        if hwnd == 0 {
            return None;
        }
        let mon = primary_monitor();
        let wanted = appbar_rect(&mon, edge, thickness_px);
        if self.hwnd == hwnd {
            if let Some((e, t, rc)) = self.applied {
                if e == edge && t == thickness_px && rc == wanted {
                    return Some(rc);
                }
            }
        } else {
            self.release();
        }
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: HWND(hwnd as *mut _),
            uCallbackMessage: WM_SHELL_APPBAR,
            uEdge: edge.abe(),
            rc: wanted,
            ..Default::default()
        };
        unsafe {
            if self.hwnd == 0 {
                if SHAppBarMessage(ABM_NEW, &mut abd) == 0 {
                    return None;
                }
                self.hwnd = hwnd;
            }
            // Let the shell move us clear of other bars (e.g. a top taskbar), then keep the
            // requested thickness from the granted edge.
            let _ = SHAppBarMessage(ABM_QUERYPOS, &mut abd);
            match edge {
                AppBarEdge::Top => abd.rc.bottom = abd.rc.top + thickness_px,
                AppBarEdge::Bottom => abd.rc.top = abd.rc.bottom - thickness_px,
                AppBarEdge::Left => abd.rc.right = abd.rc.left + thickness_px,
                AppBarEdge::Right => abd.rc.left = abd.rc.right - thickness_px,
            }
            let _ = SHAppBarMessage(ABM_SETPOS, &mut abd);
        }
        self.applied = Some((edge, thickness_px, wanted));
        Some(abd.rc)
    }

    pub fn release(&mut self) {
        if self.hwnd == 0 {
            return;
        }
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: HWND(self.hwnd as *mut _),
            ..Default::default()
        };
        unsafe {
            let _ = SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
        self.hwnd = 0;
        self.applied = None;
    }
}

impl Default for AppBarReservation {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AppBarReservation {
    fn drop(&mut self) {
        self.release();
    }
}

/// One shape contributing to a shell window's Win32 GDI clipping region (`SetWindowRgn`),
/// giving 100% real desktop transparency and OS-level click-through outside bars, floating
/// Waybar islands, notches, drawers, and Caelestia concave corner fillets on every GPU driver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegionPart {
    /// Axis-aligned rectangle in logical points `(x, y, w, h)`.
    Rect(i32, i32, i32, i32),
    /// Rounded rectangle in logical points `(x, y, w, h, radius)`.
    RoundRect(i32, i32, i32, i32, i32),
    /// Inverted quarter-circle concave fillet in logical points `(x, y, radius, corner)`
    /// where `corner` is `0=TL, 1=TR, 2=BR, 3=BL`.
    ConcaveFillet(i32, i32, i32, u8),
}

/// Keeps a shell bar's own window docked: finds this process's window lazily, refreshes the
/// AppBar reservation at most once per second, and optionally maintains a cached `SetWindowRgn`
/// mask so floating pills, notches, and concave fillets never show opaque black backing boxes.
pub struct ShellDock {
    appbar: AppBarReservation,
    hwnd: Option<isize>,
    last_check: Option<std::time::Instant>,
    granted: Option<RECT>,
    last_region_key: Option<(i32, Vec<RegionPart>)>,
    last_size_check: Option<std::time::Instant>,
}

impl ShellDock {
    pub fn new() -> Self {
        Self {
            appbar: AppBarReservation::new(),
            hwnd: None,
            last_check: None,
            granted: None,
            last_region_key: None,
            last_size_check: None,
        }
    }

    /// Returns the cached top-level HWND of the current shell process, resolving it lazily.
    pub fn hwnd(&mut self) -> Option<isize> {
        if self.hwnd.is_none() {
            self.hwnd = find_main_window_of_pid(std::process::id());
        }
        self.hwnd
    }

    /// `thickness_pt` is in logical points; `enabled = false` releases the reservation.
    pub fn tick(&mut self, enabled: bool, edge: AppBarEdge, thickness_pt: f32) {
        self.tick_aligned(enabled, edge, thickness_pt, false);
    }

    /// Same as `tick`, with optional horizontal centering inside the granted AppBar strip.
    pub fn tick_aligned(
        &mut self,
        enabled: bool,
        edge: AppBarEdge,
        thickness_pt: f32,
        center_x: bool,
    ) {
        if !enabled {
            self.appbar.release();
            self.granted = None;
            return;
        }
        let now = std::time::Instant::now();
        let due = self
            .last_check
            .map(|t| now.duration_since(t).as_millis() >= 1000)
            .unwrap_or(true);
        if due {
            self.last_check = Some(now);
            if self.hwnd.is_none() {
                self.hwnd = find_main_window_of_pid(std::process::id());
            }
            if let Some(h) = self.hwnd {
                let k = primary_monitor().dpi_scale.max(0.5);
                self.granted = self
                    .appbar
                    .ensure(h, edge, (thickness_pt * k).round() as i32);
            }
        }
        if let (Some(h), Some(rc)) = (self.hwnd, self.granted) {
            let hwnd = HWND(h as *mut _);
            let mut cur = RECT::default();
            unsafe {
                if GetWindowRect(hwnd, &mut cur).is_ok() {
                    let target_x = if center_x {
                        let cur_w = cur.right - cur.left;
                        rc.left + ((rc.right - rc.left) - cur_w) / 2
                    } else {
                        rc.left
                    };
                    if cur.left != target_x || cur.top != rc.top {
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            target_x,
                            rc.top,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
            }
        }
    }

    /// Keeps the shell window at `w_px` x `h_px` physical pixels. Windows can clip a new
    /// window to the work area (e.g. 1918x1023 instead of the 1920x1079 asked for), which cut
    /// off the bottom of the screen where the dock lives; a resize after creation sticks.
    pub fn keep_size(&mut self, w_px: i32, h_px: i32) {
        let now = std::time::Instant::now();
        if self
            .last_size_check
            .is_some_and(|t| now.duration_since(t).as_millis() < 1000)
        {
            return;
        }
        self.last_size_check = Some(now);
        let Some(h) = self.hwnd() else {
            return;
        };
        let hwnd = HWND(h as *mut _);
        let mut cur = RECT::default();
        unsafe {
            if GetWindowRect(hwnd, &mut cur).is_ok()
                && (((cur.right - cur.left) - w_px).abs() > 1
                    || ((cur.bottom - cur.top) - h_px).abs() > 1)
            {
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    0,
                    0,
                    w_px,
                    h_px,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    /// Applies a cached Win32 GDI clipping region (`SetWindowRgn`) built from logical-point
    /// shapes. Zero work when the region matches the previous frame.
    pub fn set_region(&mut self, parts: &[RegionPart]) {
        if self.hwnd.is_none() {
            self.hwnd = find_main_window_of_pid(std::process::id());
        }
        let Some(h) = self.hwnd else {
            return;
        };
        let scale = primary_monitor().dpi_scale.max(0.5);
        let dpi_key = (scale * 100.0).round() as i32;
        if let Some((prev_dpi, prev_parts)) = &self.last_region_key {
            if *prev_dpi == dpi_key && prev_parts.as_slice() == parts {
                return;
            }
        }
        self.last_region_key = Some((dpi_key, parts.to_vec()));

        let hwnd = HWND(h as *mut _);
        unsafe {
            if parts.is_empty() {
                let _ = SetWindowRgn(hwnd, HRGN::default(), true);
                return;
            }
            let mut acc = HRGN::default();
            for part in parts {
                let hrgn = match *part {
                    RegionPart::Rect(x, y, w, h) => {
                        let x0 = (x as f32 * scale).floor() as i32;
                        let y0 = (y as f32 * scale).floor() as i32;
                        let x1 = ((x + w) as f32 * scale).ceil() as i32;
                        let y1 = ((y + h) as f32 * scale).ceil() as i32;
                        CreateRectRgn(x0, y0, x1, y1)
                    }
                    RegionPart::RoundRect(x, y, w, h, r) => {
                        let x0 = (x as f32 * scale).floor() as i32;
                        let y0 = (y as f32 * scale).floor() as i32;
                        let x1 = ((x + w) as f32 * scale).ceil() as i32;
                        let y1 = ((y + h) as f32 * scale).ceil() as i32;
                        let d = ((r as f32 * scale) * 2.0).round() as i32;
                        CreateRoundRectRgn(x0, y0, x1 + 1, y1 + 1, d, d)
                    }
                    RegionPart::ConcaveFillet(x, y, r, corner) => {
                        let fx = x as f32 * scale;
                        let fy = y as f32 * scale;
                        let fr = (r as f32 * scale).max(2.0);
                        let (vx, vy, cx, cy, a0, a1) = match corner {
                            0 => (
                                fx,
                                fy,
                                fx + fr,
                                fy + fr,
                                std::f32::consts::PI,
                                std::f32::consts::PI + std::f32::consts::FRAC_PI_2,
                            ),
                            1 => (
                                fx + fr,
                                fy,
                                fx,
                                fy + fr,
                                -std::f32::consts::FRAC_PI_2,
                                0.0_f32,
                            ),
                            2 => (
                                fx + fr,
                                fy + fr,
                                fx,
                                fy,
                                0.0_f32,
                                std::f32::consts::FRAC_PI_2,
                            ),
                            _ => (
                                fx,
                                fy + fr,
                                fx + fr,
                                fy,
                                std::f32::consts::FRAC_PI_2,
                                std::f32::consts::PI,
                            ),
                        };
                        const SEG: usize = 16;
                        let mut pts = Vec::with_capacity(SEG + 2);
                        pts.push(POINT {
                            x: vx.round() as i32,
                            y: vy.round() as i32,
                        });
                        for s in 0..=SEG {
                            let t = s as f32 / SEG as f32;
                            let a = a0 + (a1 - a0) * t;
                            pts.push(POINT {
                                x: (cx + fr * a.cos()).round() as i32,
                                y: (cy + fr * a.sin()).round() as i32,
                            });
                        }
                        CreatePolygonRgn(&pts, ALTERNATE)
                    }
                };
                if hrgn.is_invalid() {
                    continue;
                }
                if acc.is_invalid() {
                    acc = hrgn;
                } else {
                    let _ = CombineRgn(acc, acc, hrgn, RGN_OR);
                    let _ = DeleteObject(HGDIOBJ(hrgn.0));
                }
            }
            if !acc.is_invalid() {
                // On success, Windows takes ownership of `acc`; only delete on failure.
                if SetWindowRgn(hwnd, acc, true) == 0 {
                    let _ = DeleteObject(HGDIOBJ(acc.0));
                }
            }
        }
    }
}

impl Default for ShellDock {
    fn default() -> Self {
        Self::new()
    }
}

/// Asks the main window of `pid` to close (WM_CLOSE) so the process can run its cleanup
/// (restore the taskbar, release the AppBar, remove gaps). Returns `false` if no window.
pub fn request_close_process_window(pid: u32) -> bool {
    let Some(raw) = find_main_window_of_pid(pid) else {
        return false;
    };
    unsafe { PostMessageW(HWND(raw as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() }
}

/// Finds the first visible, titled, top-level (unowned) window owned by `pid`.
pub fn find_main_window_of_pid(pid: u32) -> Option<isize> {
    struct Ctx {
        pid: u32,
        found: Option<isize>,
    }
    let mut ctx = Ctx { pid, found: None };
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        let mut wpid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut wpid));
        if wpid != ctx.pid || !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        if GetWindow(hwnd, GW_OWNER)
            .map(|o| !o.0.is_null())
            .unwrap_or(false)
        {
            return BOOL(1);
        }
        if window_title(hwnd).is_empty() {
            return BOOL(1);
        }
        ctx.found = Some(hwnd.0 as isize);
        BOOL(0)
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}

/// Restores (if minimized) and activates the main window of `pid`. Returns `true` when a
/// window was found. Activation succeeds when the caller holds foreground rights (e.g. it
/// just handled a tray click or hotkey, or the launcher called `allow_any_foreground`).
pub fn bring_process_to_front(pid: u32) -> bool {
    let Some(raw) = find_main_window_of_pid(pid) else {
        return false;
    };
    let hwnd = HWND(raw as *mut _);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    true
}

/// Lets any process (e.g. the background daemon) take the foreground once. Call this from a
/// short-lived, user-launched process before it signals the daemon to show a window.
pub fn allow_any_foreground() {
    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(dwprocessid: u32) -> i32;
    }
    unsafe {
        let _ = AllowSetForegroundWindow(u32::MAX); // ASFW_ANY
    }
}

pub fn system_drive_usage_pct() -> f32 {
    let root = to_wide(r"C:\");
    let mut avail = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    unsafe {
        if GetDiskFreeSpaceExW(
            PCWSTR(root.as_ptr()),
            Some(&mut avail),
            Some(&mut total),
            Some(&mut free),
        )
        .is_ok()
            && total > 0
        {
            return (((total.saturating_sub(free)) as f64 / total as f64) * 100.0) as f32;
        }
    }
    0.0
}

pub fn run_power_action(action: &str) {
    match action {
        "lock" => {
            #[link(name = "user32")]
            extern "system" {
                fn LockWorkStation() -> i32;
            }
            unsafe {
                let _ = LockWorkStation();
            }
        }
        "sleep" => {
            let _ = Command::new("rundll32.exe")
                .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                .spawn();
        }
        "restart" => {
            let _ = Command::new("shutdown").args(["/r", "/t", "0"]).spawn();
        }
        "shutdown" => {
            let _ = Command::new("shutdown").args(["/s", "/t", "0"]).spawn();
        }
        "signout" => {
            let _ = Command::new("shutdown").args(["/l"]).spawn();
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// 5. Click-Through Warm Amber Blue Light Filter Overlay (Pure Win32)
// ---------------------------------------------------------------------------

static BLUELIGHT_CLASS: OnceLock<()> = OnceLock::new();

pub struct BlueLightOverlay {
    hwnd: HWND,
    enabled: bool,
}

impl BlueLightOverlay {
    pub fn new() -> Self {
        Self {
            hwnd: HWND::default(),
            enabled: false,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, on: bool) {
        if self.enabled == on {
            return;
        }
        self.enabled = on;
        if on {
            self.ensure_window();
            if !self.hwnd.0.is_null() {
                let mon = primary_monitor();
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        mon.left,
                        mon.top,
                        mon.width(),
                        mon.height(),
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
            }
        } else if !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    fn ensure_window(&mut self) {
        if !self.hwnd.0.is_null() {
            return;
        }
        let cls = to_wide("DiyarDeskBlueLightOverlay");
        let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
        BLUELIGHT_CLASS.get_or_init(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(bluelight_wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
        let mon = primary_monitor();
        let title = to_wide("DiyarDesk Blue Light");
        if let Ok(hwnd) = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                mon.left,
                mon.top,
                mon.width(),
                mon.height(),
                HWND::default(),
                None,
                hinst,
                None,
            )
        } {
            unsafe {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 46, LWA_ALPHA);
            }
            self.hwnd = hwnd;
        }
    }
}

impl Default for BlueLightOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for BlueLightOverlay {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
}

unsafe extern "system" fn bluelight_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        // Warm amber RGB(255, 148, 40) -> COLORREF 0x002894FF (BGR)
        let brush = CreateSolidBrush(COLORREF(0x0028_94FF));
        let _ = FillRect(hdc, &ps.rcPaint, brush);
        let _ = DeleteObject(brush);
        let _ = EndPaint(hwnd, &ps);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ---------------------------------------------------------------------------
// 6. Hyprland-style Window Gaps & Master-Stack Auto-Tiling Manager
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl WorkRect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }
    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[derive(Clone, Copy, Debug)]
struct SavedWindowState {
    raw_rect: RECT,
    was_maximized: bool,
    last_target: WorkRect,
}

pub struct HyprGapsManager {
    saved: BTreeMap<isize, SavedWindowState>,
    tile_order: Vec<isize>,
    was_auto_tile: bool,
}

impl HyprGapsManager {
    pub fn new() -> Self {
        Self {
            saved: BTreeMap::new(),
            tile_order: Vec::new(),
            was_auto_tile: false,
        }
    }

    pub fn compute_work_area(
        mon: &MonitorRect,
        outer_gap_px: i32,
        top_inset_px: i32,
        bottom_inset_px: i32,
        left_inset_px: i32,
        right_inset_px: i32,
    ) -> WorkRect {
        let g = outer_gap_px.max(0);
        let left = mon.left + left_inset_px.max(0) + g;
        let top = mon.top + top_inset_px.max(0) + g;
        let right = (mon.right - right_inset_px.max(0) - g).max(left + 320);
        let bottom = (mon.bottom - bottom_inset_px.max(0) - g).max(top + 240);
        WorkRect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Computes Master-Stack tile target rectangles for `count` windows inside `work`.
    pub fn compute_master_stack_rects(
        work: WorkRect,
        count: usize,
        inner_gap_px: i32,
    ) -> Vec<WorkRect> {
        let g = inner_gap_px.max(0);
        let n = count.min(16);
        if n == 0 {
            return Vec::new();
        }
        if n == 1 {
            return vec![work];
        }
        if n == 2 {
            let w_left = (work.width() - g) / 2;
            let w_right = work.width() - g - w_left;
            return vec![
                WorkRect {
                    left: work.left,
                    top: work.top,
                    right: work.left + w_left,
                    bottom: work.bottom,
                },
                WorkRect {
                    left: work.left + w_left + g,
                    top: work.top,
                    right: work.left + w_left + g + w_right,
                    bottom: work.bottom,
                },
            ];
        }
        let w_master = (work.width() - g) / 2;
        let stack_x = work.left + w_master + g;
        let mut rects = Vec::with_capacity(n);
        rects.push(WorkRect {
            left: work.left,
            top: work.top,
            right: work.left + w_master,
            bottom: work.bottom,
        });
        let right_count = (n - 1).min(3);
        let total_gap_y = g * ((right_count as i32) - 1);
        let cell_h = ((work.height() - total_gap_y) / (right_count as i32)).max(180);
        for i in 0..right_count {
            let cy = work.top + (i as i32) * (cell_h + g);
            let bottom = if i + 1 == right_count {
                work.bottom
            } else {
                cy + cell_h
            };
            rects.push(WorkRect {
                left: stack_x,
                top: cy,
                right: work.right,
                bottom,
            });
        }
        if n > 4 {
            let last = *rects.last().unwrap();
            for _ in 4..n {
                rects.push(last);
            }
        }
        rects
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        enabled: bool,
        auto_tile: bool,
        outer_gap_px: i32,
        inner_gap_px: i32,
        top_inset_px: i32,
        bottom_inset_px: i32,
        left_inset_px: i32,
        right_inset_px: i32,
        force: bool,
    ) {
        if !enabled {
            self.restore_all();
            return;
        }
        unsafe {
            // Pause while user is dragging a window with the left mouse button.
            if !force && (GetAsyncKeyState(0x01) as u16 & 0x8000) != 0 {
                return;
            }
        }
        self.saved
            .retain(|&h, _| unsafe { IsWindow(HWND(h as *mut _)).as_bool() });

        let mon = primary_monitor();
        // Gap/inset arguments are logical points (shell bar = 44 pt, taskbar = 48 pt); convert
        // to physical pixels so windows clear the bars at 125% / 150% scaling too.
        let k = mon.dpi_scale.max(0.5);
        let px = |v: i32| ((v as f32) * k).round() as i32;
        let inner_gap_px = px(inner_gap_px);
        let work = Self::compute_work_area(
            &mon,
            px(outer_gap_px),
            px(top_inset_px),
            px(bottom_inset_px),
            px(left_inset_px),
            px(right_inset_px),
        );
        if work.width() < 320 || work.height() < 240 {
            return;
        }

        let self_pid = std::process::id();
        let wins = enumerate_manageable_windows(&mon, self_pid);
        if wins.is_empty() {
            self.tile_order.clear();
            return;
        }

        if auto_tile {
            if !self.was_auto_tile {
                self.tile_order.clear();
            }
            self.was_auto_tile = true;
            self.sync_tile_order(&wins);
            let rects = Self::compute_master_stack_rects(work, self.tile_order.len(), inner_gap_px);
            let order = self.tile_order.clone();
            for (h, target) in order.into_iter().zip(rects) {
                self.place_window_exact(HWND(h as *mut _), target);
            }
            return;
        }

        self.was_auto_tile = false;
        self.tile_order.clear();
        let fg = unsafe { GetForegroundWindow() };
        for h in wins {
            let hwnd = HWND(h as *mut _);
            if unsafe { IsZoomed(hwnd).as_bool() } {
                self.place_window_exact(hwnd, work);
                continue;
            }
            if let Some((_, vis)) = try_get_visible_rect(hwnd) {
                let overflows = vis.left < work.left - 2
                    || vis.top < work.top - 2
                    || vis.right > work.right + 2
                    || vis.bottom > work.bottom + 2;
                let managed = self.saved.get(&h).copied();
                let stale = managed.map(|m| m.last_target != work).unwrap_or(false);
                if overflows || stale || (force && (managed.is_some() || hwnd == fg)) {
                    self.place_window_exact(hwnd, work);
                }
            }
        }
    }

    fn sync_tile_order(&mut self, current: &[isize]) {
        let present: HashSet<isize> = current.iter().copied().collect();
        self.tile_order.retain(|h| present.contains(h));
        let tracked: HashSet<isize> = self.tile_order.iter().copied().collect();
        for &h in current {
            if !tracked.contains(&h) {
                self.tile_order.push(h);
            }
        }
    }

    fn place_window_exact(&mut self, hwnd: HWND, target: WorkRect) {
        if target.width() < 240 || target.height() < 180 {
            return;
        }
        let Some((mut raw, mut vis)) = try_get_visible_rect(hwnd) else {
            return;
        };
        let key = hwnd.0 as isize;
        let st = self.saved.entry(key).or_insert(SavedWindowState {
            raw_rect: raw,
            was_maximized: unsafe { IsZoomed(hwnd).as_bool() },
            last_target: WorkRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
        });
        unsafe {
            if IsZoomed(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                if let Some((r2, v2)) = try_get_visible_rect(hwnd) {
                    raw = r2;
                    vis = v2;
                }
            }
        }
        if (vis.left - target.left).abs() <= 2
            && (vis.top - target.top).abs() <= 2
            && (vis.right - target.right).abs() <= 2
            && (vis.bottom - target.bottom).abs() <= 2
        {
            st.last_target = target;
            return;
        }
        let pad_l = (vis.left - raw.left).clamp(-24, 24);
        let pad_t = (vis.top - raw.top).clamp(-24, 24);
        let pad_r = (raw.right - vis.right).clamp(-24, 24);
        let pad_b = (raw.bottom - vis.bottom).clamp(-24, 24);
        let nx = target.left - pad_l;
        let ny = target.top - pad_t;
        let nw = (target.width() + pad_l + pad_r).max(240);
        let nh = (target.height() + pad_t + pad_b).max(180);
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                nx,
                ny,
                nw,
                nh,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
        }
        st.last_target = target;
    }

    pub fn restore_all(&mut self) {
        self.tile_order.clear();
        self.was_auto_tile = false;
        let entries: Vec<(isize, SavedWindowState)> =
            self.saved.iter().map(|(&k, &v)| (k, v)).collect();
        self.saved.clear();
        for (h, st) in entries {
            let hwnd = HWND(h as *mut _);
            unsafe {
                if !IsWindow(hwnd).as_bool() {
                    continue;
                }
                let w = (st.raw_rect.right - st.raw_rect.left).max(240);
                let hh = (st.raw_rect.bottom - st.raw_rect.top).max(180);
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    st.raw_rect.left,
                    st.raw_rect.top,
                    w,
                    hh,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                if st.was_maximized && !IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                }
            }
        }
    }
}

impl Default for HyprGapsManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HyprGapsManager {
    fn drop(&mut self) {
        self.restore_all();
    }
}

// ---------------------------------------------------------------------------
// Internal Win32 Helpers
// ---------------------------------------------------------------------------

pub fn primary_monitor() -> MonitorRect {
    enumerate_monitors()
        .into_iter()
        .next()
        .unwrap_or(MonitorRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
            is_primary: true,
            dpi_scale: 1.0,
        })
}

fn enumerate_manageable_windows(mon: &MonitorRect, self_pid: u32) -> Vec<isize> {
    struct Ctx<'a> {
        mon: &'a MonitorRect,
        self_pid: u32,
        out: Vec<isize>,
    }
    let mut ctx = Ctx {
        mon,
        self_pid,
        out: Vec::new(),
    };
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if ctx.out.len() >= 32 {
            return BOOL(0);
        }
        if is_manageable_window(hwnd, ctx.mon, ctx.self_pid) {
            ctx.out.push(hwnd.0 as isize);
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.out
}

/// Window-style part of the tiling filter. Always-on-top windows are never tiled: they are
/// desktop shell bars and their pop-ups (another DiyarDesk shell, its notch or drawer), the
/// OSD, pinned overlays and video players, which a tiler squeezing them into a slot would
/// break. Tool windows, owned dialogs and fixed-size windows are skipped as before.
fn styles_are_tileable(style: u32, ex: u32, owned: bool) -> bool {
    let app_win = (ex & WS_EX_APPWINDOW.0) != 0;
    let tool_win = (ex & WS_EX_TOOLWINDOW.0) != 0;
    if (ex & WS_EX_TOPMOST.0) != 0 {
        return false;
    }
    if tool_win && !app_win {
        return false;
    }
    if owned && !app_win {
        return false;
    }
    (style & WS_THICKFRAME.0) != 0
}

unsafe fn is_manageable_window(hwnd: HWND, mon: &MonitorRect, self_pid: u32) -> bool {
    if hwnd.0.is_null()
        || !IsWindow(hwnd).as_bool()
        || !IsWindowVisible(hwnd).as_bool()
        || IsIconic(hwnd).as_bool()
    {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == self_pid {
        return false;
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    let owned = !GetWindow(hwnd, GW_OWNER).unwrap_or_default().0.is_null();
    if !styles_are_tileable(style, ex, owned) {
        return false;
    }
    if is_cloaked(hwnd) || GetWindowTextLengthW(hwnd) <= 0 {
        return false;
    }
    if is_shell_class(&window_class(hwnd)) {
        return false;
    }
    let Some((_, vis)) = try_get_visible_rect(hwnd) else {
        return false;
    };
    if vis.width() < 160 || vis.height() < 120 {
        return false;
    }
    let cx = (vis.left + vis.right) / 2;
    let cy = (vis.top + vis.bottom) / 2;
    if cx < mon.left || cx >= mon.right || cy < mon.top || cy >= mon.bottom {
        return false;
    }
    let covers_all = vis.left <= mon.left + 2
        && vis.top <= mon.top + 2
        && vis.right >= mon.right - 2
        && vis.bottom >= mon.bottom - 2;
    !(covers_all && !IsZoomed(hwnd).as_bool())
}

pub(crate) fn try_get_visible_rect(hwnd: HWND) -> Option<(RECT, WorkRect)> {
    unsafe {
        let mut raw = RECT::default();
        if GetWindowRect(hwnd, &mut raw).is_err() {
            return None;
        }
        let mut dwm = RECT::default();
        let vis = if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut dwm as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
            && dwm.right > dwm.left
            && dwm.bottom > dwm.top
        {
            WorkRect {
                left: dwm.left,
                top: dwm.top,
                right: dwm.right,
                bottom: dwm.bottom,
            }
        } else if raw.right > raw.left && raw.bottom > raw.top {
            WorkRect {
                left: raw.left,
                top: raw.top,
                right: raw.right,
                bottom: raw.bottom,
            }
        } else {
            return None;
        };
        Some((raw, vis))
    }
}

pub(crate) unsafe fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut _ as *mut _,
        std::mem::size_of::<u32>() as u32,
    )
    .is_ok()
        && cloaked != 0
}

pub(crate) unsafe fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 96];
    let n = GetClassNameW(hwnd, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

unsafe fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = GetWindowTextW(hwnd, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

pub(crate) fn is_shell_class(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "SHELLDLL_DefView"
            | "SysListView32"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "ApplicationManager_DesktopShellWindow"
            | "Windows.UI.Core.CoreWindow"
            | "TaskListThumbnailWnd"
            | "MultitaskingViewFrame"
            | "XamlExplorerHostIslandWindow"
            | "SearchHost"
            | "NotifyIconOverflowWindow"
            | "DiyarDeskWallpaperGL"
            | "DiyarDeskGlChild"
            | "DiyarDeskBlueLightOverlay"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiler_skips_topmost_shell_windows_but_keeps_normal_apps() {
        let normal = WS_THICKFRAME.0;
        // A regular resizable app window is tiled.
        assert!(styles_are_tileable(normal, 0, false));
        assert!(styles_are_tileable(normal, WS_EX_APPWINDOW.0, false));
        // An undecorated, resizable, always-on-top shell bar/drawer (another DiyarDesk shell,
        // as eframe creates them) must never be squeezed into a tile.
        assert!(!styles_are_tileable(
            normal,
            WS_EX_TOPMOST.0 | WS_EX_APPWINDOW.0,
            false
        ));
        // Tool windows, owned dialogs and fixed-size windows stay excluded.
        assert!(!styles_are_tileable(normal, WS_EX_TOOLWINDOW.0, false));
        assert!(!styles_are_tileable(normal, 0, true));
        assert!(!styles_are_tileable(0, 0, false));
    }

    #[test]
    fn appbar_rect_docks_to_each_edge_of_offset_monitor() {
        let mon = MonitorRect {
            left: -1920,
            top: 100,
            right: 0,
            bottom: 1180,
            is_primary: false,
            dpi_scale: 1.25,
        };
        let top = appbar_rect(&mon, AppBarEdge::Top, 55);
        assert_eq!(
            (top.left, top.top, top.right, top.bottom),
            (-1920, 100, 0, 155)
        );
        let bottom = appbar_rect(&mon, AppBarEdge::Bottom, 60);
        assert_eq!((bottom.top, bottom.bottom), (1120, 1180));
        let left = appbar_rect(&mon, AppBarEdge::Left, 68);
        assert_eq!(
            (left.left, left.right, left.top, left.bottom),
            (-1920, -1852, 100, 1180)
        );
        let right = appbar_rect(&mon, AppBarEdge::Right, 68);
        assert_eq!((right.left, right.right), (-68, 0));
        // Degenerate thickness still yields a 1px strip.
        assert_eq!(appbar_rect(&mon, AppBarEdge::Top, 0).bottom, 101);
    }

    #[test]
    fn hypr_gaps_master_stack_geometry_is_exact() {
        let mon = MonitorRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
            is_primary: true,
            dpi_scale: 1.0,
        };
        let work = HyprGapsManager::compute_work_area(&mon, 12, 44, 0, 0, 0);
        assert_eq!(work.left, 12);
        assert_eq!(work.top, 56);
        assert_eq!(work.right, 1908);
        assert_eq!(work.bottom, 1068);

        // 1 window -> full work area
        let r1 = HyprGapsManager::compute_master_stack_rects(work, 1, 10);
        assert_eq!(r1, vec![work]);

        // 2 windows -> 50/50 split with 10px inner gap
        let r2 = HyprGapsManager::compute_master_stack_rects(work, 2, 10);
        assert_eq!(r2.len(), 2);
        assert_eq!(r2[1].left - r2[0].right, 10);
        assert_eq!(r2[1].right, work.right);

        // 4 windows -> 1 left master + 3 right vertical stack
        let r4 = HyprGapsManager::compute_master_stack_rects(work, 4, 10);
        assert_eq!(r4.len(), 4);
        assert_eq!(r4[0].bottom, work.bottom);
        assert_eq!(r4[3].bottom, work.bottom);
        assert_eq!(r4[2].top - r4[1].bottom, 10);
    }
}
