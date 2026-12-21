//! Out-of-process sandbox host for user-approved `opengl-rust` (`cdylib`) theme plugins.
//!
//! Architecture:
//! - Main `DiyarDesk.exe` never calls `LoadLibraryW` on plugin binaries (enforced by
//!   `IN_PROCESS_PLUGINS_ALLOWED = false` by default on Windows in `diyardesk-gl`).
//! - When an `opengl-rust` theme is selected, the parent spawns `DiyarDesk.exe --plugin-host <pipe> <shm>`
//!   under a **restricted Low-integrity token** (`CreateRestrictedToken` with `DISABLE_MAX_PRIVILEGE`,
//!   admin/power-user SIDs disabled, and `S-1-16-4096` mandatory integrity level) created `CREATE_SUSPENDED`,
//!   assigns it to a restricted Windows Job Object (`KILL_ON_JOB_CLOSE`, single process, 512 MiB cap,
//!   25% CPU hard cap, UI restrictions, die-on-unhandled-exception) *before* resuming the main thread,
//!   and only then sends the `init` command.
//! - The child creates a hidden Win32 window + offscreen WGL 3.3 Core FBO (`StandalonePluginSession`),
//!   renders frames at 30 fps (15 fps in Eco/Low mode, 0 fps when paused), and publishes RGBA8 pixels
//!   into a double-buffered `CreateFileMappingW` shared-memory region protected by a current-user-only
//!   DACL with a Low Mandatory Integrity label (`NW;LW`).
//! - If the plugin crashes or exceeds Job Object limits, the parent stays alive and shows the fallback shader.

use crate::ipc::OwnedSecurityDescriptor;
use crate::profile::log_write;
use diyardesk_gl::{checked_surface_rgba_len, validate_surface_dimensions, PluginFrameSlot};
use rand::RngCore;
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GENERIC_READ,
    GENERIC_WRITE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows::Win32::Security::{
    CreateRestrictedToken, EqualSid, GetTokenInformation, SetTokenInformation, TokenGroups,
    TokenIntegrityLevel, DISABLE_MAX_PRIVILEGE, PSID, SECURITY_ATTRIBUTES, SID_AND_ATTRIBUTES,
    TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_GROUPS,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicUIRestrictions,
    JobObjectCpuRateControlInformation, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
    JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
    JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
    JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PeekNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateProcessAsUserW, GetCurrentProcess, OpenProcessToken, ResumeThread,
    TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, PROCESS_INFORMATION,
    STARTUPINFOW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    SetWindowPos, TranslateMessage, CS_OWNDC, HWND_BOTTOM, MSG, PM_REMOVE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, WNDCLASSW, WS_POPUP,
};

const MAX_PLUGIN_WIDTH: u32 = 4096;
const MAX_PLUGIN_HEIGHT: u32 = 2160;
const MAX_PLUGIN_PIXELS: u64 = 3840 * 2160;
const MIN_PLUGIN_DIM: u32 = 64;
const PLUGIN_JOB_MEMORY_LIMIT: usize = 512 * 1024 * 1024;
const PLUGIN_JOB_CPU_RATE: u32 = 2500; // 25% hard cap (units of 1/100th of 1%).
const MAX_CONTROL_MSG_BYTES: usize = 64 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const PLUGIN_SHM_MAGIC: u32 = 0x4444_5048; // "DDPH"
const PLUGIN_SHM_VERSION: u32 = 1;
const SHM_HEADER_BYTES: usize = 64;
const FRAME_INTERVAL_NORMAL: Duration = Duration::from_millis(33); // ~30 fps
const FRAME_INTERVAL_LOW: Duration = Duration::from_millis(66); // ~15 fps

#[repr(C)]
struct ShmHeader {
    magic: u32,
    version: u32,
    capacity_per_buf: u64,
    seq: AtomicU64,
    width: AtomicU32,
    height: AtomicU32,
    active_buf: AtomicU32,
    _pad: u32,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn random_token_hex() -> String {
    let mut b = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut b);
    let mut out = String::with_capacity(16);
    for byte in b {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Validates and aspect-preservingly downscales requested plugin dimensions so shared memory
/// and GPU readback stay strictly bounded (<= 4096x2160, <= 3840*2160 pixels).
pub fn clamp_plugin_size(width: i32, height: i32) -> Result<(u32, u32), String> {
    let (w, h) = validate_surface_dimensions(width, height)?;
    let mut scale = 1.0f64;
    if w > MAX_PLUGIN_WIDTH {
        scale = scale.min(MAX_PLUGIN_WIDTH as f64 / w as f64);
    }
    if h > MAX_PLUGIN_HEIGHT {
        scale = scale.min(MAX_PLUGIN_HEIGHT as f64 / h as f64);
    }
    let pixels = (w as u64).saturating_mul(h as u64);
    if pixels > MAX_PLUGIN_PIXELS {
        scale = scale.min((MAX_PLUGIN_PIXELS as f64 / pixels as f64).sqrt());
    }
    let mut out_w = ((w as f64 * scale).floor() as u32).clamp(MIN_PLUGIN_DIM, MAX_PLUGIN_WIDTH);
    let mut out_h = ((h as f64 * scale).floor() as u32).clamp(MIN_PLUGIN_DIM, MAX_PLUGIN_HEIGHT);
    while (out_w as u64).saturating_mul(out_h as u64) > MAX_PLUGIN_PIXELS && out_w > MIN_PLUGIN_DIM
    {
        out_w -= 1;
    }
    while (out_w as u64).saturating_mul(out_h as u64) > MAX_PLUGIN_PIXELS && out_h > MIN_PLUGIN_DIM
    {
        out_h -= 1;
    }
    Ok((out_w, out_h))
}

/// Only forward scene/data messages to isolated plugins; never leak internal `hostCaps`/`hwnd`.
pub fn is_allowed_plugin_message(json: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(json) else {
        return false;
    };
    let Some(t) = v.get("t").and_then(|x| x.as_str()) else {
        return false;
    };
    matches!(
        t,
        "settings" | "icons" | "lowMode" | "pause" | "environment" | "audioLevel" | "audio"
    )
}

struct OwnedHandle(HANDLE);

unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
            self.0 = HANDLE::default();
        }
    }
}

