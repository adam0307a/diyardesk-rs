use crate::profile::{hex_lower, log_write};
use crate::themes::{load_custom_themes, MAX_ARCHIVE_BYTES, MAX_ARCHIVE_FILES};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptDecrypt, BCryptDestroyKey, BCryptEncrypt,
    BCryptGenerateSymmetricKey, BCryptOpenAlgorithmProvider, BCryptSetProperty,
    BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO,
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION, BCRYPT_CHAINING_MODE, BCRYPT_FLAGS,
    BCRYPT_KEY_HANDLE, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS,
};

type HmacSha256 = Hmac<Sha256>;

pub const LAN_PROTOCOL_VERSION: u32 = 4;
pub const LAN_ENC_HEADER: &str = "X-Diyar-Enc";
pub const LAN_ENC_VALUE: &str = "aes256gcm-v4";
const GCM_IV_BYTES: usize = 12;
const GCM_TAG_BYTES: usize = 16;
const GCM_OVERHEAD_BYTES: usize = GCM_IV_BYTES + GCM_TAG_BYTES;
const SESSION_TTL_SECS: u64 = 600; // 10 minutes
const CHALLENGE_TTL_SECS: u64 = 60;
const MAX_CLOCK_SKEW_SECS: i64 = 120;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_AUTH_BODY_BYTES: usize = 4 * 1024;
const MAX_HANDOFF_BYTES: usize = 262_144;
const MAX_HANDOFF_WIRE_BYTES: usize = MAX_HANDOFF_BYTES + GCM_OVERHEAD_BYTES;
const MAX_FAILS_PER_IP: u32 = 5;
const MAX_GLOBAL_FAILS: u32 = 50;
const MAX_TRACKED_FAILED_IPS: usize = 64;
const MAX_PENDING_NONCES: usize = 16;
const MAX_ACTIVE_SESSIONS: usize = 8;
const MAX_SEEN_REQ_NONCES: usize = 512;
const MAX_CONCURRENT_CONNS: usize = 16;
const CONN_TOTAL_DEADLINE: Duration = Duration::from_secs(10);
const DEVICE_LOCAL_PARAMS: &[&str] = &["audioFile"];

#[derive(Clone, Debug)]
pub struct LanSyncSnapshot {
    pub active: bool,
    pub url: String,
    pub pin: String,
    pub secret: String,
    pub pair_uri: String,
    pub remaining_secs: u64,
}

#[derive(Clone, Debug)]
pub struct LanHandoffPayload {
    pub active_theme: String,
    pub params: serde_json::Map<String, Value>,
}

struct LanSession {
    mac_key: [u8; 32],
    enc_key: [u8; 32],
    expires_at: Instant,
    /// Maps lowercase request nonce -> Unix expiry timestamp (`ts + MAX_CLOCK_SKEW_SECS`).
    seen_nonces: HashMap<String, i64>,
}

struct LanState {
    secret: String,
    host_ip: String,
    port: u16,
    expires_at: Instant,
    active_theme: String,
    active_params: Value,
    themes_dir: PathBuf,
    challenges: HashMap<String, Instant>,
    sessions: HashMap<String, LanSession>,
    ip_fails: HashMap<String, u32>,
    global_fails: u32,
}

impl LanState {
    fn is_locked_out(&self, peer_ip: &str, now: Instant) -> bool {
        now >= self.expires_at
            || self.global_fails >= MAX_GLOBAL_FAILS
            || self.ip_fails.get(peer_ip).copied().unwrap_or(0) >= MAX_FAILS_PER_IP
    }

    fn record_failure(&mut self, peer_ip: &str) {
        self.global_fails = self.global_fails.saturating_add(1);
        let ip = if peer_ip.is_empty() {
            "unknown"
        } else {
            peer_ip
        };
        if !self.ip_fails.contains_key(ip) && self.ip_fails.len() >= MAX_TRACKED_FAILED_IPS {
            if let Some(lowest_ip) = self
                .ip_fails
                .iter()
                .min_by_key(|(_, count)| *count)
                .map(|(k, _)| k.clone())
            {
                self.ip_fails.remove(&lowest_ip);
            }
        }
        let entry = self.ip_fails.entry(ip.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
    }
}

struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct LanSyncServer {
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<LanState>>,
    port: u16,
    accept_thread: Mutex<Option<JoinHandle<()>>>,
}

impl LanSyncServer {
    /// Starts pairing on the detected active LAN IPv4 interface (with loopback fallback).
    /// Only called when the user explicitly clicks "Start pairing".
    pub fn start(
        active_theme: String,
        active_params: Value,
        themes_dir: PathBuf,
    ) -> Result<(Self, mpsc::Receiver<LanHandoffPayload>), String> {
        let lan_ip: Ipv4Addr = detect_lan_ip().parse().unwrap_or(Ipv4Addr::LOCALHOST);
        Self::start_on(lan_ip, active_theme, active_params, themes_dir)
    }

    /// Starts the server on loopback only (for tests — avoids firewall prompts).
    pub fn start_loopback(
        active_theme: String,
        active_params: Value,
        themes_dir: PathBuf,
    ) -> Result<(Self, mpsc::Receiver<LanHandoffPayload>), String> {
        Self::start_on(Ipv4Addr::LOCALHOST, active_theme, active_params, themes_dir)
    }

    fn start_on(
        bind_ip: Ipv4Addr,
        active_theme: String,
        active_params: Value,
        themes_dir: PathBuf,
    ) -> Result<(Self, mpsc::Receiver<LanHandoffPayload>), String> {
        let (listener, actual_ip) = match TcpListener::bind((bind_ip, 0)) {
            Ok(l) => (l, bind_ip),
            Err(_) if !bind_ip.is_loopback() => {
                let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                    .map_err(|e| format!("TCP bind failed: {}", e))?;
                (l, Ipv4Addr::LOCALHOST)
            }
            Err(e) => return Err(format!("TCP bind failed: {}", e)),
        };
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("set_nonblocking failed: {}", e))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let host_ip = actual_ip.to_string();

        let mut sec_bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut sec_bytes);
        let secret = hex_lower(&sec_bytes);

        let state = Arc::new(Mutex::new(LanState {
            secret,
            host_ip: host_ip.clone(),
            port,
            expires_at: Instant::now() + Duration::from_secs(SESSION_TTL_SECS),
            active_theme,
            active_params,
            themes_dir,
            challenges: HashMap::new(),
            sessions: HashMap::new(),
            ip_fails: HashMap::new(),
            global_fails: 0,
        }));

