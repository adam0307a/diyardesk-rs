use crate::profile::log_write;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconRect {
    pub name: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedIconPos {
    pub name: String,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct IconSnapshot {
    pub saved_at: String,
    pub screen_key: String,
    pub icons: Vec<SavedIconPos>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct IconSnapshotStore {
    #[serde(default)]
    pub snapshots: BTreeMap<String, IconSnapshot>,
}

impl IconSnapshotStore {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, text).map_err(|e| e.to_string())
    }
}

#[cfg(windows)]
pub mod win_icons {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{Interface, PCWSTR, PWSTR, VARIANT};
    use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT, RECT, WPARAM};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IServiceProvider, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
    use windows::Win32::System::Memory::{
        VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
    };
    use windows::Win32::UI::Controls::{
        LVIR_BOUNDS, LVITEMW, LVM_GETITEMCOUNT, LVM_GETITEMPOSITION, LVM_GETITEMRECT,
        LVM_GETITEMTEXTW, LVM_SETITEMPOSITION32,
    };
    use windows::Win32::UI::Shell::Common::STRRET;
    use windows::Win32::UI::Shell::{
        IFolderView, IShellBrowser, IShellFolder, IShellWindows, SID_STopLevelBrowser,
        ShellWindows, SHGDN_NORMAL, SVGIO_ALLVIEW, SWC_DESKTOP, SWFO_NEEDDISPATCH,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, FindWindowW, GetWindowRect, GetWindowThreadProcessId,
        IsWindowVisible, SendMessageW,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    /// Locates the desktop `SHELLDLL_DefView` and its child `SysListView32` handle.
    pub fn find_desktop_listview() -> Option<(HWND, HWND)> {
        unsafe {
            let progman = FindWindowW(PCWSTR(to_wide("Progman").as_ptr()), PCWSTR::null()).ok()?;
            let defview_cls = to_wide("SHELLDLL_DefView");
            let list_cls = to_wide("SysListView32");
            if let Ok(dv) = FindWindowExW(
                progman,
                HWND::default(),
                PCWSTR(defview_cls.as_ptr()),
                PCWSTR::null(),
            ) {
                if !dv.0.is_null() {
                    if let Ok(lv) = FindWindowExW(
                        dv,
                        HWND::default(),
                        PCWSTR(list_cls.as_ptr()),
                        PCWSTR::null(),
                    ) {
                        if !lv.0.is_null() {
                            return Some((dv, lv));
                        }
                    }
                }
            }
            // Fallback: scan WorkerW windows
            struct SearchCtx {
                dv: HWND,
                lv: HWND,
            }
            let mut ctx = SearchCtx {
                dv: HWND::default(),
                lv: HWND::default(),
            };
            unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = &mut *(lparam.0 as *mut SearchCtx);
                let defview_cls = to_wide("SHELLDLL_DefView");
                let list_cls = to_wide("SysListView32");
                if let Ok(dv) = FindWindowExW(
                    hwnd,
                    HWND::default(),
                    PCWSTR(defview_cls.as_ptr()),
                    PCWSTR::null(),
                ) {
                    if !dv.0.is_null() {
                        if let Ok(lv) = FindWindowExW(
                            dv,
                            HWND::default(),
                            PCWSTR(list_cls.as_ptr()),
                            PCWSTR::null(),
                        ) {
                            if !lv.0.is_null() {
                                ctx.dv = dv;
                                ctx.lv = lv;
                                return BOOL(0);
                            }
                        }
                    }
                }
                BOOL(1)
            }
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
            if !ctx.lv.0.is_null() {
                Some((ctx.dv, ctx.lv))
            } else {
                None
            }
        }
    }

    pub fn is_desktop_icons_visible() -> bool {
        unsafe {
            let Some((_, lv)) = find_desktop_listview() else {
                return false;
            };
            IsWindowVisible(lv).as_bool()
        }
    }

    /// Reads desktop icon bounding rectangles in screen physical pixels.
    /// Uses `SysListView32` (`LVM_GETITEMRECT` + `LVM_GETITEMTEXTW`) and falls back to COM `IFolderView`.
    pub fn read_desktop_icons() -> (bool, Vec<IconRect>) {
        let Some((_, lv)) = find_desktop_listview() else {
            return (false, Vec::new());
        };
        let visible = unsafe { IsWindowVisible(lv).as_bool() };
        if !visible {
            return (false, Vec::new());
        }
        if let Some(items) = read_icons_via_listview(lv) {
            return (true, items);
        }
        if let Some(items) = read_icons_via_com(lv) {
            return (true, items);
        }
        (true, Vec::new())
    }

    fn read_icons_via_listview(lv: HWND) -> Option<Vec<IconRect>> {
        unsafe {
            let count = SendMessageW(lv, LVM_GETITEMCOUNT, WPARAM(0), LPARAM(0)).0 as usize;
            if count == 0 {
                return Some(Vec::new());
            }
            let cap = count.min(256);
            let mut lv_rect = RECT::default();
            if GetWindowRect(lv, &mut lv_rect).is_err() {
                return None;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(lv, Some(&mut pid));
            if pid == 0 {
                return None;
            }
            let proc = OpenProcess(
                PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE,
                false,
                pid,
            )
            .ok()?;

            let buf_bytes = std::mem::size_of::<RECT>() + std::mem::size_of::<LVITEMW>() + 520 * 2;
            let remote = VirtualAllocEx(
                proc,
                None,
                buf_bytes,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            if remote.is_null() {
                let _ = CloseHandle(proc);
                return None;
            }

            let remote_rect = remote as usize;
            let remote_lvi = remote_rect + std::mem::size_of::<RECT>();
            let remote_text = remote_lvi + std::mem::size_of::<LVITEMW>();

            let mut out = Vec::with_capacity(cap);
            let mut text_buf = [0u16; 260];

            for i in 0..cap {
                let mut rc = RECT {
                    left: LVIR_BOUNDS as i32,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if WriteProcessMemory(
                    proc,
                    remote_rect as *const _,
                    &rc as *const _ as *const _,
                    std::mem::size_of::<RECT>(),
                    None,
                )
                .is_err()
                {
                    break;
                }
                let ok =
                    SendMessageW(lv, LVM_GETITEMRECT, WPARAM(i), LPARAM(remote_rect as isize)).0;
                if ok == 0 {
                    continue;
                }
                if ReadProcessMemory(
                    proc,
                    remote_rect as *const _,
                    &mut rc as *mut _ as *mut _,
                    std::mem::size_of::<RECT>(),
                    None,
                )
                .is_err()
                {
                    continue;
                }
                if rc.right <= rc.left || rc.bottom <= rc.top {
                    continue;
                }

                // Read item name for snapshot/orbital tracking
                let lvi = LVITEMW {
                    iSubItem: 0,
                    cchTextMax: 259,
                    pszText: PWSTR(remote_text as *mut u16),
                    ..Default::default()
                };
                let mut name = String::new();
                if WriteProcessMemory(
                    proc,
                    remote_lvi as *const _,
                    &lvi as *const _ as *const _,
                    std::mem::size_of::<LVITEMW>(),
                    None,
                )
                .is_ok()
                {
                    let len = SendMessageW(
                        lv,
                        LVM_GETITEMTEXTW,
                        WPARAM(i),
                        LPARAM(remote_lvi as isize),
                    )
                    .0 as usize;
                    if len > 0 {
                        let read_u16 = len.min(259);
                        if ReadProcessMemory(
                            proc,
                            remote_text as *const _,
                            text_buf.as_mut_ptr() as *mut _,
                            read_u16 * 2,
                            None,
                        )
                        .is_ok()
                        {
                            let end = text_buf[..read_u16]
                                .iter()
                                .position(|&c| c == 0)
                                .unwrap_or(read_u16);
                            name = String::from_utf16_lossy(&text_buf[..end]);
                        }
                    }
                }

                out.push(IconRect {
                    name,
                    left: lv_rect.left + rc.left,
                    top: lv_rect.top + rc.top,
                    right: lv_rect.left + rc.right,
                    bottom: lv_rect.top + rc.bottom,
                });
            }

            let _ = VirtualFreeEx(proc, remote, 0, MEM_RELEASE);
            let _ = CloseHandle(proc);
            Some(out)
        }
    }

    fn read_icons_via_com(lv: HWND) -> Option<Vec<IconRect>> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let res = (|| -> Option<Vec<IconRect>> {
                let mut lv_rect = RECT::default();
                GetWindowRect(lv, &mut lv_rect).ok()?;
                let sw: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
                let mut hwnd_out: i32 = 0;
                let empty = VARIANT::default();
                let disp = sw
                    .FindWindowSW(
                        &empty,
                        &empty,
                        SWC_DESKTOP,
                        &mut hwnd_out,
                        SWFO_NEEDDISPATCH,
                    )
                    .ok()?;
                let sp: IServiceProvider = disp.cast().ok()?;
                let browser: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser).ok()?;
                let view = browser.QueryActiveShellView().ok()?;
                let fv: IFolderView = view.cast().ok()?;
                let folder: IShellFolder = fv.GetFolder().ok()?;
                let count = fv.ItemCount(SVGIO_ALLVIEW).ok()?.clamp(0, 256);
                let mut out = Vec::with_capacity(count as usize);
                for idx in 0..count {
                    let Ok(pidl) = fv.Item(idx) else { continue };
                    if pidl.is_null() {
                        continue;
                    }
                    let Ok(pt) = fv.GetItemPosition(pidl) else {
                        windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const _));
                        continue;
                    };
                    let mut name = String::new();
                    let mut strret = STRRET::default();
                    if folder
                        .GetDisplayNameOf(pidl, SHGDN_NORMAL, &mut strret)
                        .is_ok()
                    {
                        name = strret_to_string(&strret);
                    }
                    windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const _));
                    out.push(IconRect {
                        name,
                        left: lv_rect.left + pt.x,
                        top: lv_rect.top + pt.y,
                        right: lv_rect.left + pt.x + 76,
                        bottom: lv_rect.top + pt.y + 84,
                    });
                }
                Some(out)
            })();
            CoUninitialize();
            res
        }
    }

    unsafe fn strret_to_string(sr: &STRRET) -> String {
        if sr.uType == 0 && !sr.Anonymous.pOleStr.0.is_null() {
            let s = sr.Anonymous.pOleStr.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(sr.Anonymous.pOleStr.0 as *const _));
            return s;
        }
        String::new()
    }

    /// Builds the `icons` protocol JSON for a given monitor viewport rectangle.
    pub fn build_icons_message(
        vis: bool,
        icons: &[IconRect],
        mon_left: i32,
        mon_top: i32,
        mon_right: i32,
        mon_bottom: i32,
        duplicate_from_primary: Option<(i32, i32)>,
    ) -> String {
        let mut rects: Vec<[i32; 4]> = Vec::new();
        if vis {
            for ic in icons {
                if let Some((pl, pt)) = duplicate_from_primary {
                    rects.push([ic.left - pl, ic.top - pt, ic.right - pl, ic.bottom - pt]);
                } else {
                    let cx = (ic.left + ic.right) / 2;
                    let cy = (ic.top + ic.bottom) / 2;
                    if cx >= mon_left && cx < mon_right && cy >= mon_top && cy < mon_bottom {
                        rects.push([
                            ic.left - mon_left,
                            ic.top - mon_top,
                            ic.right - mon_left,
                            ic.bottom - mon_top,
                        ]);
                    }
                }
            }
        }
        serde_json::json!({
            "t": "icons",
            "vis": vis,
            "r": rects,
        })
        .to_string()
    }

    /// Tracks original icon positions when an orbital theme (e.g. `solar-system`) moves icons,
    /// and cleanly restores them on theme switch / reset / exit.
    pub struct OrbitalIconMover {
        homes: Vec<(usize, POINT)>,
        active: bool,
    }

    impl OrbitalIconMover {
        pub fn new() -> Self {
            Self {
                homes: Vec::new(),
                active: false,
            }
        }

        pub fn move_icons(&mut self, targets: &[(usize, i32, i32)]) {
            let Some((_, lv)) = find_desktop_listview() else {
                return;
            };
            unsafe {
                if !self.active {
                    self.capture_homes(lv);
                    self.active = true;
                }
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(lv, Some(&mut pid));
                let Ok(proc) = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_WRITE, false, pid)
                else {
                    return;
                };
                let remote = VirtualAllocEx(
                    proc,
                    None,
                    std::mem::size_of::<POINT>(),
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_READWRITE,
                );
                if !remote.is_null() {
                    for &(idx, x, y) in targets {
                        let pt = POINT { x, y };
                        if WriteProcessMemory(
                            proc,
                            remote,
                            &pt as *const _ as *const _,
                            std::mem::size_of::<POINT>(),
                            None,
                        )
                        .is_ok()
                        {
                            let _ = SendMessageW(
                                lv,
                                LVM_SETITEMPOSITION32,
                                WPARAM(idx),
                                LPARAM(remote as isize),
                            );
                        }
                    }
                    let _ = VirtualFreeEx(proc, remote, 0, MEM_RELEASE);
                }
                let _ = CloseHandle(proc);
            }
        }

        unsafe fn capture_homes(&mut self, lv: HWND) {
            self.homes.clear();
            let count =
                (SendMessageW(lv, LVM_GETITEMCOUNT, WPARAM(0), LPARAM(0)).0 as usize).min(256);
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(lv, Some(&mut pid));
            if pid == 0 {
                return;
            }
            let Ok(proc) = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ, false, pid) else {
                return;
            };
            let remote = VirtualAllocEx(
                proc,
                None,
                std::mem::size_of::<POINT>(),
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            if !remote.is_null() {
                for i in 0..count {
                    if SendMessageW(lv, LVM_GETITEMPOSITION, WPARAM(i), LPARAM(remote as isize)).0
                        != 0
                    {
                        let mut pt = POINT::default();
                        if ReadProcessMemory(
                            proc,
                            remote,
                            &mut pt as *mut _ as *mut _,
                            std::mem::size_of::<POINT>(),
                            None,
                        )
                        .is_ok()
                        {
                            self.homes.push((i, pt));
                        }
                    }
                }
                let _ = VirtualFreeEx(proc, remote, 0, MEM_RELEASE);
            }
            let _ = CloseHandle(proc);
        }

        pub fn restore(&mut self) {
            if !self.active {
                return;
            }
            self.active = false;
            let Some((_, lv)) = find_desktop_listview() else {
                self.homes.clear();
                return;
            };
            unsafe {
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(lv, Some(&mut pid));
                if let Ok(proc) = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_WRITE, false, pid) {
                    let remote = VirtualAllocEx(
                        proc,
                        None,
                        std::mem::size_of::<POINT>(),
                        MEM_COMMIT | MEM_RESERVE,
                        PAGE_READWRITE,
                    );
                    if !remote.is_null() {
                        for &(idx, pt) in &self.homes {
                            if WriteProcessMemory(
                                proc,
                                remote,
                                &pt as *const _ as *const _,
                                std::mem::size_of::<POINT>(),
                                None,
                            )
                            .is_ok()
                            {
                                let _ = SendMessageW(
                                    lv,
                                    LVM_SETITEMPOSITION32,
                                    WPARAM(idx),
                                    LPARAM(remote as isize),
                                );
                            }
                        }
                        let _ = VirtualFreeEx(proc, remote, 0, MEM_RELEASE);
                    }
                    let _ = CloseHandle(proc);
                }
            }
            self.homes.clear();
            log_write("Desktop icon positions restored");
        }
    }

    impl Default for OrbitalIconMover {
        fn default() -> Self {
            Self::new()
        }
    }

    pub fn save_icon_snapshot(store_path: &Path, screen_key: &str) -> Result<usize, String> {
        let (_, icons) = read_desktop_icons();
        let saved: Vec<SavedIconPos> = icons
            .into_iter()
            .filter(|i| !i.name.is_empty())
            .map(|i| SavedIconPos {
                name: i.name,
                x: i.left,
                y: i.top,
            })
            .collect();
        let count = saved.len();
        let mut store = IconSnapshotStore::load(store_path);
        store.snapshots.insert(
            screen_key.to_string(),
            IconSnapshot {
                saved_at: chrono::Local::now().to_rfc3339(),
                screen_key: screen_key.to_string(),
                icons: saved,
            },
        );
        store.save(store_path)?;
        Ok(count)
    }

    pub fn restore_icon_snapshot(store_path: &Path, screen_key: &str) -> Result<usize, String> {
        let store = IconSnapshotStore::load(store_path);
        let snap = store
            .snapshots
            .get(screen_key)
            .ok_or_else(|| "No snapshot for current screen resolution".to_string())?;
        let Some((_, lv)) = find_desktop_listview() else {
            return Err("Desktop ListView not found".into());
        };
        let (_, current) = read_desktop_icons();
        let mut restored = 0usize;
        unsafe {
            let mut lv_rect = RECT::default();
            let _ = GetWindowRect(lv, &mut lv_rect);
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(lv, Some(&mut pid));
            let proc = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_WRITE, false, pid)
                .map_err(|e| e.to_string())?;
            let remote = VirtualAllocEx(
                proc,
                None,
                std::mem::size_of::<POINT>(),
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            if !remote.is_null() {
                for (idx, cur) in current.iter().enumerate() {
                    if let Some(target) = snap
                        .icons
                        .iter()
                        .find(|s| s.name.eq_ignore_ascii_case(&cur.name))
                    {
                        let pt = POINT {
                            x: target.x - lv_rect.left,
                            y: target.y - lv_rect.top,
                        };
                        if WriteProcessMemory(
                            proc,
                            remote,
                            &pt as *const _ as *const _,
                            std::mem::size_of::<POINT>(),
                            None,
                        )
                        .is_ok()
                        {
                            let _ = SendMessageW(
                                lv,
                                LVM_SETITEMPOSITION32,
                                WPARAM(idx),
                                LPARAM(remote as isize),
                            );
                            restored += 1;
                        }
                    }
                }
                let _ = VirtualFreeEx(proc, remote, 0, MEM_RELEASE);
            }
            let _ = CloseHandle(proc);
        }
        Ok(restored)
    }
}