const SE_GROUP_INTEGRITY_FLAG: u32 = 0x0000_0020;
const LOW_INTEGRITY_SID: &str = "S-1-16-4096";
const DISABLE_GROUP_SIDS: &[&str] = &[
    "S-1-5-32-544", // BUILTIN\Administrators
    "S-1-5-32-547", // BUILTIN\Power Users
];

struct OwnedLocalSid(PSID);

impl OwnedLocalSid {
    fn from_str(sddl_sid: &str) -> Result<Self, String> {
        let wide = to_wide(sddl_sid);
        let mut sid = PSID::default();
        unsafe {
            ConvertStringSidToSidW(PCWSTR(wide.as_ptr()), &mut sid)
                .map_err(|e| format!("ConvertStringSidToSidW({sddl_sid}) failed: {e}"))?;
        }
        if sid.0.is_null() {
            return Err(format!("ConvertStringSidToSidW({sddl_sid}) returned null"));
        }
        Ok(Self(sid))
    }

    fn raw(&self) -> PSID {
        self.0
    }
}

impl Drop for OwnedLocalSid {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = LocalFree(HLOCAL(self.0 .0));
            }
            self.0 = PSID::default();
        }
    }
}

/// Builds a restricted primary token derived from the current process token:
/// - `DISABLE_MAX_PRIVILEGE` strips all privileges except `SeChangeNotifyPrivilege`
/// - Disables `BUILTIN\Administrators` and `BUILTIN\Power Users` if present
/// - Lowers `TokenIntegrityLevel` to Low Mandatory Level (`S-1-16-4096`)
fn create_restricted_low_token() -> Result<OwnedHandle, String> {
    unsafe {
        let mut raw_proc_tok = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY,
            &mut raw_proc_tok,
        )
        .map_err(|e| format!("OpenProcessToken(plugin host) failed: {e}"))?;
        let proc_tok = OwnedHandle(raw_proc_tok);

        // Identify privileged groups actually present in the caller token to mark deny-only.
        let mut needed = 0u32;
        let _ = GetTokenInformation(proc_tok.0, TokenGroups, None, 0, &mut needed);
        let mut groups_buf = vec![0u8; needed as usize];
        let mut disable_sids_owned: Vec<OwnedLocalSid> = Vec::new();
        for s in DISABLE_GROUP_SIDS {
            if let Ok(sid) = OwnedLocalSid::from_str(s) {
                disable_sids_owned.push(sid);
            }
        }
        let mut sids_to_disable: Vec<SID_AND_ATTRIBUTES> = Vec::new();
        if needed > 0
            && GetTokenInformation(
                proc_tok.0,
                TokenGroups,
                Some(groups_buf.as_mut_ptr() as *mut _),
                needed,
                &mut needed,
            )
            .is_ok()
        {
            let tg = &*(groups_buf.as_ptr() as *const TOKEN_GROUPS);
            let slice = std::slice::from_raw_parts(tg.Groups.as_ptr(), tg.GroupCount as usize);
            for target in &disable_sids_owned {
                if slice.iter().any(|g| EqualSid(g.Sid, target.raw()).is_ok()) {
                    sids_to_disable.push(SID_AND_ATTRIBUTES {
                        Sid: target.raw(),
                        Attributes: 0,
                    });
                }
            }
        }

        let mut raw_restricted = HANDLE::default();
        let disable_arg = if sids_to_disable.is_empty() {
            None
        } else {
            Some(sids_to_disable.as_slice())
        };
        CreateRestrictedToken(
            proc_tok.0,
            DISABLE_MAX_PRIVILEGE,
            disable_arg,
            None,
            None,
            &mut raw_restricted,
        )
        .map_err(|e| format!("CreateRestrictedToken failed: {e}"))?;
        let restricted = OwnedHandle(raw_restricted);

        let low_sid = OwnedLocalSid::from_str(LOW_INTEGRITY_SID)?;
        let tml = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: low_sid.raw(),
                Attributes: SE_GROUP_INTEGRITY_FLAG,
            },
        };
        SetTokenInformation(
            restricted.0,
            TokenIntegrityLevel,
            &tml as *const _ as *const _,
            std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32,
        )
        .map_err(|e| format!("SetTokenInformation(Low integrity) failed: {e}"))?;

        Ok(restricted)
    }
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
            out.push('"');
            backslashes = 0;
        } else {
            out.extend(std::iter::repeat_n('\\', backslashes));
            backslashes = 0;
            out.push(ch);
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

fn spawn_restricted_plugin_host(
    exe: &Path,
    pipe_name: &str,
    shm_name: &str,
    job: &PluginJob,
) -> Result<OwnedHandle, String> {
    let token = create_restricted_low_token()?;
    let exe_str = exe.to_string_lossy();
    let app_w = to_wide(&exe_str);
    let cmdline = format!(
        "{} --plugin-host {} {}",
        quote_win_arg(&exe_str),
        quote_win_arg(pipe_name),
        quote_win_arg(shm_name)
    );
    let mut cmd_w = to_wide(&cmdline);
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    let flags = CREATE_NO_WINDOW | CREATE_SUSPENDED;
    // Pin CWD to System32 so DLL resolution never probes the plugin directory.
    let cwd_w = to_wide(r"C:\Windows\System32");
    unsafe {
        CreateProcessAsUserW(
            token.0,
            PCWSTR(app_w.as_ptr()),
            PWSTR(cmd_w.as_mut_ptr()),
            None,
            None,
            false,
            flags,
            None,
            PCWSTR(cwd_w.as_ptr()),
            &si,
            &mut pi,
        )
        .map_err(|e| format!("CreateProcessAsUserW(restricted --plugin-host) failed: {e}"))?;
    }
    let proc_handle = OwnedHandle(pi.hProcess);
    let thread_handle = OwnedHandle(pi.hThread);

    // Attach Job Object BEFORE resuming the main thread so zero CRT/DLL code runs outside limits.
    if let Err(e) = job.assign_process(proc_handle.0) {
        unsafe {
            let _ = TerminateProcess(proc_handle.0, 1);
            let _ = WaitForSingleObject(proc_handle.0, 2000);
        }
        return Err(e);
    }

    let resume_rc = unsafe { ResumeThread(thread_handle.0) };
    if resume_rc == u32::MAX {
        unsafe {
            let _ = TerminateProcess(proc_handle.0, 1);
            let _ = WaitForSingleObject(proc_handle.0, 2000);
        }
        return Err("ResumeThread(plugin host) failed".into());
    }
    Ok(proc_handle)
}

struct SharedFrameMapping {
    _handle: OwnedHandle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    total_bytes: usize,
    cap_per_buf: usize,
}

unsafe impl Send for SharedFrameMapping {}
unsafe impl Sync for SharedFrameMapping {}

impl SharedFrameMapping {
    fn create_named(name: &str, cap_per_buf: usize) -> Result<Self, String> {
        let total_bytes = cap_per_buf
            .checked_mul(2)
            .and_then(|b| b.checked_add(SHM_HEADER_BYTES))
            .ok_or_else(|| "shared memory size overflow".to_string())?;
        let sd = OwnedSecurityDescriptor::current_user_low_integrity()?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.sd().0,
            bInheritHandle: false.into(),
        };
        let wname = to_wide(name);
        let size_hi = ((total_bytes as u64) >> 32) as u32;
        let size_lo = (total_bytes as u64 & 0xFFFF_FFFF) as u32;
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(&sa),
                PAGE_READWRITE,
                size_hi,
                size_lo,
                PCWSTR(wname.as_ptr()),
            )
            .map_err(|e| format!("CreateFileMappingW failed: {e}"))?
        };
        if handle.is_invalid() || handle.0.is_null() {
            return Err("CreateFileMappingW returned null handle".into());
        }
        let owned = OwnedHandle(handle);
        let view = unsafe { MapViewOfFile(owned.0, FILE_MAP_ALL_ACCESS, 0, 0, total_bytes) };
        if view.Value.is_null() {
            return Err("MapViewOfFile failed".into());
        }
        let shm = Self {
            _handle: owned,
            view,
            total_bytes,
            cap_per_buf,
        };
        shm.init_header();
        Ok(shm)
    }

    fn open_named(name: &str) -> Result<Self, String> {
        let wname = to_wide(name);
        let handle = unsafe {
            OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(wname.as_ptr()))
                .map_err(|e| format!("OpenFileMappingW failed: {e}"))?
        };
        if handle.is_invalid() || handle.0.is_null() {
            return Err("OpenFileMappingW returned null handle".into());
        }
        let owned = OwnedHandle(handle);
        let hdr_view =
            unsafe { MapViewOfFile(owned.0, FILE_MAP_ALL_ACCESS, 0, 0, SHM_HEADER_BYTES) };
        if hdr_view.Value.is_null() {
            return Err("MapViewOfFile(header) failed".into());
        }
        let (magic, version, cap_per_buf) = unsafe {
            let hdr = &*(hdr_view.Value as *const ShmHeader);
            (hdr.magic, hdr.version, hdr.capacity_per_buf as usize)
        };
        unsafe {
            let _ = UnmapViewOfFile(hdr_view);
        }
        if magic != PLUGIN_SHM_MAGIC || version != PLUGIN_SHM_VERSION {
            return Err("Invalid plugin shared memory header".into());
        }
        let max_buf = (MAX_PLUGIN_PIXELS as usize).saturating_mul(4);
        if cap_per_buf == 0 || cap_per_buf > max_buf {
            return Err(format!(
                "Invalid plugin shared memory capacity: {cap_per_buf}"
            ));
        }
        let total_bytes = cap_per_buf
            .checked_mul(2)
            .and_then(|b| b.checked_add(SHM_HEADER_BYTES))
            .ok_or_else(|| "shared memory size overflow".to_string())?;
        let view = unsafe { MapViewOfFile(owned.0, FILE_MAP_ALL_ACCESS, 0, 0, total_bytes) };
        if view.Value.is_null() {
            return Err("MapViewOfFile(full) failed".into());
        }
        Ok(Self {
            _handle: owned,
            view,
            total_bytes,
            cap_per_buf,
        })
    }

    fn init_header(&self) {
        unsafe {
            let hdr = self.view.Value as *mut ShmHeader;
            std::ptr::write_bytes(self.view.Value as *mut u8, 0, SHM_HEADER_BYTES);
            (*hdr).magic = PLUGIN_SHM_MAGIC;
            (*hdr).version = PLUGIN_SHM_VERSION;
            (*hdr).capacity_per_buf = self.cap_per_buf as u64;
            (*hdr).seq.store(0, Ordering::Release);
            (*hdr).width.store(0, Ordering::Release);
            (*hdr).height.store(0, Ordering::Release);
            (*hdr).active_buf.store(0, Ordering::Release);
        }
    }

    fn write_frame(&self, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        let need = checked_surface_rgba_len(width, height)
            .ok_or_else(|| format!("invalid plugin frame size: {width}x{height}"))?;
        if need > self.cap_per_buf || rgba.len() < need {
            return Err("plugin frame exceeds shared memory capacity".into());
        }
        unsafe {
            let hdr = &*(self.view.Value as *const ShmHeader);
            let next_buf = 1 - (hdr.active_buf.load(Ordering::Relaxed) & 1);
            let base = self.view.Value as *mut u8;
            let off = SHM_HEADER_BYTES + (next_buf as usize) * self.cap_per_buf;
            debug_assert!(off + need <= self.total_bytes);
            std::ptr::copy_nonoverlapping(rgba.as_ptr(), base.add(off), need);
            hdr.width.store(width, Ordering::Release);
            hdr.height.store(height, Ordering::Release);
            hdr.active_buf.store(next_buf, Ordering::Release);
            let next_seq = hdr.seq.load(Ordering::Relaxed).saturating_add(1).max(1);
            hdr.seq.store(next_seq, Ordering::Release);
        }
        Ok(())
    }

    fn read_frame_if_newer(&self, last_seq: u64, scratch: &mut Vec<u8>) -> Option<(u64, u32, u32)> {
        unsafe {
            let hdr = &*(self.view.Value as *const ShmHeader);
            if hdr.magic != PLUGIN_SHM_MAGIC || hdr.version != PLUGIN_SHM_VERSION {
                return None;
            }
            let seq1 = hdr.seq.load(Ordering::Acquire);
            if seq1 == 0 || seq1 == last_seq {
                return None;
            }
            let buf_idx = hdr.active_buf.load(Ordering::Acquire) & 1;
            let w = hdr.width.load(Ordering::Acquire);
            let h = hdr.height.load(Ordering::Acquire);
            let need = checked_surface_rgba_len(w, h)?;
            if need > self.cap_per_buf || w > MAX_PLUGIN_WIDTH || h > MAX_PLUGIN_HEIGHT {
                return None;
            }
            let off = SHM_HEADER_BYTES + (buf_idx as usize) * self.cap_per_buf;
            if off + need > self.total_bytes {
                return None;
            }
            scratch.resize(need, 0);
            let base = self.view.Value as *const u8;
            std::ptr::copy_nonoverlapping(base.add(off), scratch.as_mut_ptr(), need);
            let seq2 = hdr.seq.load(Ordering::Acquire);
            if seq1 != seq2 {
                return None;
            }
            Some((seq1, w, h))
        }
    }
}

