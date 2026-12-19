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

use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, PAINTSTRUCT,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows, FindWindowW, GetClassNameW,
    GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    RegisterClassExW, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
    GWL_EXSTYLE, GWL_STYLE, GW_OWNER, HWND_TOPMOST, LWA_ALPHA, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_MAXIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE,
    WM_PAINT, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP, WS_THICKFRAME,
};

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

// ---------------------------------------------------------------------------
// 1. Master Audio Volume Controller (IAudioEndpointVolume)
// ---------------------------------------------------------------------------

pub struct ShellAudioController {
    endpoint: Option<IAudioEndpointVolume>,
}

impl ShellAudioController {
    pub fn new() -> Self {
        let mut s = Self { endpoint: None };
        s.init();
        s
    }

    fn init(&mut self) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: Result<IMMDeviceEnumerator, _> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL);
            if let Ok(en) = en {
                if let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eConsole) {
                    if let Ok(ep) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                        self.endpoint = Some(ep);
                    }
                }
            }
        }
    }

    pub fn get_volume_and_mute(&mut self) -> (f32, bool) {
        if self.endpoint.is_none() {
            self.init();
        }
        if let Some(ref ep) = self.endpoint {
            unsafe {
                let vol = ep
                    .GetMasterVolumeLevelScalar()
                    .unwrap_or(0.5)
                    .clamp(0.0, 1.0);
                let mute = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                return (vol, mute);
            }
        }
        (0.5, false)
    }

    pub fn set_volume(&mut self, scalar: f32) {
        if self.endpoint.is_none() {
            self.init();
        }
        if let Some(ref ep) = self.endpoint {
            unsafe {
                let _ = ep.SetMasterVolumeLevelScalar(scalar.clamp(0.0, 1.0), std::ptr::null());
            }
        }
    }

    pub fn set_mute(&mut self, mute: bool) {
        if self.endpoint.is_none() {
            self.init();
        }
        if let Some(ref ep) = self.endpoint {
            unsafe {
                let _ = ep.SetMute(mute, std::ptr::null());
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
}

impl ShellTaskbarController {
    pub fn new() -> Self {
        Self { hidden: false }
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn set_hidden(&mut self, hide: bool) {
        if self.hidden == hide {
            return;
        }
        self.hidden = hide;
        let cmd = if hide { SW_HIDE } else { SW_SHOW };
        unsafe {
            for cls in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
                let w = to_wide(cls);
                if let Ok(h) = FindWindowW(PCWSTR(w.as_ptr()), PCWSTR::null()) {
                    if !h.0.is_null() {
                        let _ = ShowWindow(h, cmd);
                    }
                }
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
    pub path: PathBuf,
}

pub struct AppIndexer {
    entries: Vec<AppEntry>,
}

impl AppIndexer {
    pub fn scan() -> Self {
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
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
        let mut scored: Vec<(usize, &AppEntry)> = self
            .entries
            .iter()
            .filter_map(|e| {
                let low = e.name.to_lowercase();
                if low.starts_with(&q) {
                    Some((0, e))
                } else if low.contains(&q) {
                    Some((1, e))
                } else {
                    None
                }
            })
            .collect();
        scored.sort_by_key(|(s, _)| *s);
        scored.into_iter().take(limit).map(|(_, e)| e).collect()
    }

    pub fn launch(path: &Path) {
        let _ = Command::new("cmd")
            .args(["/C", "start", "", &path.to_string_lossy()])
            .spawn();
    }
}

fn collect_shortcuts(
    dir: &Path,
    seen: &mut HashSet<String>,
    out: &mut Vec<AppEntry>,
    depth: usize,
) {
    if depth > 4 || out.len() >= 300 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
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
                if !low.contains("uninstall") && seen.insert(low) {
                    out.push(AppEntry {
                        name: stem.to_string(),
                        path: p,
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
        });
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.out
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
        let work = Self::compute_work_area(
            &mon,
            outer_gap_px,
            top_inset_px,
            bottom_inset_px,
            left_inset_px,
            right_inset_px,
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
    let app_win = (ex & WS_EX_APPWINDOW.0) != 0;
    let tool_win = (ex & WS_EX_TOOLWINDOW.0) != 0;
    if tool_win && !app_win {
        return false;
    }
    if !app_win && !GetWindow(hwnd, GW_OWNER).unwrap_or_default().0.is_null() {
        return false;
    }
    if is_cloaked(hwnd) || GetWindowTextLengthW(hwnd) <= 0 {
        return false;
    }
    if is_shell_class(&window_class(hwnd)) {
        return false;
    }
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    if (style & WS_THICKFRAME.0) == 0 {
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

fn try_get_visible_rect(hwnd: HWND) -> Option<(RECT, WorkRect)> {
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

unsafe fn is_cloaked(hwnd: HWND) -> bool {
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

unsafe fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 96];
    let n = GetClassNameW(hwnd, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

unsafe fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = GetWindowTextW(hwnd, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn is_shell_class(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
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
            | "DiyarDeskBlueLightOverlay"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