        let stop = Arc::new(AtomicBool::new(false));
        let (handoff_tx, handoff_rx) = mpsc::channel();

        let stop_c = stop.clone();
        let state_c = state.clone();
        let handle = std::thread::Builder::new()
            .name("diyardesk-lansync".into())
            .spawn(move || {
                accept_loop(listener, stop_c, state_c, handoff_tx);
            })
            .map_err(|e| e.to_string())?;

        log_write(&format!(
            "LAN Sync v4 (AES-256-GCM) listening on http://{}:{}",
            host_ip, port
        ));
        Ok((
            Self {
                stop,
                state,
                port,
                accept_thread: Mutex::new(Some(handle)),
            },
            handoff_rx,
        ))
    }

    pub fn update_active_theme(&self, theme: &str, params: Value) {
        if let Ok(mut st) = self.state.lock() {
            st.active_theme = theme.to_string();
            st.active_params = params;
        }
    }

    pub fn snapshot(&self) -> LanSyncSnapshot {
        let running = !self.stop.load(Ordering::Relaxed);
        if let Ok(st) = self.state.lock() {
            let rem = st
                .expires_at
                .saturating_duration_since(Instant::now())
                .as_secs();
            let active = running && rem > 0 && st.global_fails < MAX_GLOBAL_FAILS;
            let url = format!("http://{}:{}", st.host_ip, st.port);
            let pair_uri = format!(
                "diyardesk://pair?host={}&port={}&secret={}&v={}",
                st.host_ip, st.port, st.secret, LAN_PROTOCOL_VERSION
            );
            LanSyncSnapshot {
                active,
                url,
                // Matches Linux/Android v4: `pin` carries the 128-bit hex pairing secret.
                pin: st.secret.clone(),
                secret: st.secret.clone(),
                pair_uri,
                remaining_secs: rem,
            }
        } else {
            LanSyncSnapshot {
                active: false,
                url: String::new(),
                pin: String::new(),
                secret: String::new(),
                pair_uri: String::new(),
                remaining_secs: 0,
            }
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let handle = self.accept_thread.lock().ok().and_then(|mut g| g.take());
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

impl Drop for LanSyncServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn detect_lan_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        // TEST-NET-1 documentation IP (no packets sent; selects primary LAN routing interface).
        if sock.connect("192.0.2.1:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if let IpAddr::V4(v4) = addr.ip() {
                    if !v4.is_loopback() && !v4.is_unspecified() {
                        return v4.to_string();
                    }
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

fn accept_loop(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<LanState>>,
    handoff_tx: mpsc::Sender<LanHandoffPayload>,
) {
    let active_conns = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Relaxed) {
        let expired = state
            .lock()
            .map(|st| Instant::now() >= st.expires_at)
            .unwrap_or(true);
        if expired {
            stop.store(true, Ordering::SeqCst);
            break;
        }
        match listener.accept() {
            Ok((mut stream, addr)) => {
                if active_conns.load(Ordering::Acquire) >= MAX_CONCURRENT_CONNS {
                    write_json_resp(&mut stream, 503, &json!({ "error": "server busy" }));
                    continue;
                }
                active_conns.fetch_add(1, Ordering::AcqRel);
                let guard = ConnGuard(active_conns.clone());
                let st_c = state.clone();
                let tx_c = handoff_tx.clone();
                let ip = addr.ip().to_string();
                let spawned = std::thread::Builder::new()
                    .name("diyardesk-lan-conn".into())
                    .spawn(move || {
                        let _g = guard;
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        handle_http_conn(&mut stream, &ip, &st_c, &tx_c);
                    });
                if spawned.is_err() {
                    let _ = spawned;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(120));
            }
        }
    }
    log_write("LAN Sync v4 stopped");
}

fn handle_http_conn(
    stream: &mut TcpStream,
    peer_ip: &str,
    state: &Arc<Mutex<LanState>>,
    handoff_tx: &mpsc::Sender<LanHandoffPayload>,
) {
    let deadline = Instant::now() + CONN_TOTAL_DEADLINE;
    let (method, raw_path, headers, body) = match read_bounded_http(stream, deadline) {
        Ok(req) => req,
        Err((code, msg)) => {
            write_json_resp(stream, code, &json!({ "error": msg }));
            return;
        }
    };

    if raw_path.contains('?') {
        write_json_resp(stream, 400, &json!({ "error": "unexpected query string" }));
        return;
    }

    if method == "GET" && raw_path == "/pair/challenge" {
        let mut nonce = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut nonce);
        let nonce_hex = hex_lower(&nonce);
        let res = state.lock().map(|mut st| {
            let now = Instant::now();
            if st.is_locked_out(peer_ip, now) {
                return Err(410u16);
            }
            st.challenges
                .retain(|_, t| t.elapsed() < Duration::from_secs(CHALLENGE_TTL_SECS));
            while st.challenges.len() >= MAX_PENDING_NONCES {
                if let Some(oldest) = st
                    .challenges
                    .iter()
                    .min_by_key(|(_, t)| *t)
                    .map(|(k, _)| k.clone())
                {
                    st.challenges.remove(&oldest);
                } else {
                    break;
                }
            }
            st.challenges.insert(nonce_hex.clone(), now);
            Ok(())
        });
        match res {
            Ok(Ok(())) => write_json_resp(
                stream,
                200,
                &json!({ "v": LAN_PROTOCOL_VERSION, "nonce": nonce_hex }),
            ),
            Ok(Err(410)) => {
                write_json_resp(stream, 410, &json!({ "error": "pairing session expired" }));
            }
            _ => write_json_resp(stream, 500, &json!({ "error": "internal error" })),
        }
        return;
    }

    if method == "POST" && raw_path == "/pair/auth" {
        if body.is_empty() || body.len() > MAX_AUTH_BODY_BYTES {
            write_json_resp(stream, 400, &json!({ "error": "invalid payload size" }));
            return;
        }
        let Ok(req) = serde_json::from_slice::<Value>(&body) else {
            write_json_resp(stream, 400, &json!({ "error": "invalid json" }));
            return;
        };
        let Some(obj) = req.as_object() else {
            write_json_resp(stream, 400, &json!({ "error": "invalid json" }));
            return;
        };
        let nonce = obj.get("nonce").and_then(|v| v.as_str()).unwrap_or("");
        let client_nonce = obj
            .get("clientNonce")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let proof = obj.get("proof").and_then(|v| v.as_str()).unwrap_or("");

        let result = state.lock().map(|mut st| {
            let now = Instant::now();
            if st.is_locked_out(peer_ip, now) {
                return Err((410u16, "pairing session expired"));
            }
            if !is_hex_len(nonce, 16, 64)
                || !is_hex_len(client_nonce, 16, 64)
                || !is_hex_len(proof, 64, 64)
            {
                st.record_failure(peer_ip);
                return Err((403u16, "invalid pairing proof"));
            }
            let valid_nonce = st
                .challenges
                .remove(nonce)
                .map(|t| t.elapsed() < Duration::from_secs(CHALLENGE_TTL_SECS))
                .unwrap_or(false);
            if !valid_nonce {
                st.record_failure(peer_ip);
                return Err((403u16, "invalid or expired challenge"));
            }
            let expected = compute_auth_proof(&st.secret, nonce, client_nonce);
            if !const_time_eq(expected.as_bytes(), proof.to_ascii_lowercase().as_bytes()) {
                st.record_failure(peer_ip);
                return Err((403u16, "invalid pairing proof"));
            }

            let (mac_key, enc_key) = derive_session_keys(&st.secret, nonce, client_nonce);
            st.sessions.retain(|_, s| now < s.expires_at);
            while st.sessions.len() >= MAX_ACTIVE_SESSIONS {
                if let Some(oldest_sid) = st
                    .sessions
                    .iter()
                    .min_by_key(|(_, s)| s.expires_at)
                    .map(|(k, _)| k.clone())
                {
                    st.sessions.remove(&oldest_sid);
                } else {
                    break;
                }
            }
            let mut sid_bytes = [0u8; 16];
            rand::thread_rng().fill_bytes(&mut sid_bytes);
            let session_id = hex_lower(&sid_bytes);
            let expires_at = st.expires_at;
            st.sessions.insert(
                session_id.clone(),
                LanSession {
                    mac_key,
                    enc_key,
                    expires_at,
                    seen_nonces: HashMap::new(),
                },
            );
            let rem = expires_at.saturating_duration_since(now).as_secs();
            Ok((session_id, enc_key, rem))
        });

        match result {
            Ok(Ok((session_id, enc_key, rem))) => {
                let pt = json!({
                    "ok": true,
                    "v": LAN_PROTOCOL_VERSION,
                    "sessionId": session_id,
                    "expiresIn": rem
                })
                .to_string();
                let aad = auth_resp_aad(nonce, client_nonce);
                write_encrypted_resp(stream, 200, &enc_key, pt.as_bytes(), aad.as_bytes(), None);
            }
            Ok(Err((code, msg))) => write_json_resp(stream, code, &json!({ "error": msg })),
            Err(_) => write_json_resp(stream, 500, &json!({ "error": "internal error" })),
        }
        return;
    }

    // All remaining endpoints require valid LAN Sync v4 signed headers + AES-256-GCM payloads.
    let verified = match verify_signed(&method, &raw_path, &body, &headers, peer_ip, state) {
        Ok(ctx) => ctx,
        Err(code) => {
            let msg = if code == 410 {
                "pairing session expired"
            } else {
                "invalid or expired session signature"
            };
            write_json_resp(stream, code, &json!({ "error": msg }));
            return;
        }
    };
    let req_aad_bytes = req_aad(
        &method,
        &raw_path,
        &verified.session_id,
        &verified.ts_str,
        &verified.req_nonce,
    );
    let resp_aad_bytes = resp_aad(
        &method,
        &raw_path,
        &verified.session_id,
        &verified.ts_str,
        &verified.req_nonce,
    );

    if method == "GET" && raw_path == "/pair/info" {
        let payload = state
            .lock()
            .map(|st| {
                let custom_themes: Vec<Value> = load_custom_themes(&st.themes_dir)
                    .into_iter()
                    .filter_map(|t| {
                        let id = t.get("id")?.as_str()?;
                        if id.is_empty() {
                            return None;
                        }
                        Some(json!({
                            "id": id,
                            "name": t.get("name").and_then(|v| v.as_str()).unwrap_or(id),
                            "desc": t.get("desc").and_then(|v| v.as_str()).unwrap_or(""),
                        }))
                    })
                    .collect();
                json!({
                    "app": "DiyarDesk",
                    "version": crate::APP_VERSION,
                    "activeTheme": st.active_theme,
                    "params": st.active_params,
                    "customThemes": custom_themes,
                })
            })
            .unwrap_or_else(|_| json!({}));
        let pt = payload.to_string();
        write_encrypted_resp(
            stream,
            200,
            &verified.enc_key,
            pt.as_bytes(),
            resp_aad_bytes.as_bytes(),
            None,
        );
        return;
    }

    if method == "POST" && raw_path == "/pair/handoff" {
        if body.is_empty() {
            write_json_resp(stream, 400, &json!({ "error": "invalid payload size" }));
            return;
        }
        let enc_hdr = headers
            .get(&LAN_ENC_HEADER.to_ascii_lowercase())
            .map(|s| s.as_str())
            .unwrap_or("");
        if enc_hdr != LAN_ENC_VALUE {
            write_json_resp(stream, 403, &json!({ "error": "encryption required" }));
            return;
        }
        let Ok(plain_body) = aead_open(&verified.enc_key, &body, req_aad_bytes.as_bytes()) else {
            if let Ok(mut st) = state.lock() {
                st.record_failure(peer_ip);
            }
            write_json_resp(stream, 403, &json!({ "error": "decryption failed" }));
            return;
        };
        if plain_body.is_empty() || plain_body.len() > MAX_HANDOFF_BYTES {
            write_json_resp(stream, 400, &json!({ "error": "invalid payload size" }));
            return;
        }
        let Ok(req) = serde_json::from_slice::<Value>(&plain_body) else {
            write_json_resp(stream, 400, &json!({ "error": "invalid json" }));
            return;
        };
        let Some(obj) = req.as_object() else {
            write_json_resp(stream, 400, &json!({ "error": "invalid json" }));
            return;
        };
        let active_theme = obj
            .get("activeTheme")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if active_theme.is_empty() {
            write_json_resp(stream, 400, &json!({ "error": "missing activeTheme" }));
            return;
        }
        let mut params = serde_json::Map::new();
        if let Some(raw_params) = obj.get("params").and_then(|v| v.as_object()) {
            for (k, v) in raw_params {
                if !DEVICE_LOCAL_PARAMS.contains(&k.as_str())
                    && (v.is_string() || v.is_number() || v.is_boolean())
                {
                    params.insert(k.clone(), v.clone());
                }
            }
        }
        let _ = handoff_tx.send(LanHandoffPayload {
            active_theme,
            params,
        });
        write_encrypted_resp(
            stream,
            200,
            &verified.enc_key,
            br#"{"ok":true}"#,
            resp_aad_bytes.as_bytes(),
            None,
        );
        return;
    }

    if method == "GET" && raw_path.starts_with("/pair/theme/") && raw_path.ends_with(".deskland") {
        let tid = &raw_path["/pair/theme/".len()..raw_path.len() - ".deskland".len()];
        let themes_dir = state.lock().ok().map(|st| st.themes_dir.clone());
        if let Some(base_dir) = themes_dir {
            if let Ok(zip_bytes) = build_theme_deskland_bytes(&base_dir, tid) {
                let disp = format!("attachment; filename=\"{}.deskland\"", tid);
                write_encrypted_resp(
                    stream,
                    200,
                    &verified.enc_key,
                    &zip_bytes,
                    resp_aad_bytes.as_bytes(),
                    Some(("Content-Disposition", &disp)),
                );
                return;
            }
        }
        write_json_resp(stream, 404, &json!({ "error": "theme not found" }));
        return;
    }

    write_json_resp(stream, 404, &json!({ "error": "not found" }));
}

struct VerifiedRequest {
    session_id: String,
    ts_str: String,
    req_nonce: String,
    enc_key: [u8; 32],
}

fn verify_signed(
    method: &str,
    path: &str,
    body: &[u8],
    headers: &HashMap<String, String>,
    peer_ip: &str,
    state: &Arc<Mutex<LanState>>,
) -> Result<VerifiedRequest, u16> {
    let body_hash = sha256_hex(body);
    let mut st = state.lock().map_err(|_| 403u16)?;
    let now = Instant::now();
    if st.is_locked_out(peer_ip, now) {
        return Err(410);
    }

    let (Some(session_id), Some(ts_str), Some(req_nonce), Some(sig_hex)) = (
        headers.get("x-diyar-session"),
        headers.get("x-diyar-ts"),
        headers.get("x-diyar-reqnonce"),
        headers.get("x-diyar-sig"),
    ) else {
        st.record_failure(peer_ip);
        return Err(403);
    };

    if !is_hex_len(req_nonce, 16, 64) || !is_hex_len(sig_hex, 64, 64) {
        st.record_failure(peer_ip);
        return Err(403);
    }
    let Ok(ts_val) = ts_str.trim().parse::<i64>() else {
        st.record_failure(peer_ip);
        return Err(403);
    };
    let now_unix = unix_secs() as i64;
    if now_unix.abs_diff(ts_val) > MAX_CLOCK_SKEW_SECS as u64 {
        st.record_failure(peer_ip);
        return Err(403);
    }

    let Some(sess) = st.sessions.get_mut(session_id.as_str()) else {
        st.record_failure(peer_ip);
        return Err(403);
    };
    if now >= sess.expires_at {
        st.record_failure(peer_ip);
        return Err(403);
    }

    sess.seen_nonces.retain(|_, &mut exp| exp > now_unix);
    let nonce_low = req_nonce.to_ascii_lowercase();
    if sess.seen_nonces.contains_key(&nonce_low) {
        st.record_failure(peer_ip);
        return Err(403);
    }

    let canonical = format!(
        "{}\n{}\n{}\n{}\n{}",
        method,
        path,
        ts_str.trim(),
        req_nonce,
        body_hash
    );
    let expected = hmac_sha256_hex(&sess.mac_key, canonical.as_bytes());
    if !const_time_eq(expected.as_bytes(), sig_hex.to_ascii_lowercase().as_bytes()) {
        st.record_failure(peer_ip);
        return Err(403);
    }

    // Evict only the single earliest-expiring nonce when saturated (never clear the whole set).
    while sess.seen_nonces.len() >= MAX_SEEN_REQ_NONCES {
        if let Some(earliest) = sess
            .seen_nonces
            .iter()
            .min_by_key(|(_, exp)| **exp)
            .map(|(k, _)| k.clone())
        {
            sess.seen_nonces.remove(&earliest);
        } else {
            break;
        }
    }
    sess.seen_nonces
        .insert(nonce_low, ts_val.saturating_add(MAX_CLOCK_SKEW_SECS));
    Ok(VerifiedRequest {
        session_id: session_id.clone(),
        ts_str: ts_str.trim().to_string(),
        req_nonce: req_nonce.clone(),
        enc_key: sess.enc_key,
    })
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex_lower(&hasher.finalize())
}

pub fn hmac_sha256_bytes(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key");
    mac.update(msg);
    let out = mac.finalize().into_bytes();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    arr
}

pub fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String {
    hex_lower(&hmac_sha256_bytes(key, msg))
}

pub fn compute_auth_proof(secret: &str, nonce: &str, client_nonce: &str) -> String {
    let key = format!("diyardesk-lan-v4:{}", secret.trim().to_ascii_lowercase());
    hmac_sha256_hex(
        key.as_bytes(),
        format!("{}:{}", nonce, client_nonce).as_bytes(),
    )
}

/// Derives domain-separated `(mac_key, enc_key)` from the pairing secret and challenge nonces.
pub fn derive_session_keys(secret: &str, nonce: &str, client_nonce: &str) -> ([u8; 32], [u8; 32]) {
    let key = format!("diyardesk-lan-v4:{}", secret.trim().to_ascii_lowercase());
    let mac_key = hmac_sha256_bytes(
        key.as_bytes(),
        format!("mac:{}:{}", nonce, client_nonce).as_bytes(),
    );
    let enc_key = hmac_sha256_bytes(
        key.as_bytes(),
        format!("enc:{}:{}", nonce, client_nonce).as_bytes(),
    );
    (mac_key, enc_key)
}

pub fn auth_resp_aad(nonce: &str, client_nonce: &str) -> String {
    format!("diyardesk-lan-v4\nAUTH_RESP\n{}\n{}", nonce, client_nonce)
}

pub fn req_aad(method: &str, path: &str, session_id: &str, ts: &str, req_nonce: &str) -> String {
    format!(
        "diyardesk-lan-v4\nREQ\n{}\n{}\n{}\n{}\n{}",
        method, path, session_id, ts, req_nonce
    )
}

pub fn resp_aad(method: &str, path: &str, session_id: &str, ts: &str, req_nonce: &str) -> String {
    format!(
        "diyardesk-lan-v4\nRESP\n{}\n{}\n{}\n{}\n{}",
        method, path, session_id, ts, req_nonce
    )
}

struct BcryptAlgGuard(BCRYPT_ALG_HANDLE);
impl Drop for BcryptAlgGuard {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = BCryptCloseAlgorithmProvider(self.0, 0);
            }
        }
    }
}