impl Drop for SharedFrameMapping {
    fn drop(&mut self) {
        if !self.view.Value.is_null() {
            unsafe {
                let _ = UnmapViewOfFile(self.view);
            }
            self.view = MEMORY_MAPPED_VIEW_ADDRESS::default();
        }
    }
}

struct PluginJob {
    handle: OwnedHandle,
}

impl PluginJob {
    fn new() -> Result<Self, String> {
        unsafe {
            let h = CreateJobObjectW(None, None).map_err(|e| format!("CreateJobObjectW: {e}"))?;
            if h.is_invalid() || h.0.is_null() {
                return Err("CreateJobObjectW returned null handle".into());
            }
            let owned = OwnedHandle(h);

            let mut ext = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            ext.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
            ext.BasicLimitInformation.ActiveProcessLimit = 1;
            ext.ProcessMemoryLimit = PLUGIN_JOB_MEMORY_LIMIT;
            SetInformationJobObject(
                owned.0,
                JobObjectExtendedLimitInformation,
                &ext as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .map_err(|e| format!("SetInformationJobObject(extended): {e}"))?;

            let cpu = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE
                    | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 {
                    CpuRate: PLUGIN_JOB_CPU_RATE,
                },
            };
            SetInformationJobObject(
                owned.0,
                JobObjectCpuRateControlInformation,
                &cpu as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
            )
            .map_err(|e| format!("SetInformationJobObject(cpu): {e}"))?;

            let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
                UIRestrictionsClass: JOB_OBJECT_UILIMIT_READCLIPBOARD
                    | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
                    | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                    | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                    | JOB_OBJECT_UILIMIT_GLOBALATOMS
                    | JOB_OBJECT_UILIMIT_EXITWINDOWS
                    | JOB_OBJECT_UILIMIT_DESKTOP
                    | JOB_OBJECT_UILIMIT_HANDLES,
            };
            SetInformationJobObject(
                owned.0,
                JobObjectBasicUIRestrictions,
                &ui as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
            )
            .map_err(|e| format!("SetInformationJobObject(ui): {e}"))?;

            Ok(Self { handle: owned })
        }
    }

    fn assign_process(&self, process: HANDLE) -> Result<(), String> {
        unsafe {
            AssignProcessToJobObject(self.handle.0, process)
                .map_err(|e| format!("AssignProcessToJobObject: {e}"))
        }
    }
}

