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

type HmacSha256 = Hmac<Sha256>;

const SESSION_TTL_SECS: u64 = 600; // 10 minutes
const CHALLENGE_TTL_SECS: u64 = 60;
const MAX_CLOCK_SKEW_SECS: i64 = 120;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_AUTH_BODY_BYTES: usize = 4 * 1024;
const MAX_HANDOFF_BYTES: usize = 262_144;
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
    key: [u8; 32],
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
            "LAN Sync v3 listening on http://{}:{}",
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
                "diyardesk://pair?host={}&port={}&secret={}",
                st.host_ip, st.port, st.secret
            );
            LanSyncSnapshot {
                active,
                url,
                // Matches Linux/Android v3: `pin` carries the 128-bit hex pairing secret.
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
    log_write("LAN Sync v3 stopped");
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
            Ok(Ok(())) => write_json_resp(stream, 200, &json!({ "v": 3, "nonce": nonce_hex })),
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

            let session_key = derive_session_key(&st.secret, nonce, client_nonce);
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
                    key: session_key,
                    expires_at,
                    seen_nonces: HashMap::new(),
                },
            );
            let rem = expires_at.saturating_duration_since(now).as_secs();
            Ok((session_id, rem))
        });

        match result {
            Ok(Ok((session_id, rem))) => write_json_resp(
                stream,
                200,
                &json!({ "ok": true, "v": 3, "sessionId": session_id, "expiresIn": rem }),
            ),
            Ok(Err((code, msg))) => write_json_resp(stream, code, &json!({ "error": msg })),
            Err(_) => write_json_resp(stream, 500, &json!({ "error": "internal error" })),
        }
        return;
    }

    // All remaining endpoints require valid LAN Sync v3 signed headers over method/path/ts/nonce/bodyHash.
    if let Err(code) = verify_signed(&method, &raw_path, &body, &headers, peer_ip, state) {
        let msg = if code == 410 {
            "pairing session expired"
        } else {
            "invalid or expired session signature"
        };
        write_json_resp(stream, code, &json!({ "error": msg }));
        return;
    }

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
        write_json_resp(stream, 200, &payload);
        return;
    }

    if method == "POST" && raw_path == "/pair/handoff" {
        if body.is_empty() {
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
        write_json_resp(stream, 200, &json!({ "ok": true }));
        return;
    }

    if method == "GET" && raw_path.starts_with("/pair/theme/") && raw_path.ends_with(".deskland") {
        let tid = &raw_path["/pair/theme/".len()..raw_path.len() - ".deskland".len()];
        let themes_dir = state.lock().ok().map(|st| st.themes_dir.clone());
        if let Some(base_dir) = themes_dir {
            if let Ok(zip_bytes) = build_theme_deskland_bytes(&base_dir, tid) {
                let disp = format!("attachment; filename=\"{}.deskland\"", tid);
                write_binary_resp(
                    stream,
                    200,
                    "application/zip",
                    &zip_bytes,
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

fn verify_signed(
    method: &str,
    path: &str,
    body: &[u8],
    headers: &HashMap<String, String>,
    peer_ip: &str,
    state: &Arc<Mutex<LanState>>,
) -> Result<(), u16> {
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
    let expected = hmac_sha256_hex(&sess.key, canonical.as_bytes());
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
    Ok(())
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
    let key = format!("diyardesk-lan-v3:{}", secret.trim().to_ascii_lowercase());
    hmac_sha256_hex(
        key.as_bytes(),
        format!("{}:{}", nonce, client_nonce).as_bytes(),
    )
}

pub fn derive_session_key(secret: &str, nonce: &str, client_nonce: &str) -> [u8; 32] {
    let key = format!("diyardesk-lan-v3:{}", secret.trim().to_ascii_lowercase());
    hmac_sha256_bytes(
        key.as_bytes(),
        format!("session:{}:{}", nonce, client_nonce).as_bytes(),
    )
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
        MAX_HANDOFF_BYTES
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

fn write_json_resp(stream: &mut TcpStream, code: u16, body: &Value) {
    let bytes = body.to_string().into_bytes();
    write_binary_resp(
        stream,
        code,
        "application/json; charset=utf-8",
        &bytes,
        None,
    );
}

fn write_binary_resp(
    stream: &mut TcpStream,
    code: u16,
    content_type: &str,
    body: &[u8],
    extra_header: Option<(&str, &str)>,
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

    fn http_call(port: u16, req: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let status: u16 = resp
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        let body = resp.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        (status, body)
    }

    #[test]
    fn lan_sync_v3_matches_linux_android_contract_and_filters_handoff() {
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
        assert!(!snap.pair_uri.contains("&pin="));
        let port = srv.port();

        // 1. Unauthenticated /pair/info is rejected (403).
        let (code, _) = http_call(port, "GET /pair/info HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(code, 403);

        // 2. Query string is rejected (400).
        let (code, _) = http_call(
            port,
            "GET /pair/challenge?foo=bar HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(code, 400);

        // 3. Challenge + v3 auth proof + derived session key.
        let (code, body) = http_call(
            port,
            "GET /pair/challenge HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(code, 200);
        let chal: Value = serde_json::from_str(&body).unwrap();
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
        let (code, body) = http_call(port, &auth_req);
        assert_eq!(code, 200);
        let auth_v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(auth_v["v"], 3);
        let session_id = auth_v["sessionId"].as_str().unwrap();
        let session_key = derive_session_key(&snap.secret, nonce, client_nonce);

        // 4. Signed GET /pair/info works with v3 headers.
        let ts = unix_secs() as i64;
        let info_nonce = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let info_sig = sign_request("GET", "/pair/info", ts, info_nonce, b"", &session_key);
        let info_req = format!(
            "GET /pair/info HTTP/1.1\r\nHost: localhost\r\nX-Diyar-Session: {}\r\nX-Diyar-Ts: {}\r\nX-Diyar-ReqNonce: {}\r\nX-Diyar-Sig: {}\r\n\r\n",
            session_id, ts, info_nonce, info_sig
        );
        let (code, body) = http_call(port, &info_req);
        assert_eq!(code, 200);
        let info_v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(info_v["activeTheme"], "papercut");
        assert!(info_v["customThemes"].is_array());

        // 5. Bearer token alone is rejected (no legacy bypass).
        let bearer_req = format!(
            "GET /pair/info HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\n\r\n",
            session_id
        );
        let (code, _) = http_call(port, &bearer_req);
        assert_eq!(code, 403);

        // 6. Body tampering invalidates HMAC signature (403).
        let orig_body =
            json!({ "activeTheme": "aurora", "params": { "intensity": 0.9, "audioFile": "C:/x.mp3" } })
                .to_string();
        let ho_nonce = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let ho_sig = sign_request(
            "POST",
            "/pair/handoff",
            ts,
            ho_nonce,
            orig_body.as_bytes(),
            &session_key,
        );
        let tampered_body =
            json!({ "activeTheme": "istanbul", "params": { "intensity": 0.1 } }).to_string();
        let tampered_req = format!(
            "POST /pair/handoff HTTP/1.1\r\nHost: localhost\r\nX-Diyar-Session: {}\r\nX-Diyar-Ts: {}\r\nX-Diyar-ReqNonce: {}\r\nX-Diyar-Sig: {}\r\nContent-Length: {}\r\n\r\n{}",
            session_id, ts, ho_nonce, ho_sig, tampered_body.len(), tampered_body
        );
        let (code, _) = http_call(port, &tampered_req);
        assert_eq!(code, 403);

        // 7. Valid signed handoff delivers payload and strips device-local audioFile.
        let ok_nonce = "cccccccccccccccccccccccccccccccc";
        let ok_sig = sign_request(
            "POST",
            "/pair/handoff",
            ts,
            ok_nonce,
            orig_body.as_bytes(),
            &session_key,
        );
        let ok_req = format!(
            "POST /pair/handoff HTTP/1.1\r\nHost: localhost\r\nX-Diyar-Session: {}\r\nX-Diyar-Ts: {}\r\nX-Diyar-ReqNonce: {}\r\nX-Diyar-Sig: {}\r\nContent-Length: {}\r\n\r\n{}",
            session_id, ts, ok_nonce, ok_sig, orig_body.len(), orig_body
        );
        let (code, _) = http_call(port, &ok_req);
        assert_eq!(code, 200);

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
