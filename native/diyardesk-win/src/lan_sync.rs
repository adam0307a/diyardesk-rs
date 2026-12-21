use crate::profile::{hex_lower, log_write};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

const SESSION_TTL_SECS: u64 = 600; // 10 minutes
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_FAILS_PER_IP: u32 = 5;
const MAX_GLOBAL_FAILS: u32 = 50;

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

struct LanState {
    secret: String,
    pin: String,
    host_ip: String,
    port: u16,
    started_at: Instant,
    active_theme: String,
    active_params: Value,
    themes_dir: PathBuf,
    challenges: HashMap<String, Instant>,
    sessions: HashMap<String, Instant>,
    used_nonces: HashSet<String>,
    ip_fails: HashMap<String, u32>,
    global_fails: u32,
}

pub struct LanSyncServer {
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<LanState>>,
    port: u16,
}

impl LanSyncServer {
    /// Starts pairing, reachable from the local network. Only called when the user presses
    /// "Start pairing": listening on the network is what makes Windows Firewall ask for
    /// permission, so it must never happen at app start.
    pub fn start(
        active_theme: String,
        active_params: Value,
        themes_dir: PathBuf,
    ) -> Result<(Self, mpsc::Receiver<LanHandoffPayload>), String> {
        Self::start_on(
            Ipv4Addr::UNSPECIFIED,
            active_theme,
            active_params,
            themes_dir,
        )
    }

    /// Same server, reachable from this machine only (tests): no firewall prompt.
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
        let listener =
            TcpListener::bind((bind_ip, 0)).map_err(|e| format!("TCP bind failed: {}", e))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("set_nonblocking failed: {}", e))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let host_ip = if bind_ip.is_loopback() {
            bind_ip.to_string()
        } else {
            detect_lan_ip()
        };

        let mut sec_bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut sec_bytes);
        let secret = hex_lower(&sec_bytes);

        let mut pin_bytes = [0u8; 4];
        rand::thread_rng().fill_bytes(&mut pin_bytes);
        let pin_num = u32::from_le_bytes(pin_bytes) % 1_000_000;
        let pin = format!("{:06}", pin_num);

        let state = Arc::new(Mutex::new(LanState {
            secret,
            pin,
            host_ip: host_ip.clone(),
            port,
            started_at: Instant::now(),
            active_theme,
            active_params,
            themes_dir,
            challenges: HashMap::new(),
            sessions: HashMap::new(),
            used_nonces: HashSet::new(),
            ip_fails: HashMap::new(),
            global_fails: 0,
        }));

        let stop = Arc::new(AtomicBool::new(false));
        let (handoff_tx, handoff_rx) = mpsc::channel();

        let stop_c = stop.clone();
        let state_c = state.clone();
        std::thread::Builder::new()
            .name("diyardesk-lansync".into())
            .spawn(move || {
                accept_loop(listener, stop_c, state_c, handoff_tx);
            })
            .map_err(|e| e.to_string())?;

        log_write(&format!(
            "LAN Sync v3 listening on http://{}:{}",
            host_ip, port
        ));
        Ok((Self { stop, state, port }, handoff_rx))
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
            let elapsed = st.started_at.elapsed().as_secs();
            let rem = SESSION_TTL_SECS.saturating_sub(elapsed);
            let active = running && rem > 0;
            let url = format!("http://{}:{}", st.host_ip, st.port);
            let pair_uri = format!(
                "diyardesk://pair?v=3&host={}&port={}&pin={}&secret={}",
                st.host_ip, st.port, st.pin, st.secret
            );
            LanSyncSnapshot {
                active,
                url,
                pin: st.pin.clone(),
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
    }
}