fn connect_pipe_overlapped(pipe: HANDLE, timeout: Duration) -> Result<(), String> {
    let ev = unsafe { CreateEventW(None, true, false, None) }
        .map_err(|e| format!("CreateEventW failed: {e}"))?;
    let ev_owned = OwnedHandle(ev);
    let mut ov = OVERLAPPED {
        hEvent: ev_owned.0,
        ..Default::default()
    };
    let res = unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) };
    if res.is_ok() {
        return Ok(());
    }
    let err = unsafe { GetLastError() };
    if err == ERROR_PIPE_CONNECTED {
        return Ok(());
    }
    if err != ERROR_IO_PENDING {
        return Err(format!("ConnectNamedPipe failed: {err:?}"));
    }
    let wait = unsafe { WaitForSingleObject(ev_owned.0, timeout.as_millis().min(60_000) as u32) };
    if wait == WAIT_OBJECT_0 {
        let mut transferred = 0u32;
        unsafe { GetOverlappedResult(pipe, &ov, &mut transferred, false) }
            .map_err(|e| format!("GetOverlappedResult(connect) failed: {e}"))?;
        return Ok(());
    }
    unsafe {
        let _ = CancelIoEx(pipe, Some(&ov));
        let mut transferred = 0u32;
        let _ = GetOverlappedResult(pipe, &ov, &mut transferred, true);
    }
    Err("Timed out waiting for plugin host child to connect".into())
}