struct BcryptKeyGuard(BCRYPT_KEY_HANDLE);
impl Drop for BcryptKeyGuard {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = BCryptDestroyKey(self.0);
            }
        }
    }
}

fn open_aes_gcm_key(key: &[u8; 32]) -> Result<(BcryptAlgGuard, BcryptKeyGuard), String> {
    let mut alg = BCRYPT_ALG_HANDLE::default();
    let status = unsafe {
        BCryptOpenAlgorithmProvider(
            &mut alg,
            BCRYPT_AES_ALGORITHM,
            PCWSTR::null(),
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        )
    };
    if status.is_err() {
        return Err(format!("BCryptOpenAlgorithmProvider failed: {status:?}"));
    }
    let alg_guard = BcryptAlgGuard(alg);

    let mode_utf16: Vec<u16> = "ChainingModeGCM\0".encode_utf16().collect();
    let mode_bytes = unsafe {
        std::slice::from_raw_parts(mode_utf16.as_ptr() as *const u8, mode_utf16.len() * 2)
    };
    let status = unsafe { BCryptSetProperty(alg.into(), BCRYPT_CHAINING_MODE, mode_bytes, 0) };
    if status.is_err() {
        return Err(format!("BCryptSetProperty(GCM) failed: {status:?}"));
    }

    let mut kh = BCRYPT_KEY_HANDLE::default();
    let status = unsafe { BCryptGenerateSymmetricKey(alg, &mut kh, None, key, 0) };
    if status.is_err() {
        return Err(format!("BCryptGenerateSymmetricKey failed: {status:?}"));
    }
    Ok((alg_guard, BcryptKeyGuard(kh)))
}