impl Drop for LanSyncServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn detect_lan_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.starts_with("127.") && ip != "0.0.0.0" {
                    return ip;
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
    while !stop.load(Ordering::Relaxed) {
        let expired = state
            .lock()
            .map(|st| st.started_at.elapsed().as_secs() >= SESSION_TTL_SECS)
            .unwrap_or(true);
        if expired {
            stop.store(true, Ordering::SeqCst);
            break;
        }
        match listener.accept() {
            Ok((mut stream, addr)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                let ip = addr.ip().to_string();
                handle_http_conn(&mut stream, &ip, &state, &handoff_tx);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(60));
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
    let Some((method, path, headers, body)) = read_bounded_http(stream) else {
        write_json_resp(stream, 400, &json!({ "error": "bad request" }));
        return;
    };

    let clean_path = path.split('?').next().unwrap_or(&path);

    if method == "GET" && clean_path == "/pair/challenge" {
        let mut nonce = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut nonce);
        let nonce_hex = hex_lower(&nonce);
        if let Ok(mut st) = state.lock() {
            if st.challenges.len() > 64 {
                st.challenges.retain(|_, t| t.elapsed().as_secs() < 60);
            }
            st.challenges.insert(nonce_hex.clone(), Instant::now());
        }
        write_json_resp(
            stream,
            200,
            &json!({ "v": 3, "nonce": nonce_hex, "ts": unix_secs() }),
        );
        return;
    }

    if method == "POST" && clean_path == "/pair/auth" {
        let Ok(req) = serde_json::from_slice::<Value>(&body) else {
            write_json_resp(stream, 400, &json!({ "error": "invalid json" }));
            return;
        };
        let nonce = req.get("nonce").and_then(|v| v.as_str()).unwrap_or("");
        let proof = req.get("proof").and_then(|v| v.as_str()).unwrap_or("");

        let result = state.lock().map(|mut st| {
            if st.global_fails >= MAX_GLOBAL_FAILS
                || *st.ip_fails.get(peer_ip).unwrap_or(&0) >= MAX_FAILS_PER_IP
            {
                return Err((429u16, "rate limited"));
            }
            let valid_nonce = st
                .challenges
                .remove(nonce)
                .map(|t| t.elapsed().as_secs() <= 60)
                .unwrap_or(false);
            if !valid_nonce {
                *st.ip_fails.entry(peer_ip.to_string()).or_insert(0) += 1;
                st.global_fails += 1;
                return Err((401u16, "invalid or expired challenge"));
            }
            let expected = compute_hmac_hex(&st.secret, &format!("pair:{}:{}", nonce, st.pin));
            if !const_time_eq(expected.as_bytes(), proof.trim().to_lowercase().as_bytes()) {
                *st.ip_fails.entry(peer_ip.to_string()).or_insert(0) += 1;
                st.global_fails += 1;
                return Err((401u16, "authentication failed"));
            }
            let mut tok = [0u8; 24];
            rand::thread_rng().fill_bytes(&mut tok);
            let token = hex_lower(&tok);
            st.sessions.insert(token.clone(), Instant::now());
            Ok(token)
        });

        match result {
            Ok(Ok(token)) => write_json_resp(stream, 200, &json!({ "ok": true, "token": token })),
            Ok(Err((code, msg))) => write_json_resp(stream, code, &json!({ "error": msg })),
            Err(_) => write_json_resp(stream, 500, &json!({ "error": "lock error" })),
        }
        return;
    }

    // All remaining endpoints require either a valid Bearer token or valid HMAC signature headers.
    if !is_authorized(&method, clean_path, &headers, state) {
        write_json_resp(stream, 401, &json!({ "error": "unauthorized" }));
        return;
    }

    if method == "GET" && clean_path == "/pair/info" {
        let payload = state
            .lock()
            .map(|st| {
                json!({
                    "v": 3,
                    "app": "DiyarDesk",
                    "version": crate::APP_VERSION,
                    "activeTheme": st.active_theme,
                    "params": st.active_params,
                })
            })
            .unwrap_or_else(|_| json!({}));
        write_json_resp(stream, 200, &payload);
        return;
    }

    if method == "POST" && clean_path == "/pair/handoff" {
        let Ok(req) = serde_json::from_slice::<Value>(&body) else {
            write_json_resp(stream, 400, &json!({ "error": "invalid json" }));
            return;
        };
        let active_theme = req
            .get("activeTheme")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if active_theme.is_empty() {
            write_json_resp(stream, 400, &json!({ "error": "missing activeTheme" }));
            return;
        }
        let params = req
            .get("params")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        let _ = handoff_tx.send(LanHandoffPayload {
            active_theme,
            params,
        });
        write_json_resp(stream, 200, &json!({ "ok": true }));
        return;
    }

    if method == "GET"
        && clean_path.starts_with("/pair/theme/")
        && clean_path.ends_with(".deskland")
    {
        let tid = clean_path
            .trim_start_matches("/pair/theme/")
            .trim_end_matches(".deskland");
        let dir = state.lock().ok().map(|st| st.themes_dir.join(tid));
        if let Some(theme_dir) = dir {
            if theme_dir.is_dir()
                && !tid.contains("..")
                && !tid.contains('/')
                && !tid.contains('\\')
            {
                if let Ok(zip_bytes) = zip_dir_to_bytes(&theme_dir) {
                    write_binary_resp(stream, 200, "application/zip", &zip_bytes);
                    return;
                }
            }
        }
        write_json_resp(stream, 404, &json!({ "error": "theme not found" }));
        return;
    }

    write_json_resp(stream, 404, &json!({ "error": "not found" }));
}

fn is_authorized(
    method: &str,
    path: &str,
    headers: &HashMap<String, String>,
    state: &Arc<Mutex<LanState>>,
) -> bool {
    let Ok(mut st) = state.lock() else {
        return false;
    };
    if let Some(auth) = headers.get("authorization") {
        if let Some(tok) = auth.strip_prefix("Bearer ").map(|s| s.trim()) {
            if let Some(t) = st.sessions.get(tok) {
                if t.elapsed().as_secs() < SESSION_TTL_SECS {
                    return true;
                }
            }
        }
    }
    // Check signed HMAC headers: X-DiyarDesk-Ts, X-DiyarDesk-Nonce, X-DiyarDesk-Sig
    if let (Some(ts_s), Some(nonce), Some(sig)) = (
        headers.get("x-diyardesk-ts"),
        headers.get("x-diyardesk-nonce"),
        headers.get("x-diyardesk-sig"),
    ) {
        let Ok(ts) = ts_s.trim().parse::<u64>() else {
            return false;
        };
        let now = unix_secs();
        if now.abs_diff(ts) > 120 || nonce.is_empty() || st.used_nonces.contains(nonce) {
            return false;
        }
        let msg = format!("{}:{}:{}:{}", method, path, ts, nonce);
        let expected = compute_hmac_hex(&st.secret, &msg);
        if const_time_eq(expected.as_bytes(), sig.trim().to_lowercase().as_bytes()) {
            if st.used_nonces.len() > 256 {
                st.used_nonces.clear();
            }
            st.used_nonces.insert(nonce.clone());
            return true;
        }
    }
    false
}

pub fn compute_hmac_hex(secret: &str, msg: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key");
    mac.update(msg.as_bytes());
    hex_lower(&mac.finalize().into_bytes())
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

fn read_bounded_http(stream: &mut TcpStream) -> Option<ParsedHttpRequest> {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return None;
        }
    }

