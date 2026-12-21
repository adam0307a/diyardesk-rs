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

/// One orbit target from the engine's `moveIcons` event: the icon's centre in physical pixels
/// relative to the wallpaper's monitor, its index in the `icons` message sent for that monitor,
/// and its label when the engine knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrbitTarget {
    pub index: usize,
    pub x: i32,
    pub y: i32,
    pub name: Option<String>,
}

/// Parses `{"t":"moveIcons","icons":[{"index","x","y","name"?}]}`. `None` means "put the
/// icons back" (`"reset": true`, or no targets at all).
pub fn parse_move_icons(v: &serde_json::Value) -> Option<Vec<OrbitTarget>> {
    if v.get("reset").and_then(|x| x.as_bool()).unwrap_or(false) {
        return None;
    }
    let targets: Vec<OrbitTarget> = v
        .get("icons")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|it| {
                    Some(OrbitTarget {
                        index: it.get("index")?.as_u64()? as usize,
                        x: it.get("x")?.as_f64()?.round() as i32,
                        y: it.get("y")?.as_f64()?.round() as i32,
                        name: it
                            .get("name")
                            .and_then(|n| n.as_str())
                            .filter(|n| !n.is_empty())
                            .map(String::from),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if targets.is_empty() {
        None
    } else {
        Some(targets)
    }
}

/// Icons whose centre lies on the monitor, in order: exactly the list `build_icons_message`
/// sends for that monitor, so an engine index points into it.
pub fn icons_on_monitor(icons: &[IconRect], mon: (i32, i32, i32, i32)) -> Vec<usize> {
    let (l, t, r, b) = mon;
    icons
        .iter()
        .enumerate()
        .filter(|(_, ic)| {
            let cx = (ic.left + ic.right) / 2;
            let cy = (ic.top + ic.bottom) / 2;
            cx >= l && cx < r && cy >= t && cy < b
        })
        .map(|(i, _)| i)
        .collect()
}

/// Finds the home icon an orbit target refers to: by its index in the monitor's icon list
/// when the label agrees, otherwise by label alone (icons can be added or re-sorted).
pub fn resolve_orbit_icon(
    icons: &[IconRect],
    on_monitor: &[usize],
    target: &OrbitTarget,
) -> Option<usize> {
    let by_index = on_monitor.get(target.index).copied();
    match &target.name {
        None => by_index,
        Some(name) => by_index
            .filter(|&i| icons[i].name == *name)
            .or_else(|| icons.iter().position(|ic| ic.name == *name)),
    }
}

/// ListView item position that puts the icon's centre at `center` (screen pixels), clamped so
/// the whole icon stays on the monitor. `home` is the icon's bounds and `home_pos` its item
/// position when it was captured; `origin` is the ListView's screen origin.
pub fn orbit_item_position(
    center: (i32, i32),
    mon: (i32, i32, i32, i32),
    home: &IconRect,
    home_pos: (i32, i32),
    origin: (i32, i32),
) -> (i32, i32) {
    let (l, t, r, b) = mon;
    let half_w = (home.right - home.left).max(48) / 2;
    let half_h = (home.bottom - home.top).max(48) / 2;
    let cx = center.0.clamp(l + half_w, (r - half_w).max(l + half_w));
    let cy = center.1.clamp(t + half_h, (b - half_h).max(t + half_h));
    // Offset from the item position (its anchor) to the visual centre of the icon.
    let off_x = (home.left + home.right) / 2 - (home_pos.0 + origin.0);
    let off_y = (home.top + home.bottom) / 2 - (home_pos.1 + origin.1);
    (cx - origin.0 - off_x, cy - origin.1 - off_y)
}

#[cfg(windows)]
pub mod win_icons {
    use super::*;
    use std::collections::HashMap;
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
        EnumWindows, FindWindowExW, FindWindowW, GetWindowLongW, GetWindowRect,
        GetWindowThreadProcessId, IsWindowVisible, SendMessageTimeoutW, SendMessageW,
        SetWindowLongW, GWL_STYLE, SMTO_ABORTIFHUNG,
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
        let items = read_listview_items(lv)?;
        Some(items.into_iter().map(|it| it.screen).collect())
    }

    /// One desktop ListView item: its ListView index, label, item position (ListView client
    /// coordinates, as `LVM_SETITEMPOSITION32` takes it) and bounds in screen coordinates.
    #[derive(Clone, Debug)]
    struct ListViewItem {
        index: usize,
        pos: POINT,
        screen: IconRect,
    }

    /// Reads every visible desktop icon in ListView order. Items whose bounds cannot be read
    /// are skipped, so `index` (not the position in the result) is the ListView index.
    fn read_listview_items(lv: HWND) -> Option<Vec<ListViewItem>> {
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

                // Item position (top-left anchor used by LVM_SETITEMPOSITION32).
                let mut pos = POINT {
                    x: rc.left,
                    y: rc.top,
                };
                if SendMessageW(
                    lv,
                    LVM_GETITEMPOSITION,
                    WPARAM(i),
                    LPARAM(remote_rect as isize),
                )
                .0 != 0
                {
                    let mut p = POINT::default();
                    if ReadProcessMemory(
                        proc,
                        remote_rect as *const _,
                        &mut p as *mut _ as *mut _,
                        std::mem::size_of::<POINT>(),
                        None,
                    )
                    .is_ok()
                    {
                        pos = p;
                    }
                }

                // Item label for snapshot/orbital tracking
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

                out.push(ListViewItem {
                    index: i,
                    pos,
                    screen: IconRect {
                        name,
                        left: lv_rect.left + rc.left,
                        top: lv_rect.top + rc.top,
                        right: lv_rect.left + rc.right,
                        bottom: lv_rect.top + rc.bottom,
                    },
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
        // Labels let the engine keep each icon's state (e.g. its orbit) when icons move.
        let mut names: Vec<&str> = Vec::new();
        if vis {
            for ic in icons {
                if let Some((pl, pt)) = duplicate_from_primary {
                    rects.push([ic.left - pl, ic.top - pt, ic.right - pl, ic.bottom - pt]);
                    names.push(&ic.name);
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
                        names.push(&ic.name);
                    }
                }
            }
        }
        serde_json::json!({
            "t": "icons",
            "vis": vis,
            "r": rects,
            "n": names,
        })
        .to_string()
    }

    const LVM_GETEXTENDEDSTYLE: u32 = 0x1037;
    const LVM_SETEXTENDEDSTYLE: u32 = 0x1036;
    const LVS_EX_SNAPTOGRID: isize = 0x0008_0000;
    const LVS_AUTOARRANGE: i32 = 0x0100;
    /// Explorer can stall (restart, hang): never block the daemon loop on it for long.
    const LV_TIMEOUT_MS: u32 = 40;

    #[derive(Clone, Debug)]
    struct HomeIcon {
        index: usize,
        pos: POINT,
        rect: IconRect,
    }

    /// Moves desktop icons along the orbits the `solar-system` theme computes, and puts them
    /// back on theme switch, reset, icon changes and exit.
    ///
    /// While orbiting, "Align icons to grid" and "Auto arrange" are switched off (Explorer
    /// would otherwise snap every step back to the grid) and restored afterwards, and the
    /// daemon reports the icons' home rectangles to the engine ([`Self::frozen_icons`]) so it
    /// does not mistake its own moves for the user's.
    #[derive(Default)]
    pub struct OrbitalIconMover {
        homes: Vec<HomeIcon>,
        active: bool,
        snap_was_on: bool,
        auto_was_on: bool,
        last: HashMap<usize, POINT>,
    }

    impl OrbitalIconMover {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn is_active(&self) -> bool {
            self.active
        }

        /// `mon` is the wallpaper monitor (left, top, right, bottom) the targets are relative to.
        pub fn move_icons(&mut self, targets: &[OrbitTarget], mon: (i32, i32, i32, i32)) {
            let Some((_, lv)) = find_desktop_listview() else {
                return;
            };
            if !self.active && !self.begin(lv) {
                return;
            }
            let mut lv_rect = RECT::default();
            unsafe {
                if GetWindowRect(lv, &mut lv_rect).is_err() {
                    return;
                }
            }
            let origin = (lv_rect.left, lv_rect.top);
            let rects: Vec<IconRect> = self.homes.iter().map(|h| h.rect.clone()).collect();
            let on_mon = icons_on_monitor(&rects, mon);
            let mut moves: Vec<(usize, POINT)> = Vec::with_capacity(targets.len());
            for t in targets {
                let Some(hi) = resolve_orbit_icon(&rects, &on_mon, t) else {
                    continue;
                };
                let home = &self.homes[hi];
                let (x, y) = orbit_item_position(
                    (mon.0 + t.x, mon.1 + t.y),
                    mon,
                    &home.rect,
                    (home.pos.x, home.pos.y),
                    origin,
                );
                let pt = POINT { x, y };
                if self.last.get(&home.index) == Some(&pt) {
                    continue;
                }
                moves.push((home.index, pt));
            }
            if moves.is_empty() {
                return;
            }
            let done = write_positions(lv, &moves);
            for (idx, pt) in moves.into_iter().take(done) {
                self.last.insert(idx, pt);
            }
        }

        /// While orbiting: the icons' home rectangles in place of `live`, as long as the
        /// desktop still holds the same icons. When icons were added, removed or renamed (or
        /// hidden), the orbit is undone and `None` returned so the live layout is used.
        pub fn frozen_icons(&mut self, vis: bool, live: &[IconRect]) -> Option<Vec<IconRect>> {
            if !self.active {
                return None;
            }
            let same = vis
                && live.len() == self.homes.len()
                && live
                    .iter()
                    .zip(&self.homes)
                    .all(|(a, h)| a.name == h.rect.name);
            if same {
                Some(self.homes.iter().map(|h| h.rect.clone()).collect())
            } else {
                self.restore();
                None
            }
        }

        fn begin(&mut self, lv: HWND) -> bool {
            let Some(items) = read_listview_items(lv) else {
                return false;
            };
            if items.is_empty() {
                return false;
            }
            self.homes = items
                .into_iter()
                .map(|it| HomeIcon {
                    index: it.index,
                    pos: it.pos,
                    rect: it.screen,
                })
                .collect();
            self.last.clear();
            unsafe {
                let ex = SendMessageW(lv, LVM_GETEXTENDEDSTYLE, WPARAM(0), LPARAM(0)).0;
                self.snap_was_on = ex & LVS_EX_SNAPTOGRID != 0;
                if self.snap_was_on {
                    let _ = SendMessageW(
                        lv,
                        LVM_SETEXTENDEDSTYLE,
                        WPARAM(LVS_EX_SNAPTOGRID as usize),
                        LPARAM(0),
                    );
                }
                let style = GetWindowLongW(lv, GWL_STYLE);
                self.auto_was_on = style & LVS_AUTOARRANGE != 0;
                if self.auto_was_on {
                    SetWindowLongW(lv, GWL_STYLE, style & !LVS_AUTOARRANGE);
                }
            }
            self.active = true;
            log_write(&format!(
                "Orbital icons: captured {} home positions (grid snap {}, auto-arrange {})",
                self.homes.len(),
                self.snap_was_on,
                self.auto_was_on
            ));
            true
        }

        pub fn restore(&mut self) {
            if !self.active {
                return;
            }
            self.active = false;
            self.last.clear();
            let homes = std::mem::take(&mut self.homes);
            let Some((_, lv)) = find_desktop_listview() else {
                return;
            };
            let moves: Vec<(usize, POINT)> = homes.iter().map(|h| (h.index, h.pos)).collect();
            let _ = write_positions(lv, &moves);
            unsafe {
                if self.auto_was_on {
                    let style = GetWindowLongW(lv, GWL_STYLE);
                    SetWindowLongW(lv, GWL_STYLE, style | LVS_AUTOARRANGE);
                }
                if self.snap_was_on {
                    let _ = SendMessageW(
                        lv,
                        LVM_SETEXTENDEDSTYLE,
                        WPARAM(LVS_EX_SNAPTOGRID as usize),
                        LPARAM(LVS_EX_SNAPTOGRID),
                    );
                }
            }
            self.snap_was_on = false;
            self.auto_was_on = false;
            log_write("Desktop icon positions restored");
        }
    }

    /// Sets item positions in Explorer's desktop ListView. Returns how many were written
    /// before a failure (Explorer gone or hung).
    fn write_positions(lv: HWND, moves: &[(usize, POINT)]) -> usize {
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(lv, Some(&mut pid));
            let Ok(proc) = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_WRITE, false, pid) else {
                return 0;
            };
            let remote = VirtualAllocEx(
                proc,
                None,
                std::mem::size_of::<POINT>(),
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            let mut done = 0;
            if !remote.is_null() {
                for (idx, pt) in moves {
                    if WriteProcessMemory(
                        proc,
                        remote,
                        pt as *const _ as *const _,
                        std::mem::size_of::<POINT>(),
                        None,
                    )
                    .is_err()
                    {
                        break;
                    }
                    let sent = SendMessageTimeoutW(
                        lv,
                        LVM_SETITEMPOSITION32,
                        WPARAM(*idx),
                        LPARAM(remote as isize),
                        SMTO_ABORTIFHUNG,
                        LV_TIMEOUT_MS,
                        None,
                    );
                    if sent.0 == 0 {
                        break;
                    }
                    done += 1;
                }
                let _ = VirtualFreeEx(proc, remote, 0, MEM_RELEASE);
            }
            let _ = CloseHandle(proc);
            done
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
                saved_at: jiff::Zoned::now()
                    .strftime("%Y-%m-%dT%H:%M:%S%:z")
                    .to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn icon(name: &str, l: i32, t: i32, r: i32, b: i32) -> IconRect {
        IconRect {
            name: name.into(),
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    /// The engine's `moveIcons` event (solar_system::poll_move_icons_json) must be understood:
    /// the old `pos` / `restoreIcons` shape never matched it, so icons never moved.
    #[test]
    fn parses_engine_move_icons_and_reset() {
        let ev = json!({"t":"moveIcons","icons":[
            {"index":0,"x":412,"y":233,"name":"Claude"},
            {"index":2,"x":90.6,"y":10}
        ]});
        assert_eq!(
            parse_move_icons(&ev),
            Some(vec![
                OrbitTarget {
                    index: 0,
                    x: 412,
                    y: 233,
                    name: Some("Claude".into())
                },
                OrbitTarget {
                    index: 2,
                    x: 91,
                    y: 10,
                    name: None
                },
            ])
        );
        assert_eq!(
            parse_move_icons(&json!({"t":"moveIcons","reset":true,"icons":[]})),
            None
        );
        assert_eq!(parse_move_icons(&json!({"t":"moveIcons","icons":[]})), None);
    }

    #[test]
    fn resolves_targets_by_monitor_index_then_by_name() {
        // Icon 1 sits on a second monitor, so engine index 1 on the primary is icon 2.
        let icons = vec![
            icon("A", 10, 10, 86, 90),
            icon("B", 2000, 10, 2076, 90),
            icon("C", 10, 200, 86, 280),
        ];
        let on = icons_on_monitor(&icons, (0, 0, 1920, 1080));
        assert_eq!(on, vec![0, 2]);
        let t = |index, name: Option<&str>| OrbitTarget {
            index,
            x: 0,
            y: 0,
            name: name.map(String::from),
        };
        assert_eq!(resolve_orbit_icon(&icons, &on, &t(1, None)), Some(2));
        assert_eq!(resolve_orbit_icon(&icons, &on, &t(1, Some("C"))), Some(2));
        // Index and label disagree (icons re-sorted): the label wins.
        assert_eq!(resolve_orbit_icon(&icons, &on, &t(0, Some("C"))), Some(2));
        assert_eq!(resolve_orbit_icon(&icons, &on, &t(5, None)), None);
        assert_eq!(
            resolve_orbit_icon(&icons, &on, &t(0, Some("missing"))),
            None
        );
    }

    #[test]
    fn orbit_target_centre_becomes_item_position() {
        // Icon 76x80 at screen (110,40); its item position is (10,40) in a ListView whose
        // origin is (100,0), so the anchor-to-centre offset is (38,40).
        let home = icon("A", 110, 40, 186, 120);
        let pos = orbit_item_position((600, 400), (0, 0, 1920, 1080), &home, (10, 40), (100, 0));
        assert_eq!(pos, (600 - 100 - 38, 400 - 40));
        // Targets past the edge keep the whole icon on the monitor.
        let edge = orbit_item_position((-50, 5000), (0, 0, 1920, 1080), &home, (10, 40), (100, 0));
        assert_eq!(edge, (38 - 100 - 38, 1080 - 40 - 40));
    }
}
