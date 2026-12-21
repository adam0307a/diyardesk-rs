use crate::profile::log_write;
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcessToken, ResetEvent, SetEvent,
    WaitForMultipleObjects, INFINITE,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

const MAX_REQ_BYTES: usize = 64 * 1024;
const MAX_RESP_BYTES: usize = 256 * 1024;
const MAX_INSTANCES: u32 = 4;
const DEFAULT_CLIENT_TIMEOUT: Duration = Duration::from_secs(5);
const WAIT_EVENT_IO: u32 = WAIT_OBJECT_0.0 + 1;

pub struct IpcIncoming {
    pub request: Value,
    pub reply_tx: mpsc::Sender<Value>,
}

/// Safe RAII wrapper around a Win32 manual-reset event handle.
struct OwnedEvent(HANDLE);

// Win32 event kernel objects are safe to signal and wait on across threads.
unsafe impl Send for OwnedEvent {}
unsafe impl Sync for OwnedEvent {}

impl OwnedEvent {
    fn new_manual_reset() -> Result<Self, String> {
        let h = unsafe { CreateEventW(None, true, false, None) }
            .map_err(|e| format!("CreateEventW failed: {}", e))?;
        if h.is_invalid() || h.0.is_null() {
            return Err("CreateEventW returned null handle".into());
        }
        Ok(Self(h))
    }

    fn raw(&self) -> HANDLE {
        self.0
    }

    fn signal(&self) {
        unsafe {
            let _ = SetEvent(self.0);
        }
    }

    fn reset(&self) {
        unsafe {
            let _ = ResetEvent(self.0);
        }
    }
}

impl Drop for OwnedEvent {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
            self.0 = HANDLE::default();
        }
    }
}

/// Safe RAII wrapper around a Win32 pipe handle.
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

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

pub struct IpcServer {
    stop: Arc<AtomicBool>,
    stop_event: Arc<OwnedEvent>,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Computes the current user's Windows SID string (e.g. `S-1-5-21-...`) so Named Pipes
/// are locked down with a fail-closed DACL accessible ONLY to the current user.
fn current_user_sid_string() -> Result<String, String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|e| format!("OpenProcessToken failed: {}", e))?;
        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if needed == 0 {
            let _ = CloseHandle(token);
            return Err("GetTokenInformation returned 0 size".into());
        }
        let mut buf = vec![0u8; needed as usize];
        let res = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut _),
            needed,
            &mut needed,
        );
        let _ = CloseHandle(token);
        res.map_err(|e| format!("GetTokenInformation(TokenUser) failed: {}", e))?;
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut str_sid = PWSTR::null();
        ConvertSidToStringSidW(tu.User.Sid, &mut str_sid)
            .map_err(|e| format!("ConvertSidToStringSidW failed: {}", e))?;
        let sid_str = str_sid.to_string().unwrap_or_default();
        let _ = LocalFree(HLOCAL(str_sid.0 as *mut _));
        if sid_str.is_empty() {
            Err("Empty user SID string".into())
        } else {
            Ok(sid_str)
        }
    }
}

pub(crate) struct OwnedSecurityDescriptor {
    sd: PSECURITY_DESCRIPTOR,
}

impl OwnedSecurityDescriptor {
    pub(crate) fn current_user_only() -> Result<Self, String> {
        let sid = current_user_sid_string()?;
        // Protected DACL granting Generic All ONLY to the current user SID (fail-closed).
        let sddl = format!("D:P(A;;GA;;;{})", sid);
        Self::from_sddl(&sddl)
    }

    /// Protected current-user-only DACL paired with a Low Mandatory Integrity label (`S-1-16-4096`)
    /// so our own restricted Low-integrity `--plugin-host` child can open the IPC pipe and SHM
    /// mapping while other users remain blocked and the child cannot write up to Medium objects.
    pub(crate) fn current_user_low_integrity() -> Result<Self, String> {
        let sid = current_user_sid_string()?;
        let sddl = format!("D:P(A;;GA;;;{})S:(ML;;NW;;;LW)", sid);
        Self::from_sddl(&sddl)
    }