/// Encrypts `plaintext` with AES-256-GCM using a fresh random 12-byte IV.
/// Wire format: `IV (12B) || CIPHERTEXT || TAG (16B)`.
pub fn aead_seal(key: &[u8; 32], plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    let mut iv = [0u8; GCM_IV_BYTES];
    rand::thread_rng().fill_bytes(&mut iv);
    aead_seal_with_iv(key, &iv, plaintext, aad)
}

pub fn aead_seal_with_iv(
    key: &[u8; 32],
    iv: &[u8; GCM_IV_BYTES],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, String> {
    let (_alg, kh) = open_aes_gcm_key(key)?;
    let mut iv_buf = *iv;
    let mut tag = [0u8; GCM_TAG_BYTES];
    let mut aad_copy = aad.to_vec();
    let mut info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
        pbNonce: iv_buf.as_mut_ptr(),
        cbNonce: iv_buf.len() as u32,
        pbAuthData: if aad_copy.is_empty() {
            std::ptr::null_mut()
        } else {
            aad_copy.as_mut_ptr()
        },
        cbAuthData: aad_copy.len() as u32,
        pbTag: tag.as_mut_ptr(),
        cbTag: tag.len() as u32,
        ..Default::default()
    };
    let mut ct = vec![0u8; plaintext.len()];
    let mut out_len = 0u32;
    let status = unsafe {
        BCryptEncrypt(
            kh.0,
            Some(plaintext),
            Some(&mut info as *mut _ as *const _),
            None,
            Some(&mut ct),
            &mut out_len,
            BCRYPT_FLAGS(0),
        )
    };
    if status.is_err() {
        return Err(format!("BCryptEncrypt(GCM) failed: {status:?}"));
    }
    ct.truncate(out_len as usize);
    let mut out = Vec::with_capacity(GCM_IV_BYTES + ct.len() + GCM_TAG_BYTES);
    out.extend_from_slice(iv);
    out.extend_from_slice(&ct);
    out.extend_from_slice(&tag);
    Ok(out)
}