fn write_pipe_line_overlapped(pipe: HANDLE, line: &[u8], timeout: Duration) -> Result<(), String> {
    let ev = unsafe { CreateEventW(None, true, false, None) }
        .map_err(|e| format!("CreateEventW failed: {e}"))?;
    let ev_owned = OwnedHandle(ev);
    let deadline = Instant::now() + timeout;
    let mut written_total = 0usize;
    while written_total < line.len() {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err("Timed out writing to plugin host pipe".into());
        }
        let mut ov = OVERLAPPED {
            hEvent: ev_owned.0,
            ..Default::default()
        };
        let mut n = 0u32;
        let res = unsafe {
            WriteFile(
                pipe,
                Some(&line[written_total..]),
                Some(&mut n),
                Some(&mut ov),
            )
        };
        if res.is_ok() {
            written_total += n as usize;
            continue;
        }
        let err = unsafe { GetLastError() };
        if err != ERROR_IO_PENDING {
            return Err(format!("WriteFile(plugin pipe) failed: {err:?}"));
        }
        let wait = unsafe { WaitForSingleObject(ev_owned.0, rem.as_millis().min(5000) as u32) };
        if wait != WAIT_OBJECT_0 {
            unsafe {
                let _ = CancelIoEx(pipe, Some(&ov));
                let mut tr = 0u32;
                let _ = GetOverlappedResult(pipe, &ov, &mut tr, true);
            }
            return Err("Timed out waiting for plugin pipe write".into());
        }
        let mut tr = 0u32;
        unsafe { GetOverlappedResult(pipe, &ov, &mut tr, false) }
            .map_err(|e| format!("GetOverlappedResult(write) failed: {e}"))?;
        if tr == 0 {
            return Err("Plugin pipe closed during write".into());
        }
        written_total += tr as usize;
    }
    Ok(())
}

pub struct IsolatedPluginHandle {
    job: Option<PluginJob>,
    child: Option<OwnedHandle>,
    cmd_tx: Option<mpsc::SyncSender<String>>,
    stop: Arc<AtomicBool>,
    frame_slot: Arc<PluginFrameSlot>,
    reader_thread: Option<JoinHandle<()>>,
    writer_thread: Option<JoinHandle<()>>,
    theme_dir: String,
    entry: String,
}

fn terminate_and_wait(proc_handle: &OwnedHandle) {
    unsafe {
        let _ = TerminateProcess(proc_handle.0, 1);
        let _ = WaitForSingleObject(proc_handle.0, 2000);
    }
}