    fn from_sddl(sddl: &str) -> Result<Self, String> {
        let wsddl = to_wide(sddl);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wsddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| format!("SDDL conversion failed: {}", e))?;
        }
        Ok(Self { sd })
    }

    pub(crate) fn sd(&self) -> PSECURITY_DESCRIPTOR {
        self.sd
    }
}

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.sd.0.is_null() {
            unsafe {
                let _ = LocalFree(HLOCAL(self.sd.0));
            }
            self.sd = PSECURITY_DESCRIPTOR::default();
        }
    }
}

impl IpcServer {
    pub fn start(pipe_name: &str) -> Result<(Self, mpsc::Receiver<IpcIncoming>), String> {
        Self::start_with_timeout(pipe_name, DEFAULT_CLIENT_TIMEOUT)
    }

    pub(crate) fn start_with_timeout(
        pipe_name: &str,
        client_timeout: Duration,
    ) -> Result<(Self, mpsc::Receiver<IpcIncoming>), String> {
        // Validate fail-closed security descriptor upfront before spawning workers.
        let _ = OwnedSecurityDescriptor::current_user_only()?;
        let stop_event = Arc::new(OwnedEvent::new_manual_reset()?);

        let (tx, rx) = mpsc::channel::<IpcIncoming>();
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel::<()>();
        let mut workers = Vec::with_capacity(MAX_INSTANCES as usize);

        for worker_idx in 0..MAX_INSTANCES {
            let p_name = pipe_name.to_string();
            let stop_c = stop.clone();
            let stop_ev_c = stop_event.clone();
            let tx_c = tx.clone();
            let rtx = if worker_idx == 0 {
                Some(ready_tx.clone())
            } else {
                None
            };
            let handle = std::thread::Builder::new()
                .name(format!("diyardesk-ipc-{}", worker_idx))
                .spawn(move || {
                    ipc_worker_loop(&p_name, &stop_c, &stop_ev_c, &tx_c, client_timeout, rtx);
                })
                .map_err(|e| format!("Failed to spawn IPC worker: {}", e))?;
            workers.push(handle);
        }
        let _ = ready_rx.recv_timeout(Duration::from_secs(2));

        log_write(&format!("IPC Named Pipe server listening on {}", pipe_name));
        Ok((
            Self {
                stop,
                stop_event,
                workers: Mutex::new(workers),
            },
            rx,
        ))
    }

    pub fn stop(&self) {
        if self.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop_event.signal();
        let handles = self
            .workers
            .lock()
            .map(|mut w| std::mem::take(&mut *w))
            .unwrap_or_default();
        for h in handles {
            let _ = h.join();
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Waits for a pending overlapped pipe operation until it completes, `stop_event` fires,
/// or `timeout_ms` expires. On cancel/timeout, waits for kernel release of `ov` before returning.
unsafe fn wait_overlapped(
    pipe: HANDLE,
    ov: &mut OVERLAPPED,
    stop: &AtomicBool,
    stop_event: HANDLE,
    io_event: HANDLE,
    timeout_ms: u32,
) -> Option<u32> {
    if stop.load(Ordering::SeqCst) {
        let _ = CancelIoEx(pipe, Some(ov as *const OVERLAPPED));
        let mut transferred: u32 = 0;
        let _ = GetOverlappedResult(pipe, ov, &mut transferred, true);
        return None;
    }
    let handles = [stop_event, io_event];
    let wait = WaitForMultipleObjects(&handles, false, timeout_ms);
    if wait.0 == WAIT_EVENT_IO {
        let mut transferred: u32 = 0;
        if GetOverlappedResult(pipe, ov, &mut transferred, false).is_ok() {
            Some(transferred)
        } else {
            None
        }
    } else {
        // Stop signaled, timeout expired, or wait error: cancel and wait so `ov` and buffers
        // are never dropped while the kernel still references them.
        let _ = CancelIoEx(pipe, Some(ov as *const OVERLAPPED));
        let mut transferred: u32 = 0;
        let _ = GetOverlappedResult(pipe, ov, &mut transferred, true);
        None
    }
}

fn connect_pipe_overlapped(
    pipe: HANDLE,
    stop: &AtomicBool,
    stop_event: &OwnedEvent,
    io_event: &OwnedEvent,
) -> bool {
    if stop.load(Ordering::SeqCst) {
        return false;
    }
    io_event.reset();
    let mut ov = OVERLAPPED {
        hEvent: io_event.raw(),
        ..Default::default()
    };
    let res = unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) };
    match res {
        Ok(()) => true,
        Err(_) => {
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_CONNECTED {
                true
            } else if err == ERROR_IO_PENDING {
                unsafe {
                    wait_overlapped(
                        pipe,
                        &mut ov,
                        stop,
                        stop_event.raw(),
                        io_event.raw(),
                        INFINITE,
                    )
                    .is_some()
                }
            } else {
                false
            }
        }
    }
}

fn remaining_ms(deadline: Instant) -> Option<u32> {
    let rem = deadline.checked_duration_since(Instant::now())?;
    if rem.is_zero() {
        return None;
    }
    Some(rem.as_millis().clamp(1, u32::MAX as u128 - 1) as u32)
}

fn read_pipe_chunk_deadline(
    pipe: HANDLE,
    buf: &mut [u8],
    stop: &AtomicBool,
    stop_event: &OwnedEvent,
    io_event: &OwnedEvent,
    deadline: Instant,
) -> Option<usize> {
    let timeout_ms = remaining_ms(deadline)?;
    if stop.load(Ordering::SeqCst) {
        return None;
    }
    io_event.reset();
    let mut ov = OVERLAPPED {
        hEvent: io_event.raw(),
        ..Default::default()
    };
    let mut read_n: u32 = 0;
    let res = unsafe { ReadFile(pipe, Some(buf), Some(&mut read_n), Some(&mut ov)) };
    match res {
        Ok(()) => {
            let mut got: u32 = read_n;
            if got == 0 {
                let _ = unsafe { GetOverlappedResult(pipe, &ov, &mut got, false) };
            }
            Some(got as usize)
        }
        Err(_) => {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                unsafe {
                    wait_overlapped(
                        pipe,
                        &mut ov,
                        stop,
                        stop_event.raw(),
                        io_event.raw(),
                        timeout_ms,
                    )
                    .map(|n| n as usize)
                }
            } else {
                None
            }
        }
    }
}