    let head_str = std::str::from_utf8(&buf[..header_end - 4]).ok()?;
    let mut lines = head_str.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_uppercase();
    let path = parts.next()?.to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }

    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if content_len > MAX_BODY_BYTES {
        return None;
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
        if body.len() > MAX_BODY_BYTES {
            return None;
        }
    }
    body.truncate(content_len);
    Some((method, path, headers, body))
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn write_json_resp(stream: &mut TcpStream, code: u16, body: &Value) {
    let bytes = body.to_string().into_bytes();
    write_binary_resp(stream, code, "application/json; charset=utf-8", &bytes);
}

fn write_binary_resp(stream: &mut TcpStream, code: u16, content_type: &str, body: &[u8]) {
    let status = match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        code,
        status,
        content_type,
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn zip_dir_to_bytes(dir: &std::path::Path) -> Result<Vec<u8>, String> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        fn add_rec(
            base: &std::path::Path,
            cur: &std::path::Path,
            zip: &mut zip::ZipWriter<&mut std::io::Cursor<Vec<u8>>>,
            opts: zip::write::SimpleFileOptions,
        ) -> Result<(), String> {
            for entry in std::fs::read_dir(cur).map_err(|e| e.to_string())?.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    add_rec(base, &p, zip, opts)?;
                } else if p.is_file() {
                    let rel = p
                        .strip_prefix(base)
                        .map_err(|e| e.to_string())?
                        .to_string_lossy()
                        .replace('\\', "/");
                    let bytes = std::fs::read(&p).map_err(|e| e.to_string())?;
                    zip.start_file(rel, opts).map_err(|e| e.to_string())?;
                    zip.write_all(&bytes).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        }
        add_rec(dir, dir, &mut zip, opts)?;
        zip.finish().map_err(|e| e.to_string())?;
    }
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_sync_v3_challenge_auth_and_handoff() {
        let (srv, rx) = LanSyncServer::start_loopback(
            "papercut".into(),
            json!({ "speed": 1.0 }),
            std::env::temp_dir(),
        )
        .expect("start lan sync");
        let snap = srv.snapshot();
        assert!(snap.active);
        let port = srv.port();

        let http_call = |req: &str| -> (u16, String) {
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
        };

        // 1. Unauthenticated /pair/info is rejected (401).
        let (code, _) = http_call("GET /pair/info HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(code, 401);

        // 2. Get challenge nonce.
        let (code, body) = http_call("GET /pair/challenge HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(code, 200);
        let chal: Value = serde_json::from_str(&body).unwrap();
        let nonce = chal["nonce"].as_str().unwrap();

        // 3. Authenticate with HMAC(secret, "pair:<nonce>:<pin>").
        let proof = compute_hmac_hex(&snap.secret, &format!("pair:{}:{}", nonce, snap.pin));
        let auth_body = json!({ "nonce": nonce, "proof": proof }).to_string();
        let auth_req = format!(
            "POST /pair/auth HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            auth_body.len(),
            auth_body
        );
        let (code, body) = http_call(&auth_req);
        assert_eq!(code, 200);
        let auth_v: Value = serde_json::from_str(&body).unwrap();
        let token = auth_v["token"].as_str().unwrap();

        // 4. Handoff with Bearer token delivers payload to daemon.
        let ho_body =
            json!({ "activeTheme": "aurora", "params": { "intensity": 0.9 } }).to_string();
        let ho_req = format!(
            "POST /pair/handoff HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{}",
            token,
            ho_body.len(),
            ho_body
        );
        let (code, _) = http_call(&ho_req);
        assert_eq!(code, 200);

        let payload = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive handoff");
        assert_eq!(payload.active_theme, "aurora");
        assert_eq!(
            payload.params.get("intensity").and_then(|v| v.as_f64()),
            Some(0.9)
        );

        srv.stop();
    }
}