impl IsolatedPluginHandle {
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        theme_dir: &Path,
        entry: &str,
        width: i32,
        height: i32,
        dpr: f32,
        frame_slot: Arc<PluginFrameSlot>,
    ) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
        Self::start_with_exe(&exe, theme_dir, entry, width, height, dpr, frame_slot)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_with_exe(
        exe: &Path,
        theme_dir: &Path,
        entry: &str,
        width: i32,
        height: i32,
        dpr: f32,
        frame_slot: Arc<PluginFrameSlot>,
    ) -> Result<Self, String> {
        let (pw, ph) = clamp_plugin_size(width, height)?;
        let cap_per_buf = checked_surface_rgba_len(pw, ph)
            .ok_or_else(|| format!("plugin frame overflow: {pw}x{ph}"))?;
        let pid = std::process::id();
        let tok = random_token_hex();
        let pipe_name = format!(r"\\.\pipe\DiyarDeskPlugin_{pid}_{tok}");
        let shm_name = format!(r"Local\DiyarDeskPlugin_{pid}_{tok}");

        let sd = OwnedSecurityDescriptor::current_user_low_integrity()?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.sd().0,
            bInheritHandle: false.into(),
        };
        let wpipe = to_wide(&pipe_name);
        let pipe_raw = unsafe {
            CreateNamedPipeW(
                PCWSTR(wpipe.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX_CONTROL_MSG_BYTES as u32,
                MAX_CONTROL_MSG_BYTES as u32,
                HANDSHAKE_TIMEOUT.as_millis() as u32,
                Some(&sa),
            )
        };
        if pipe_raw.is_invalid() || pipe_raw.0.is_null() {
            return Err("CreateNamedPipeW(plugin host) failed".into());
        }
        let pipe = Arc::new(OwnedHandle(pipe_raw));
        let shm = Arc::new(SharedFrameMapping::create_named(&shm_name, cap_per_buf)?);
        let job = PluginJob::new()?;

        // Spawn suspended under a restricted Low-integrity token and attach Job Object before resume.
        let child = spawn_restricted_plugin_host(exe, &pipe_name, &shm_name, &job)?;

        if let Err(e) = connect_pipe_overlapped(pipe.0, HANDSHAKE_TIMEOUT) {
            terminate_and_wait(&child);
            return Err(e);
        }

        let init_msg = json!({
            "t": "init",
            "themeDir": theme_dir.to_string_lossy(),
            "entry": entry,
            "w": pw,
            "h": ph,
            "dpr": dpr,
        })
        .to_string();
        let mut init_line = init_msg.into_bytes();
        init_line.push(b'\n');
        if let Err(e) = write_pipe_line_overlapped(pipe.0, &init_line, HANDSHAKE_TIMEOUT) {
            terminate_and_wait(&child);
            return Err(e);
        }

        let stop = Arc::new(AtomicBool::new(false));
        let (cmd_tx, cmd_rx) = mpsc::sync_channel::<String>(64);

        let writer_pipe = Arc::clone(&pipe);
        let writer_stop = Arc::clone(&stop);
        let writer_thread = std::thread::spawn(move || {
            while !writer_stop.load(Ordering::Relaxed) {
                match cmd_rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(msg) => {
                        if msg.len() >= MAX_CONTROL_MSG_BYTES {
                            continue;
                        }
                        let mut line = msg.into_bytes();
                        line.push(b'\n');
                        if write_pipe_line_overlapped(writer_pipe.0, &line, Duration::from_secs(2))
                            .is_err()
                        {
                            break;
                        }
                        unsafe {
                            let _ = FlushFileBuffers(writer_pipe.0);
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        let reader_stop = Arc::clone(&stop);
        let reader_shm = Arc::clone(&shm);
        let reader_slot = Arc::clone(&frame_slot);
        let reader_thread = std::thread::spawn(move || {
            let mut last_seq = 0u64;
            let mut scratch = Vec::new();
            while !reader_stop.load(Ordering::Relaxed) {
                if let Some((seq, w, h)) = reader_shm.read_frame_if_newer(last_seq, &mut scratch) {
                    last_seq = seq;
                    let frame = scratch.clone();
                    let _ = reader_slot.submit(w, h, frame);
                } else {
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
        });

        log_write(&format!(
            "[PLUGIN] Started restricted Low-integrity host for '{}' ({}x{}, job limits active)",
            entry, pw, ph
        ));

        Ok(Self {
            job: Some(job),
            child: Some(child),
            cmd_tx: Some(cmd_tx),
            stop,
            frame_slot,
            reader_thread: Some(reader_thread),
            writer_thread: Some(writer_thread),
            theme_dir: theme_dir.to_string_lossy().to_string(),
            entry: entry.to_string(),
        })
    }

    pub fn matches(&self, theme_dir: &Path, entry: &str) -> bool {
        self.theme_dir == theme_dir.to_string_lossy() && self.entry == entry
    }

    pub fn send_json(&self, json: &str) {
        if !is_allowed_plugin_message(json) || json.len() >= MAX_CONTROL_MSG_BYTES {
            return;
        }
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.try_send(json.to_string());
        }
    }

    pub fn set_paused(&self, paused: bool) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.try_send(json!({ "t": "pause", "v": paused }).to_string());
        }
    }

    pub fn set_low_mode(&self, low: bool) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.try_send(json!({ "t": "lowMode", "v": low }).to_string());
        }
    }

    pub fn is_alive(&mut self) -> bool {
        match self.child.as_ref() {
            Some(c) => unsafe { WaitForSingleObject(c.0, 0) == WAIT_TIMEOUT },
            None => false,
        }
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.try_send(r#"{"t":"shutdown"}"#.to_string());
            drop(tx);
        }
        if let Some(h) = self.writer_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.reader_thread.take() {
            let _ = h.join();
        }
        if let Some(c) = self.child.take() {
            let exited = unsafe { WaitForSingleObject(c.0, 250) == WAIT_OBJECT_0 };
            if !exited {
                terminate_and_wait(&c);
            }
        }
        // Dropping `job` ensures any leftover handle terminates immediately via KILL_ON_JOB_CLOSE.
        self.job.take();
        self.frame_slot.clear();
    }
}

impl Drop for IsolatedPluginHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ---------------------------------------------------------------------------
// Child process entry (`DiyarDesk.exe --plugin-host <pipe> <shm>`)
// ---------------------------------------------------------------------------

unsafe extern "system" fn plugin_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

struct HiddenGlWindow {
    hwnd: windows::Win32::Foundation::HWND,
}

impl HiddenGlWindow {
    fn create(w: u32, h: u32) -> Result<Self, String> {
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cls = to_wide("DiyarDeskPluginHostClass");
            let wc = WNDCLASSW {
                style: CS_OWNDC,
                lpfnWndProc: Some(plugin_wnd_proc),
                hInstance: hinst.into(),
                hbrBackground: HBRUSH::default(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let title = to_wide("DiyarDeskPluginHost");
            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                -32000,
                -32000,
                w as i32,
                h as i32,
                None,
                None,
                hinst,
                None,
            )
            .map_err(|e| format!("CreateWindowExW(plugin host) failed: {e}"))?;
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                -32000,
                -32000,
                w as i32,
                h as i32,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            Ok(Self { hwnd })
        }
    }
}

impl Drop for HiddenGlWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = windows::Win32::Foundation::HWND::default();
        }
    }
}