/// Decrypts `IV (12B) || CIPHERTEXT || TAG (16B)` using AES-256-GCM and verifies the 128-bit tag.
pub fn aead_open(key: &[u8; 32], wire: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    if wire.len() < GCM_OVERHEAD_BYTES {
        return Err("ciphertext too short".into());
    }
    let (_alg, kh) = open_aes_gcm_key(key)?;
    let mut iv_buf = [0u8; GCM_IV_BYTES];
    iv_buf.copy_from_slice(&wire[..GCM_IV_BYTES]);
    let ct_end = wire.len() - GCM_TAG_BYTES;
    let ct = &wire[GCM_IV_BYTES..ct_end];
    let mut tag = [0u8; GCM_TAG_BYTES];
    tag.copy_from_slice(&wire[ct_end..]);
    let mut aad_copy = aad.to_vec();
    let mut info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
        pbNonce: iv_buf.as_mut_ptr(),
        cbNonce: iv_buf.len() as u32,
        pbAuthData: if aad_copy.is_empty() {
            std::ptr::null_mut()
        } else {
            aad_copy.as_mut_ptr()
        },
        cbAuthData: aad_copy.len() as u32,
        pbTag: tag.as_mut_ptr(),
        cbTag: tag.len() as u32,
        ..Default::default()
    };
    let mut pt = vec![0u8; ct.len()];
    let mut out_len = 0u32;
    let status = unsafe {
        BCryptDecrypt(
            kh.0,
            Some(ct),
            Some(&mut info as *mut _ as *const _),
            None,
            Some(&mut pt),
            &mut out_len,
            BCRYPT_FLAGS(0),
        )
    };
    if status.is_err() {
        return Err(format!("BCryptDecrypt(GCM) failed: {status:?}"));
    }
    pt.truncate(out_len as usize);
    Ok(pt)
}

pub fn sign_request(
    method: &str,
    path: &str,
    ts: i64,
    req_nonce: &str,
    body: &[u8],
    session_key: &[u8; 32],
) -> String {
    let body_hash = sha256_hex(body);
    let canonical = format!("{}\n{}\n{}\n{}\n{}", method, path, ts, req_nonce, body_hash);
    hmac_sha256_hex(session_key, canonical.as_bytes())
}