fn write_pipe_all_deadline(
    pipe: HANDLE,
    data: &[u8],
    stop: &AtomicBool,
    stop_event: &OwnedEvent,
    io_event: &OwnedEvent,
    deadline: Instant,
) -> bool {
    let mut offset = 0usize;
    while offset < data.len() {
        let Some(timeout_ms) = remaining_ms(deadline) else {
            return false;
        };
        if stop.load(Ordering::SeqCst) {
            return false;
        }
        io_event.reset();
        let mut ov = OVERLAPPED {
            hEvent: io_event.raw(),
            ..Default::default()
        };
        let mut written: u32 = 0;
        let slice = &data[offset..];
        let res = unsafe { WriteFile(pipe, Some(slice), Some(&mut written), Some(&mut ov)) };
        let step = match res {
            Ok(()) => {
                let mut w = written;
                if w == 0 {
                    let _ = unsafe { GetOverlappedResult(pipe, &ov, &mut w, false) };
                }
                w as usize
            }
            Err(_) => {
                let err = unsafe { GetLastError() };
                if err == ERROR_IO_PENDING {
                    match unsafe {
                        wait_overlapped(
                            pipe,
                            &mut ov,
                            stop,
                            stop_event.raw(),
                            io_event.raw(),
                            timeout_ms,
                        )
                    } {
                        Some(w) => w as usize,
                        None => return false,
                    }
                } else {
                    return false;
                }
            }
        };
        if step == 0 {
            return false;
        }
        offset += step;
    }
    true
}

fn ipc_worker_loop(
    pipe_name: &str,
    stop: &AtomicBool,
    stop_event: &OwnedEvent,
    tx: &mpsc::Sender<IpcIncoming>,
    client_timeout: Duration,
    mut ready_tx: Option<mpsc::Sender<()>>,
) {
    let wname = to_wide(pipe_name);
    let Ok(io_event) = OwnedEvent::new_manual_reset() else {
        return;
    };

    while !stop.load(Ordering::SeqCst) {
        let Ok(sd) = OwnedSecurityDescriptor::current_user_only() else {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.sd.0,
            bInheritHandle: false.into(),
        };

        let raw_pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(wname.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                MAX_INSTANCES,
                MAX_RESP_BYTES as u32,
                MAX_REQ_BYTES as u32,
                client_timeout.as_millis().clamp(50, 60_000) as u32,
                Some(&sa),
            )
        };
        drop(sd);

        if raw_pipe == INVALID_HANDLE_VALUE || raw_pipe.0.is_null() {
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        let pipe = OwnedHandle(raw_pipe);
        if let Some(rtx) = ready_tx.take() {
            let _ = rtx.send(());
        }

        if !connect_pipe_overlapped(pipe.raw(), stop, stop_event, &io_event)
            || stop.load(Ordering::SeqCst)
        {
            continue;
        }

        handle_pipe_client(pipe.raw(), tx, stop, stop_event, &io_event, client_timeout);
        unsafe {
            let _ = FlushFileBuffers(pipe.raw());
            let _ = DisconnectNamedPipe(pipe.raw());
        }
    }
}

