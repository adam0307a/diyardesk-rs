use crate::profile::log_write;
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ,
    GENERIC_WRITE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const MAX_REQ_BYTES: usize = 64 * 1024;
const MAX_RESP_BYTES: usize = 256 * 1024;
const MAX_INSTANCES: u32 = 4;

pub struct IpcIncoming {
    pub request: Value,
    pub reply_tx: mpsc::Sender<Value>,
}

pub struct IpcServer {
    stop: Arc<AtomicBool>,
    pipe_name: String,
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

struct OwnedSecurityDescriptor {
    sd: PSECURITY_DESCRIPTOR,
}

impl OwnedSecurityDescriptor {
    fn current_user_only() -> Result<Self, String> {
        let sid = current_user_sid_string()?;
        // Protected DACL granting Generic All ONLY to the current user SID (fail-closed).
        let sddl = format!("D:P(A;;GA;;;{})", sid);
        let wsddl = to_wide(&sddl);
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
        // Validate fail-closed security descriptor upfront before spawning workers.
        let _ = OwnedSecurityDescriptor::current_user_only()?;

        let (tx, rx) = mpsc::channel::<IpcIncoming>();
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel::<()>();

        for worker_idx in 0..MAX_INSTANCES {
            let p_name = pipe_name.to_string();
            let stop_c = stop.clone();
            let tx_c = tx.clone();
            let rtx = if worker_idx == 0 {
                Some(ready_tx.clone())
            } else {
                None
            };
            std::thread::Builder::new()
                .name(format!("diyardesk-ipc-{}", worker_idx))
                .spawn(move || {
                    ipc_worker_loop(&p_name, &stop_c, &tx_c, rtx);
                })
                .map_err(|e| format!("Failed to spawn IPC worker: {}", e))?;
        }
        let _ = ready_rx.recv_timeout(Duration::from_secs(2));

        log_write(&format!("IPC Named Pipe server listening on {}", pipe_name));
        Ok((
            Self {
                stop,
                pipe_name: pipe_name.to_string(),
            },
            rx,
        ))
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // Poke waiting workers so ConnectNamedPipe unblocks cleanly.
        for _ in 0..MAX_INSTANCES {
            let _ = send_ipc_request(&self.pipe_name, &json!({ "cmd": "__noop" }), 150);
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn ipc_worker_loop(
    pipe_name: &str,
    stop: &AtomicBool,
    tx: &mpsc::Sender<IpcIncoming>,
    mut ready_tx: Option<mpsc::Sender<()>>,
) {
    let wname = to_wide(pipe_name);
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

        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(wname.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                MAX_INSTANCES,
                MAX_RESP_BYTES as u32,
                MAX_REQ_BYTES as u32,
                5000,
                Some(&sa),
            )
        };
        drop(sd);

        if pipe == INVALID_HANDLE_VALUE || pipe.0.is_null() {
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        if let Some(rtx) = ready_tx.take() {
            let _ = rtx.send(());
        }

        let connected = unsafe {
            ConnectNamedPipe(pipe, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED
        };
        if !connected || stop.load(Ordering::SeqCst) {
            unsafe {
                let _ = CloseHandle(pipe);
            }
            continue;
        }

        handle_pipe_client(pipe, tx);
        unsafe {
            let _ = FlushFileBuffers(pipe);
            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
        }
    }
}

fn handle_pipe_client(pipe: HANDLE, tx: &mpsc::Sender<IpcIncoming>) {
    let mut raw = Vec::with_capacity(512);
    let mut chunk = [0u8; 4096];
    loop {
        let mut read_n: u32 = 0;
        let ok = unsafe { ReadFile(pipe, Some(&mut chunk), Some(&mut read_n), None).is_ok() };
        if !ok || read_n == 0 {
            break;
        }
        let slice = &chunk[..read_n as usize];
        if let Some(nl) = slice.iter().position(|&b| b == b'\n') {
            raw.extend_from_slice(&slice[..nl]);
            break;
        }
        raw.extend_from_slice(slice);
        if raw.len() >= MAX_REQ_BYTES {
            break;
        }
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
                    reply_rx
                        .recv_timeout(Duration::from_secs(5))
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
    let mut written: u32 = 0;
    unsafe {
        let _ = WriteFile(pipe, Some(&bytes), Some(&mut written), None);
    }
}

/// Sends one JSON command to the running DiyarDesk daemon over its local Named Pipe.
pub fn send_ipc_request(pipe_name: &str, req: &Value, timeout_ms: u32) -> Result<Value, String> {
    let wname = to_wide(pipe_name);
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(50) as u64);
    unsafe {
        let handle = loop {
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
                    if GetLastError() == ERROR_PIPE_BUSY && std::time::Instant::now() < deadline {
                        let rem = deadline
                            .saturating_duration_since(std::time::Instant::now())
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

        let mut payload = req.to_string().into_bytes();
        payload.push(b'\n');
        let mut written: u32 = 0;
        let wres = WriteFile(handle, Some(&payload), Some(&mut written), None);
        if let Err(e) = wres {
            let _ = CloseHandle(handle);
            return Err(format!("IPC write failed: {}", e));
        }

        let mut raw = Vec::with_capacity(1024);
        let mut chunk = [0u8; 4096];
        loop {
            let mut read_n: u32 = 0;
            let ok = ReadFile(handle, Some(&mut chunk), Some(&mut read_n), None).is_ok();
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
        let _ = CloseHandle(handle);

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
}