fn is_hex_len(s: &str, min_len: usize, max_len: usize) -> bool {
    let len = s.len();
    len >= min_len && len <= max_len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn const_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

type ParsedHttpRequest = (String, String, HashMap<String, String>, Vec<u8>);

fn set_remaining_read_timeout(
    stream: &TcpStream,
    deadline: Instant,
) -> Result<(), (u16, &'static str)> {
    let rem = deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or((408u16, "request timeout"))?;
    let _ = stream.set_read_timeout(Some(rem));
    Ok(())
}

fn read_bounded_http(
    stream: &mut TcpStream,
    deadline: Instant,
) -> Result<ParsedHttpRequest, (u16, &'static str)> {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        set_remaining_read_timeout(stream, deadline)?;
        let n = stream
            .read(&mut tmp)
            .map_err(|_| (408u16, "read timeout"))?;
        if n == 0 {
            return Err((400, "empty request"));
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err((400, "headers too large"));
        }
    };

    let head_str = std::str::from_utf8(&buf[..header_end - 4])
        .map_err(|_| (400u16, "invalid header encoding"))?;
    let mut lines = head_str.split("\r\n");
    let first = lines.next().ok_or((400u16, "missing request line"))?;
    let mut parts = first.split_whitespace();
    let method = parts
        .next()
        .ok_or((400u16, "missing method"))?
        .to_uppercase();
    let path = parts.next().ok_or((400u16, "missing path"))?.to_string();
    if path.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err((400, "invalid path"));
    }

    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            return Err((400, "malformed header"));
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if key.is_empty()
            || key.bytes().any(|b| b <= 0x20 || b == 0x7f)
            || val.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err((400, "malformed header"));
        }
        if key == "content-length" && headers.contains_key("content-length") {
            return Err((400, "duplicate content-length"));
        }
        headers.insert(key, val.to_string());
    }

    if headers.contains_key("transfer-encoding") {
        return Err((400, "chunked encoding unsupported"));
    }

    let max_body = if path == "/pair/auth" {
        MAX_AUTH_BODY_BYTES
    } else {
        MAX_HANDOFF_WIRE_BYTES
    };
    let content_len: usize = match headers.get("content-length") {
        None => 0,
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| (400u16, "invalid content-length"))?,
    };
    if content_len > max_body {
        return Err((413, "payload too large"));
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        set_remaining_read_timeout(stream, deadline)?;
        let n = stream
            .read(&mut tmp)
            .map_err(|_| (408u16, "read timeout"))?;
        if n == 0 {
            return Err((400, "incomplete request body"));
        }
        body.extend_from_slice(&tmp[..n]);
        if body.len() > max_body {
            return Err((413, "payload too large"));
        }
    }
    body.truncate(content_len);
    Ok((method, path, headers, body))
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn write_encrypted_resp(
    stream: &mut TcpStream,
    code: u16,
    enc_key: &[u8; 32],
    plaintext: &[u8],
    aad: &[u8],
    extra_header: Option<(&str, &str)>,
) {
    let Ok(wire) = aead_seal(enc_key, plaintext, aad) else {
        write_json_resp(stream, 500, &json!({ "error": "encryption failed" }));
        return;
    };
    write_binary_resp(
        stream,
        code,
        "application/octet-stream",
        &wire,
        extra_header,
        Some((LAN_ENC_HEADER, LAN_ENC_VALUE)),
    );
}

fn write_json_resp(stream: &mut TcpStream, code: u16, body: &Value) {
    let bytes = body.to_string().into_bytes();
    write_binary_resp(
        stream,
        code,
        "application/json; charset=utf-8",
        &bytes,
        None,
        None,
    );
}