fn handle_pipe_client(
    pipe: HANDLE,
    tx: &mpsc::Sender<IpcIncoming>,
    stop: &AtomicBool,
    stop_event: &OwnedEvent,
    io_event: &OwnedEvent,
    client_timeout: Duration,
) {
    let deadline = Instant::now() + client_timeout;
    let mut raw = Vec::with_capacity(512);
    let mut chunk = [0u8; 4096];
    let mut timed_out = false;

    loop {
        let Some(read_n) =
            read_pipe_chunk_deadline(pipe, &mut chunk, stop, stop_event, io_event, deadline)
        else {
            timed_out = true;
            break;
        };
        if read_n == 0 {
            break;
        }
        let slice = &chunk[..read_n];
        if let Some(nl) = slice.iter().position(|&b| b == b'\n') {
            raw.extend_from_slice(&slice[..nl]);
            break;
        }
        raw.extend_from_slice(slice);
        if raw.len() >= MAX_REQ_BYTES {
            break;
        }
    }

    if timed_out || stop.load(Ordering::SeqCst) {
        return;
    }

    let resp = match serde_json::from_slice::<Value>(&raw) {
        Ok(req) => {
            if req.get("cmd").and_then(|v| v.as_str()) == Some("__noop") {
                json!({ "ok": true })
            } else {
                let (reply_tx, reply_rx) = mpsc::channel();
                if tx
                    .send(IpcIncoming {
                        request: req,
                        reply_tx,
                    })
                    .is_ok()
                {
                    let wait = deadline.saturating_duration_since(Instant::now());
                    reply_rx
                        .recv_timeout(wait)
                        .unwrap_or_else(|_| json!({ "ok": false, "error": "timeout" }))
                } else {
                    json!({ "ok": false, "error": "host shutting down" })
                }
            }
        }
        Err(e) => json!({ "ok": false, "error": format!("invalid json: {}", e) }),
    };

    let mut bytes = resp.to_string().into_bytes();
    if bytes.len() > MAX_RESP_BYTES - 1 {
        bytes = json!({ "ok": false, "error": "response too large" })
            .to_string()
            .into_bytes();
    }
    bytes.push(b'\n');
    let _ = write_pipe_all_deadline(pipe, &bytes, stop, stop_event, io_event, deadline);
}