fn connect_client_pipe(pipe_name: &str, timeout: Duration) -> Result<OwnedHandle, String> {
    let wname = to_wide(pipe_name);
    let deadline = Instant::now() + timeout;
    loop {
        let h = unsafe {
            CreateFileW(
                PCWSTR(wname.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };
        if let Ok(handle) = h {
            if !handle.is_invalid() && !handle.0.is_null() {
                return Ok(OwnedHandle(handle));
            }
        }
        if Instant::now() >= deadline {
            return Err("Timed out connecting to parent plugin pipe".into());
        }
        unsafe {
            let _ = WaitNamedPipeW(PCWSTR(wname.as_ptr()), 200);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn drain_pipe_lines(pipe: HANDLE, pending: &mut Vec<u8>) -> Result<Vec<String>, String> {
    let mut avail = 0u32;
    unsafe { PeekNamedPipe(pipe, None, 0, None, Some(&mut avail), None) }
        .map_err(|e| format!("PeekNamedPipe failed: {e}"))?;
    if avail > 0 {
        let to_read = (avail as usize).min(MAX_CONTROL_MSG_BYTES);
        let mut chunk = vec![0u8; to_read];
        let mut read = 0u32;
        unsafe { ReadFile(pipe, Some(&mut chunk), Some(&mut read), None) }
            .map_err(|e| format!("ReadFile(plugin child) failed: {e}"))?;
        if read == 0 {
            return Err("Parent closed plugin pipe".into());
        }
        if pending.len().saturating_add(read as usize) > MAX_CONTROL_MSG_BYTES * 2 {
            return Err("Control message overflow".into());
        }
        pending.extend_from_slice(&chunk[..read as usize]);
    }
    let mut lines = Vec::new();
    while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
        let line_bytes: Vec<u8> = pending.drain(..=pos).collect();
        if let Ok(s) = std::str::from_utf8(&line_bytes[..line_bytes.len() - 1]) {
            let trimmed = s.trim();
            if !trimmed.is_empty() && trimmed.len() <= MAX_CONTROL_MSG_BYTES {
                lines.push(trimmed.to_string());
            }
        }
    }
    Ok(lines)
}

pub fn run_plugin_host_child(pipe_name: &str, shm_name: &str) -> i32 {
    if !pipe_name.starts_with(r"\\.\pipe\DiyarDeskPlugin_")
        || !shm_name.starts_with(r"Local\DiyarDeskPlugin_")
    {
        return 2;
    }
    let Ok(pipe) = connect_client_pipe(pipe_name, HANDSHAKE_TIMEOUT) else {
        return 3;
    };
    let Ok(shm) = SharedFrameMapping::open_named(shm_name) else {
        return 4;
    };

    // Wait up to 5s for the parent's `init` message after Job Object assignment.
    let mut pending = Vec::new();
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let init_line = loop {
        match drain_pipe_lines(pipe.0, &mut pending) {
            Ok(lines) if !lines.is_empty() => break lines.into_iter().next().unwrap(),
            Ok(_) => {
                if Instant::now() >= deadline {
                    return 5;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return 5,
        }
    };
    let Ok(init_val) = serde_json::from_str::<Value>(&init_line) else {
        return 6;
    };
    if init_val.get("t").and_then(|v| v.as_str()) != Some("init") {
        return 6;
    }
    let Some(theme_dir_s) = init_val.get("themeDir").and_then(|v| v.as_str()) else {
        return 6;
    };
    let Some(entry) = init_val.get("entry").and_then(|v| v.as_str()) else {
        return 6;
    };
    let raw_w = init_val.get("w").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
    let raw_h = init_val.get("h").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
    let dpr = init_val.get("dpr").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
    let Ok((w, h)) = clamp_plugin_size(raw_w, raw_h) else {
        return 7;
    };
    let Ok(win) = HiddenGlWindow::create(w, h) else {
        return 8;
    };
    let mut session = match unsafe {
        diyardesk_gl::StandalonePluginSession::new(
            win.hwnd.0 as isize,
            Path::new(theme_dir_s),
            entry,
            w as i32,
            h as i32,
            dpr,
        )
    } {
        Ok(s) => s,
        Err(e) => {
            log_write(&format!("[PLUGIN] Child load failed: {e}"));
            return 9;
        }
    };

    let Some(init_bytes) = checked_surface_rgba_len(w, h) else {
        return 7;
    };
    let mut rgba_buf = vec![0u8; init_bytes];
    let mut paused = false;
    let mut low_mode = false;
    let mut last_tick = Instant::now();

    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        match drain_pipe_lines(pipe.0, &mut pending) {
            Ok(lines) => {
                for line in lines {
                    if let Ok(v) = serde_json::from_str::<Value>(&line) {
                        match v.get("t").and_then(|x| x.as_str()).unwrap_or("") {
                            "shutdown" => return 0,
                            "pause" => {
                                paused = v.get("v").and_then(|x| x.as_bool()).unwrap_or(false);
                            }
                            "lowMode" => {
                                low_mode = v.get("v").and_then(|x| x.as_bool()).unwrap_or(false);
                            }
                            "resize" => {
                                let nw = v.get("w").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
                                let nh = v.get("h").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
                                let nd =
                                    v.get("dpr").and_then(|x| x.as_f64()).unwrap_or(1.0) as f32;
                                if let Ok((cw, ch)) = clamp_plugin_size(nw, nh) {
                                    if let Some(need) = checked_surface_rgba_len(cw, ch) {
                                        if need <= shm.cap_per_buf {
                                            let _ =
                                                unsafe { session.resize(cw as i32, ch as i32, nd) };
                                            rgba_buf.resize(need, 0);
                                        }
                                    }
                                }
                            }
                            _ if is_allowed_plugin_message(&line) => unsafe {
                                session.post_json(&line);
                            },
                            _ => {}
                        }
                    }
                }
            }
            Err(_) => return 0,
        }

        if paused {
            std::thread::sleep(Duration::from_millis(50));
            last_tick = Instant::now();
            continue;
        }

        let target = if low_mode {
            FRAME_INTERVAL_LOW
        } else {
            FRAME_INTERVAL_NORMAL
        };
        let elapsed = last_tick.elapsed();
        if elapsed < target {
            std::thread::sleep((target - elapsed).min(Duration::from_millis(16)));
            continue;
        }
        let dt = elapsed.as_secs_f32().clamp(0.0, 0.25);
        last_tick = Instant::now();

        let (cw, ch) = session.size();
        if unsafe { session.render_rgba(dt, &mut rgba_buf) }.is_ok() {
            let _ = shm.write_frame(cw, ch, &rgba_buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_plugin_size_respects_bounds_and_aspect() {
        assert_eq!(clamp_plugin_size(1920, 1080).unwrap(), (1920, 1080));
        assert_eq!(clamp_plugin_size(3840, 2160).unwrap(), (3840, 2160));
        let (w, h) = clamp_plugin_size(8000, 4000).unwrap();
        assert!(w <= MAX_PLUGIN_WIDTH && h <= MAX_PLUGIN_HEIGHT);
        assert!((w as u64) * (h as u64) <= MAX_PLUGIN_PIXELS);
        assert!(clamp_plugin_size(0, 1080).is_err());
        assert!(clamp_plugin_size(50_000, 50_000).is_err());
    }

    #[test]
    fn shm_header_write_read_roundtrip_is_tear_free() {
        let name = format!(
            r"Local\DiyarDeskPlugin_test_{}_{}",
            std::process::id(),
            random_token_hex()
        );
        let cap = 64 * 64 * 4;
        let writer = SharedFrameMapping::create_named(&name, cap).expect("create shm");
        let reader = SharedFrameMapping::open_named(&name).expect("open shm");
        let mut scratch = Vec::new();
        assert!(reader.read_frame_if_newer(0, &mut scratch).is_none());

        let px = vec![0xABu8; 4 * 4 * 4];
        writer.write_frame(4, 4, &px).expect("write frame");
        let (seq, w, h) = reader
            .read_frame_if_newer(0, &mut scratch)
            .expect("read frame");
        assert_eq!((seq, w, h), (1, 4, 4));
        assert_eq!(scratch, px);
        assert!(reader.read_frame_if_newer(seq, &mut scratch).is_none());
        assert!(writer
            .write_frame(128, 128, &vec![0u8; 128 * 128 * 4])
            .is_err());
    }

    #[test]
    fn plugin_message_filter_blocks_host_caps_and_allows_scene_events() {
        assert!(is_allowed_plugin_message(r#"{"t":"settings","v":{}}"#));
        assert!(is_allowed_plugin_message(
            r#"{"t":"icons","vis":true,"r":[]}"#
        ));
        assert!(is_allowed_plugin_message(r#"{"t":"lowMode","v":true}"#));
        assert!(!is_allowed_plugin_message(r#"{"t":"hostCaps","hwnd":123}"#));
        assert!(!is_allowed_plugin_message(
            r#"{"t":"customGl","entry":"x.dll"}"#
        ));
        assert!(!is_allowed_plugin_message("not-json"));
    }

    #[test]
    fn plugin_job_object_configures_limits_cleanly() {
        let _job = PluginJob::new().expect("PluginJob limits accepted by Windows");
    }

    #[test]
    fn restricted_low_integrity_token_and_sd_succeed() {
        let _sd = OwnedSecurityDescriptor::current_user_low_integrity()
            .expect("current_user_low_integrity SDDL accepted");
        let tok = create_restricted_low_token().expect("create_restricted_low_token succeeds");
        unsafe {
            let mut needed = 0u32;
            let _ = GetTokenInformation(tok.0, TokenIntegrityLevel, None, 0, &mut needed);
            assert!(needed > 0);
            let mut buf = vec![0u8; needed as usize];
            GetTokenInformation(
                tok.0,
                TokenIntegrityLevel,
                Some(buf.as_mut_ptr() as *mut _),
                needed,
                &mut needed,
            )
            .expect("GetTokenInformation(TokenIntegrityLevel)");
            let tml = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
            let low = OwnedLocalSid::from_str(LOW_INTEGRITY_SID).expect("low sid");
            assert!(EqualSid(tml.Label.Sid, low.raw()).is_ok());
        }
    }

    #[test]
    fn quote_win_arg_handles_spaces_and_quotes() {
        assert_eq!(quote_win_arg("plain"), "plain");
        assert_eq!(
            quote_win_arg(r"C:\My Dir\app.exe"),
            r#""C:\My Dir\app.exe""#
        );
        assert_eq!(quote_win_arg(r#"a"b\"#), r#""a\"b\\""#);
    }
}