fn write_binary_resp(
    stream: &mut TcpStream,
    code: u16,
    content_type: &str,
    body: &[u8],
    extra_header: Option<(&str, &str)>,
    enc_header: Option<(&str, &str)>,
) {
    let status = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        410 => "Gone",
        413 => "Payload Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        code,
        status,
        content_type,
        body.len()
    );
    if let Some((k, v)) = enc_header {
        head.push_str(&format!("{}: {}\r\n", k, v));
    }
    if let Some((k, v)) = extra_header {
        head.push_str(&format!("{}: {}\r\n", k, v));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

/// Validates a custom theme ID and packs its directory into an in-memory `.deskland` ZIP,
/// enforcing canonical containment, symlink skipping, file count, and total size limits.
pub(crate) fn build_theme_deskland_bytes(
    themes_dir: &Path,
    theme_id: &str,
) -> Result<Vec<u8>, String> {
    if !theme_id.starts_with("custom-")
        || theme_id.contains("..")
        || theme_id.contains('/')
        || theme_id.contains('\\')
        || theme_id.chars().any(|c| c.is_control() || c == '"')
    {
        return Err("invalid custom theme id".into());
    }
    let mut comps = Path::new(theme_id).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => return Err("invalid custom theme id".into()),
    }

    let base_canon = themes_dir.canonicalize().map_err(|e| e.to_string())?;
    let theme_dir = base_canon.join(theme_id);
    let theme_canon = theme_dir.canonicalize().map_err(|e| e.to_string())?;
    if !theme_canon.starts_with(&base_canon) || !theme_canon.is_dir() {
        return Err("theme not found".into());
    }

    let mut cursor = std::io::Cursor::new(Vec::new());
    let mut total_bytes: u64 = 0;
    let mut file_count: usize = 0;
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        fn add_rec(
            base: &Path,
            cur: &Path,
            zip: &mut zip::ZipWriter<&mut std::io::Cursor<Vec<u8>>>,
            opts: zip::write::SimpleFileOptions,
            total_bytes: &mut u64,
            file_count: &mut usize,
        ) -> Result<(), String> {
            let mut entries: Vec<_> = fs::read_dir(cur)
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let p = entry.path();
                let meta = fs::symlink_metadata(&p).map_err(|e| e.to_string())?;
                if meta.file_type().is_symlink() {
                    continue;
                }
                let resolved = p.canonicalize().map_err(|e| e.to_string())?;
                if !resolved.starts_with(base) {
                    continue;
                }
                if resolved.is_dir() {
                    add_rec(base, &resolved, zip, opts, total_bytes, file_count)?;
                } else if resolved.is_file() {
                    *file_count += 1;
                    if *file_count > MAX_ARCHIVE_FILES {
                        return Err("theme exceeds file limit".into());
                    }
                    let size = resolved.metadata().map_err(|e| e.to_string())?.len();
                    *total_bytes = total_bytes
                        .checked_add(size)
                        .ok_or_else(|| "theme size overflow".to_string())?;
                    if *total_bytes > MAX_ARCHIVE_BYTES {
                        return Err("theme exceeds maximum transfer size".into());
                    }
                    let rel = resolved
                        .strip_prefix(base)
                        .map_err(|e| e.to_string())?
                        .to_string_lossy()
                        .replace('\\', "/");
                    let bytes = fs::read(&resolved).map_err(|e| e.to_string())?;
                    zip.start_file(rel, opts).map_err(|e| e.to_string())?;
                    zip.write_all(&bytes).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        }
        add_rec(
            &theme_canon,
            &theme_canon,
            &mut zip,
            opts,
            &mut total_bytes,
            &mut file_count,
        )?;
        zip.finish().map_err(|e| e.to_string())?;
    }
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http_call_bytes(port: u16, req: &[u8]) -> (u16, String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(req).unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).unwrap();
        let split = find_subslice(&resp, b"\r\n\r\n").unwrap_or(resp.len());
        let head = String::from_utf8_lossy(&resp[..split]).to_string();
        let status: u16 = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        let body = if split + 4 <= resp.len() {
            resp[split + 4..].to_vec()
        } else {
            Vec::new()
        };
        (status, head, body)
    }

    #[test]
    fn canonical_v4_aead_vector_round_trips_and_detects_tampering() {
        let secret = "0123456789abcdef0123456789abcdef";
        let nonce = "aabbccddeeff00112233445566778899";
        let client_nonce = "0102030405060708090a0b0c0d0e0f10";
        let (mac_key, enc_key) = derive_session_keys(secret, nonce, client_nonce);
        assert_ne!(mac_key, enc_key);
        let iv: [u8; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let aad = auth_resp_aad(nonce, client_nonce);
        let pt = br#"{"ok":true,"v":4}"#;
        let wire = aead_seal_with_iv(&enc_key, &iv, pt, aad.as_bytes()).expect("seal");
        assert_eq!(wire.len(), 12 + pt.len() + 16);
        assert_eq!(aead_open(&enc_key, &wire, aad.as_bytes()).unwrap(), pt);
        // Wrong AAD and bit-flip must both fail closed.
        assert!(aead_open(&enc_key, &wire, b"wrong-aad").is_err());
        let mut flipped = wire.clone();
        flipped[15] ^= 1;
        assert!(aead_open(&enc_key, &flipped, aad.as_bytes()).is_err());
        println!(
            "VEC_V4 mac={} enc={} wire={}",
            hex_lower(&mac_key),
            hex_lower(&enc_key),
            hex_lower(&wire)
        );
    }

    #[test]
    fn lan_sync_v4_encrypts_session_and_filters_handoff() {
        let (srv, rx) = LanSyncServer::start_loopback(
            "papercut".into(),
            json!({ "speed": 1.0 }),
            std::env::temp_dir(),
        )
        .expect("start lan sync");
        let snap = srv.snapshot();
        assert!(snap.active);
        assert_eq!(snap.secret.len(), 32);
        assert_eq!(snap.pin, snap.secret);
        assert!(snap.pair_uri.starts_with("diyardesk://pair?host="));
        assert!(snap.pair_uri.contains(&format!("&secret={}", snap.secret)));
        assert!(snap.pair_uri.contains("&v=4"));
        assert!(!snap.pair_uri.contains("&pin="));
        let port = srv.port();

        // 1. Unauthenticated /pair/info is rejected (403).
        let (code, _, _) =
            http_call_bytes(port, b"GET /pair/info HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(code, 403);

        // 2. Query string is rejected (400).
        let (code, _, _) = http_call_bytes(
            port,
            b"GET /pair/challenge?foo=bar HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(code, 400);

        // 3. Challenge + v4 auth proof -> encrypted auth response containing sessionId.
        let (code, _, body) = http_call_bytes(
            port,
            b"GET /pair/challenge HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(code, 200);
        let chal: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(chal["v"], 4);
        let nonce = chal["nonce"].as_str().unwrap();
        let client_nonce = "0123456789abcdef0123456789abcdef";
        let proof = compute_auth_proof(&snap.secret, nonce, client_nonce);
        let auth_body =
            json!({ "nonce": nonce, "clientNonce": client_nonce, "proof": proof }).to_string();
        let auth_req = format!(
            "POST /pair/auth HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            auth_body.len(),
            auth_body
        );
        let (code, head, wire) = http_call_bytes(port, auth_req.as_bytes());
        assert_eq!(code, 200);
        assert!(head.contains("X-Diyar-Enc: aes256gcm-v4"));
        assert!(serde_json::from_slice::<Value>(&wire).is_err());
        let (mac_key, enc_key) = derive_session_keys(&snap.secret, nonce, client_nonce);
        let auth_plain = aead_open(
            &enc_key,
            &wire,
            auth_resp_aad(nonce, client_nonce).as_bytes(),
        )
        .expect("decrypt auth resp");
        let auth_v: Value = serde_json::from_slice(&auth_plain).unwrap();
        assert_eq!(auth_v["v"], 4);
        let session_id = auth_v["sessionId"].as_str().unwrap();

        // 4. Signed GET /pair/info returns AES-256-GCM encrypted payload.
        let ts = unix_secs() as i64;
        let ts_s = ts.to_string();
        let info_nonce = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let info_sig = sign_request("GET", "/pair/info", ts, info_nonce, b"", &mac_key);
        let info_req = format!(
            "GET /pair/info HTTP/1.1\r\nHost: localhost\r\nX-Diyar-Session: {}\r\nX-Diyar-Ts: {}\r\nX-Diyar-ReqNonce: {}\r\nX-Diyar-Sig: {}\r\n\r\n",
            session_id, ts, info_nonce, info_sig
        );
        let (code, head, info_wire) = http_call_bytes(port, info_req.as_bytes());
        assert_eq!(code, 200);
        assert!(head.contains("X-Diyar-Enc: aes256gcm-v4"));
        let info_plain = aead_open(
            &enc_key,
            &info_wire,
            resp_aad("GET", "/pair/info", session_id, &ts_s, info_nonce).as_bytes(),
        )
        .expect("decrypt info");
        let info_v: Value = serde_json::from_slice(&info_plain).unwrap();
        assert_eq!(info_v["activeTheme"], "papercut");
        assert!(info_v["customThemes"].is_array());

        // 5. Bearer token alone is rejected.
        let bearer_req = format!(
            "GET /pair/info HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\n\r\n",
            session_id
        );
        assert_eq!(http_call_bytes(port, bearer_req.as_bytes()).0, 403);

        // 6. Unencrypted signed POST /pair/handoff is rejected (no plaintext downgrade).
        let orig_json =
            json!({ "activeTheme": "aurora", "params": { "intensity": 0.9, "audioFile": "C:/x.mp3" } })
                .to_string();
        let plain_nonce = "dddddddddddddddddddddddddddddddd";
        let plain_sig = sign_request(
            "POST",
            "/pair/handoff",
            ts,
            plain_nonce,
            orig_json.as_bytes(),
            &mac_key,
        );
        let plain_req = format!(
            "POST /pair/handoff HTTP/1.1\r\nHost: localhost\r\nX-Diyar-Session: {}\r\nX-Diyar-Ts: {}\r\nX-Diyar-ReqNonce: {}\r\nX-Diyar-Sig: {}\r\nContent-Length: {}\r\n\r\n{}",
            session_id, ts, plain_nonce, plain_sig, orig_json.len(), orig_json
        );
        assert_eq!(http_call_bytes(port, plain_req.as_bytes()).0, 403);

        // 7. Tampered ciphertext fails HMAC verification (403).
        let ho_nonce = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let ho_wire = aead_seal(
            &enc_key,
            orig_json.as_bytes(),
            req_aad("POST", "/pair/handoff", session_id, &ts_s, ho_nonce).as_bytes(),
        )
        .unwrap();
        let ho_sig = sign_request("POST", "/pair/handoff", ts, ho_nonce, &ho_wire, &mac_key);
        let mut tampered_wire = ho_wire.clone();
        tampered_wire[14] ^= 0x55;
        let mut tampered_req = format!(
            "POST /pair/handoff HTTP/1.1\r\nHost: localhost\r\nX-Diyar-Session: {}\r\nX-Diyar-Ts: {}\r\nX-Diyar-ReqNonce: {}\r\nX-Diyar-Sig: {}\r\nX-Diyar-Enc: aes256gcm-v4\r\nContent-Length: {}\r\n\r\n",
            session_id, ts, ho_nonce, ho_sig, tampered_wire.len()
        )
        .into_bytes();
        tampered_req.extend_from_slice(&tampered_wire);
        assert_eq!(http_call_bytes(port, &tampered_req).0, 403);

        // 8. Valid encrypted + signed handoff succeeds, returns encrypted ack, and strips audioFile.
        let ok_nonce = "cccccccccccccccccccccccccccccccc";
        let ok_wire = aead_seal(
            &enc_key,
            orig_json.as_bytes(),
            req_aad("POST", "/pair/handoff", session_id, &ts_s, ok_nonce).as_bytes(),
        )
        .unwrap();
        let ok_sig = sign_request("POST", "/pair/handoff", ts, ok_nonce, &ok_wire, &mac_key);
        let mut ok_req = format!(
            "POST /pair/handoff HTTP/1.1\r\nHost: localhost\r\nX-Diyar-Session: {}\r\nX-Diyar-Ts: {}\r\nX-Diyar-ReqNonce: {}\r\nX-Diyar-Sig: {}\r\nX-Diyar-Enc: aes256gcm-v4\r\nContent-Length: {}\r\n\r\n",
            session_id, ts, ok_nonce, ok_sig, ok_wire.len()
        )
        .into_bytes();
        ok_req.extend_from_slice(&ok_wire);
        let (code, head, ack_wire) = http_call_bytes(port, &ok_req);
        assert_eq!(code, 200);
        assert!(head.contains("X-Diyar-Enc: aes256gcm-v4"));
        let ack_plain = aead_open(
            &enc_key,
            &ack_wire,
            resp_aad("POST", "/pair/handoff", session_id, &ts_s, ok_nonce).as_bytes(),
        )
        .expect("decrypt ack");
        assert_eq!(
            serde_json::from_slice::<Value>(&ack_plain).unwrap(),
            json!({ "ok": true })
        );

        let payload = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive handoff");
        assert_eq!(payload.active_theme, "aurora");
        assert_eq!(
            payload.params.get("intensity").and_then(|v| v.as_f64()),
            Some(0.9)
        );
        assert!(!payload.params.contains_key("audioFile"));

        srv.stop();
    }

    #[test]
    fn build_theme_deskland_rejects_non_custom_and_traversal() {
        let base = std::env::temp_dir().join(format!("dd_lan_zip_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("custom-ok")).unwrap();
        fs::write(base.join("custom-ok").join("main.frag"), "void main(){}").unwrap();

        assert!(build_theme_deskland_bytes(&base, "papercut").is_err());
        assert!(build_theme_deskland_bytes(&base, "custom-../etc").is_err());
        assert!(build_theme_deskland_bytes(&base, "../custom-ok").is_err());
        let bytes = build_theme_deskland_bytes(&base, "custom-ok").expect("zip custom-ok");
        assert!(!bytes.is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn http_parser_rejects_smuggling_and_malformed_requests() {
        let cases: &[(&[u8], u16)] = &[
            (b"", 400),
            (
                b"POST /pair/auth HTTP/1.1\r\nContent-Length: 2\r\nContent-Length: 5\r\n\r\n{}",
                400,
            ),
            (
                b"POST /pair/auth HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
                400,
            ),
            (b"POST /pair/auth HTTP/1.1\r\nBadHeaderNoColon\r\n\r\n", 400),
            (
                b"POST /pair/auth HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
                400,
            ),
            (
                b"POST /pair/auth HTTP/1.1\r\nContent-Length: 9999999999999999999999\r\n\r\n",
                400,
            ),
            (
                b"POST /pair/auth HTTP/1.1\r\nContent-Length: 99999\r\n\r\n{}",
                413,
            ),
            (b"GET /pair/info HTTP/1.1\r\nX-Bad: \xff\xfe\r\n\r\n", 400),
        ];

        for (raw, expected) in cases {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let payload = raw.to_vec();
            let client = std::thread::spawn(move || {
                let mut s = TcpStream::connect(addr).unwrap();
                let _ = s.write_all(&payload);
                let _ = s.shutdown(std::net::Shutdown::Write);
            });
            let (mut srv_stream, _) = listener.accept().unwrap();
            let err = read_bounded_http(&mut srv_stream, Instant::now() + Duration::from_secs(2))
                .expect_err("malformed HTTP must be rejected");
            assert_eq!(err.0, *expected, "unexpected code for {raw:?}: {err:?}");
            client.join().unwrap();
        }
    }
}