/// Sends one JSON command to the running DiyarDesk daemon over its local Named Pipe.
pub fn send_ipc_request(pipe_name: &str, req: &Value, timeout_ms: u32) -> Result<Value, String> {
    let wname = to_wide(pipe_name);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(50) as u64);
    unsafe {
        let raw_handle = loop {
            match CreateFileW(
                PCWSTR(wname.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                HANDLE::default(),
            ) {
                Ok(h) => break h,
                Err(e) => {
                    if GetLastError() == ERROR_PIPE_BUSY && Instant::now() < deadline {
                        let rem = deadline
                            .saturating_duration_since(Instant::now())
                            .as_millis()
                            .clamp(10, 500) as u32;
                        let _ = WaitNamedPipeW(PCWSTR(wname.as_ptr()), rem);
                        continue;
                    }
                    return Err(format!(
                        "DiyarDesk is not running or pipe unavailable: {}",
                        e
                    ));
                }
            }
        };
        let handle = OwnedHandle(raw_handle);

        let mut payload = req.to_string().into_bytes();
        payload.push(b'\n');
        let mut written: u32 = 0;
        WriteFile(handle.raw(), Some(&payload), Some(&mut written), None)
            .map_err(|e| format!("IPC write failed: {}", e))?;

        let mut raw = Vec::with_capacity(1024);
        let mut chunk = [0u8; 4096];
        loop {
            let mut read_n: u32 = 0;
            let ok = ReadFile(handle.raw(), Some(&mut chunk), Some(&mut read_n), None).is_ok();
            if !ok || read_n == 0 {
                break;
            }
            let slice = &chunk[..read_n as usize];
            if let Some(nl) = slice.iter().position(|&b| b == b'\n') {
                raw.extend_from_slice(&slice[..nl]);
                break;
            }
            raw.extend_from_slice(slice);
            if raw.len() >= MAX_RESP_BYTES {
                break;
            }
        }

        serde_json::from_slice::<Value>(&raw)
            .map_err(|e| format!("Invalid IPC JSON response: {}", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_pipe_acl_round_trip() {
        let pipe = format!(r"\\.\pipe\DiyarDesk_Test_{}", std::process::id());
        let (server, rx) = IpcServer::start(&pipe).expect("start ipc server");

        let handler = std::thread::spawn(move || {
            if let Ok(inc) = rx.recv_timeout(Duration::from_secs(3)) {
                let cmd = inc.request["cmd"].as_str().unwrap_or("");
                let _ = inc.reply_tx.send(json!({ "ok": true, "echo": cmd }));
            }
        });

        let resp = send_ipc_request(&pipe, &json!({ "cmd": "ping" }), 2000).expect("ipc call");
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["echo"], "ping");

        let _ = handler.join();
        server.stop();
    }

    #[test]
    fn slow_clients_time_out_and_free_all_pipe_slots() {
        let pipe = format!(r"\\.\pipe\DiyarDesk_SlowTest_{}", std::process::id());
        let (server, rx) =
            IpcServer::start_with_timeout(&pipe, Duration::from_millis(250)).expect("start server");

        // Open MAX_INSTANCES slow clients that send partial data without a newline and hold open.
        let mut slow_clients = Vec::new();
        let wname = to_wide(&pipe);
        for _ in 0..MAX_INSTANCES {
            let open_deadline = Instant::now() + Duration::from_secs(1);
            let h = loop {
                match unsafe {
                    CreateFileW(
                        PCWSTR(wname.as_ptr()),
                        (GENERIC_READ | GENERIC_WRITE).0,
                        FILE_SHARE_NONE,
                        None,
                        OPEN_EXISTING,
                        FILE_FLAGS_AND_ATTRIBUTES(0),
                        HANDLE::default(),
                    )
                } {
                    Ok(handle) => break handle,
                    Err(e) => {
                        if unsafe { GetLastError() } == ERROR_PIPE_BUSY
                            && Instant::now() < open_deadline
                        {
                            unsafe {
                                let _ = WaitNamedPipeW(PCWSTR(wname.as_ptr()), 100);
                            }
                            continue;
                        }
                        panic!("open slow pipe client: {}", e);
                    }
                }
            };
            let mut written: u32 = 0;
            let _ = unsafe { WriteFile(h, Some(b"{\"partial"), Some(&mut written), None) };
            slow_clients.push(OwnedHandle(h));
        }

        // Wait long enough for the 250 ms server deadline to evict all stalled clients.
        std::thread::sleep(Duration::from_millis(550));

        let handler = std::thread::spawn(move || {
            if let Ok(inc) = rx.recv_timeout(Duration::from_secs(2)) {
                let _ = inc.reply_tx.send(json!({ "ok": true, "after_slow": true }));
            }
        });

        let resp = send_ipc_request(&pipe, &json!({ "cmd": "ping" }), 1500)
            .expect("normal client should succeed after slow clients time out");
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["after_slow"], true);

        let _ = handler.join();
        drop(slow_clients);
        server.stop();
    }

    #[test]
    fn stop_cancels_active_slow_client_promptly() {
        let pipe = format!(r"\\.\pipe\DiyarDesk_StopTest_{}", std::process::id());
        let (server, _rx) =
            IpcServer::start_with_timeout(&pipe, Duration::from_secs(30)).expect("start server");

        let wname = to_wide(&pipe);
        let h = unsafe {
            CreateFileW(
                PCWSTR(wname.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                HANDLE::default(),
            )
        }
        .expect("open stalled client");
        let _guard = OwnedHandle(h);
        let mut written: u32 = 0;
        let _ = unsafe { WriteFile(h, Some(b"{"), Some(&mut written), None) };
        std::thread::sleep(Duration::from_millis(80));

        let started = Instant::now();
        server.stop();
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "stop() took too long while a client was blocked in ReadFile"
        );
    }
}
