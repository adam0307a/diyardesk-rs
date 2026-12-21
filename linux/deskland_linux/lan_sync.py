"""Cloud-free local Wi-Fi (LAN) pairing and theme transfer server for Android companions.

Disabled by default; starts only on explicit user action with a short-lived
128-bit pairing secret, challenge-response + domain-separated HMAC-SHA256 signing
and AES-256-GCM payload encryption (protocol v4), automatic expiration, and lockout.
"""

from __future__ import annotations

import hashlib
import hmac
import io
import json
import re
import secrets
import socket
import threading
import time
import zipfile
from collections.abc import Callable
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

try:
    from cryptography.hazmat.primitives.ciphers.aead import AESGCM
except ImportError:  # pragma: no cover - surfaced fail-closed in start()
    AESGCM = None  # type: ignore[assignment]

from .config import APP_NAME, VERSION
from .importer import MAX_ARCHIVE_BYTES, load_custom_themes

LAN_PROTOCOL_VERSION = 4
LAN_ENC_HEADER = "X-Diyar-Enc"
LAN_ENC_VALUE = "aes256gcm-v4"
GCM_IV_BYTES = 12
GCM_TAG_BYTES = 16
GCM_OVERHEAD_BYTES = GCM_IV_BYTES + GCM_TAG_BYTES
PAIR_TTL_SECONDS = 600
MAX_FAILED_ATTEMPTS = 5
MAX_GLOBAL_FAILED_ATTEMPTS = 50
MAX_TRACKED_FAILED_IPS = 64
CHALLENGE_TTL_SECONDS = 60
MAX_PENDING_NONCES = 16
MAX_ACTIVE_SESSIONS = 8
MAX_SEEN_REQ_NONCES = 512
MAX_AUTH_BODY_BYTES = 4096
MAX_HANDOFF_BYTES = 262_144
MAX_HANDOFF_WIRE_BYTES = MAX_HANDOFF_BYTES + GCM_OVERHEAD_BYTES
MAX_CLOCK_SKEW_SECONDS = 120
# Values that only make sense on the device that sent them (local media paths).
DEVICE_LOCAL_PARAMS = frozenset({"audioFile"})
_HEX_RE = re.compile(r"^[0-9a-fA-F]{16,64}$")
_SHA256_HEX_RE = re.compile(r"^[0-9a-fA-F]{64}$")


def derive_session_keys(secret: str, nonce: str, client_nonce: str) -> tuple[bytes, bytes]:
    """Derive domain-separated ``(mac_key, enc_key)`` for LAN Sync v4."""
    secret_key = f"diyardesk-lan-v4:{secret.strip().lower()}".encode("utf-8")
    mac_key = hmac.new(secret_key, f"mac:{nonce}:{client_nonce}".encode("utf-8"), hashlib.sha256).digest()
    enc_key = hmac.new(secret_key, f"enc:{nonce}:{client_nonce}".encode("utf-8"), hashlib.sha256).digest()
    return mac_key, enc_key


def auth_resp_aad(nonce: str, client_nonce: str) -> bytes:
    return f"diyardesk-lan-v4\nAUTH_RESP\n{nonce}\n{client_nonce}".encode("utf-8")


def req_aad(method: str, path: str, session_id: str, ts_str: str, req_nonce: str) -> bytes:
    return f"diyardesk-lan-v4\nREQ\n{method}\n{path}\n{session_id}\n{ts_str}\n{req_nonce}".encode("utf-8")


def resp_aad(method: str, path: str, session_id: str, ts_str: str, req_nonce: str) -> bytes:
    return f"diyardesk-lan-v4\nRESP\n{method}\n{path}\n{session_id}\n{ts_str}\n{req_nonce}".encode("utf-8")


def aead_seal(enc_key: bytes, plaintext: bytes, aad: bytes, iv: bytes | None = None) -> bytes:
    if AESGCM is None:
        raise RuntimeError("python3-cryptography is required for LAN Sync v4 encryption")
    nonce = iv if iv is not None else secrets.token_bytes(GCM_IV_BYTES)
    if len(nonce) != GCM_IV_BYTES:
        raise ValueError("AES-GCM IV must be 12 bytes")
    return nonce + AESGCM(enc_key).encrypt(nonce, plaintext, aad)


def aead_open(enc_key: bytes, wire: bytes, aad: bytes) -> bytes:
    if AESGCM is None:
        raise RuntimeError("python3-cryptography is required for LAN Sync v4 encryption")
    if len(wire) < GCM_OVERHEAD_BYTES:
        raise ValueError("Ciphertext too short")
    return AESGCM(enc_key).decrypt(wire[:GCM_IV_BYTES], wire[GCM_IV_BYTES:], aad)


def detect_lan_ip() -> str:
    """Best-effort detection of the primary private LAN IPv4 address without sending packets."""
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        sock.connect(("192.0.2.1", 80))
        ip = sock.getsockname()[0]
        if ip and not ip.startswith("127."):
            return ip
    except OSError:
        pass
    finally:
        sock.close()
    return "127.0.0.1"


def build_theme_deskland_bytes(custom_dir: Path, theme_id: str) -> bytes:
    """Pack an imported custom theme directory into an in-memory .deskland ZIP archive."""
    safe_name = Path(theme_id).name
    if not safe_name or safe_name != theme_id or not safe_name.startswith("custom-"):
        raise ValueError("Invalid custom theme id")
    theme_dir = (custom_dir / safe_name).resolve()
    theme_dir.relative_to(custom_dir.resolve())
    if not theme_dir.is_dir():
        raise FileNotFoundError(f"Custom theme directory not found: {theme_id}")

    buf = io.BytesIO()
    total = 0
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for file_path in sorted(theme_dir.rglob("*")):
            if not file_path.is_file() or file_path.is_symlink():
                continue
            resolved = file_path.resolve()
            resolved.relative_to(theme_dir)
            size = resolved.stat().st_size
            total += size
            if total > MAX_ARCHIVE_BYTES:
                raise ValueError("Theme exceeds maximum transfer size")
            arcname = resolved.relative_to(theme_dir).as_posix()
            zf.write(resolved, arcname)
    return buf.getvalue()


def parse_handoff(raw: bytes) -> tuple[str, dict[str, Any]]:
    """Validate a tablet -> desktop handoff body and return ``(theme_id, params)``."""
    try:
        payload = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, ValueError, RecursionError) as exc:
        raise ValueError("Invalid JSON handoff payload") from exc
    if not isinstance(payload, dict):
        raise ValueError("Invalid JSON handoff payload")
    theme_id = payload.get("activeTheme")
    if not isinstance(theme_id, str) or not theme_id.strip():
        raise ValueError("Missing activeTheme")
    raw_params = payload.get("params")
    params = {
        key: value
        for key, value in (raw_params.items() if isinstance(raw_params, dict) else ())
        if key not in DEVICE_LOCAL_PARAMS and isinstance(value, (str, int, float, bool))
    }
    return theme_id.strip(), params


class LanPairingServer:
    """Short-lived, challenge-response + HMAC-SHA256 LAN transfer server."""

    def __init__(
        self,
        custom_dir: Path,
        state_provider: Callable[[], dict[str, Any]],
        ttl_seconds: int = PAIR_TTL_SECONDS,
        bind_host: str | None = None,
        handoff_handler: Callable[[str, dict[str, Any]], bool] | None = None,
    ) -> None:
        self.custom_dir = custom_dir
        self.state_provider = state_provider
        self.ttl_seconds = max(30, int(ttl_seconds))
        self.bind_host = bind_host
        self.handoff_handler = handoff_handler
        self._lock = threading.Lock()
        self.httpd: ThreadingHTTPServer | None = None
        self.thread: threading.Thread | None = None
        self.pin: str = ""
        self.secret: str = ""
        self.port: int = 0
        self.host_ip: str = "127.0.0.1"
        self.expires_at: float = 0.0
        self.failed_attempts: int = 0
        self._failed_attempts_by_ip: dict[str, int] = {}
        self._pending_nonces: dict[str, float] = {}
        self._sessions: dict[str, dict[str, Any]] = {}

    @property
    def active(self) -> bool:
        with self._lock:
            return (
                self.httpd is not None
                and time.monotonic() < self.expires_at
                and self.failed_attempts < MAX_GLOBAL_FAILED_ATTEMPTS
            )

    def _is_locked_out_locked(self, remote_ip: str, now: float) -> bool:
        ip = remote_ip or "unknown"
        return (
            self.httpd is None
            or now >= self.expires_at
            or self.failed_attempts >= MAX_GLOBAL_FAILED_ATTEMPTS
            or self._failed_attempts_by_ip.get(ip, 0) >= MAX_FAILED_ATTEMPTS
        )

    def _record_failure_locked(self, remote_ip: str) -> int:
        self.failed_attempts += 1
        ip = remote_ip or "unknown"
        if ip not in self._failed_attempts_by_ip and len(self._failed_attempts_by_ip) >= MAX_TRACKED_FAILED_IPS:
            lowest_ip = min(self._failed_attempts_by_ip.items(), key=lambda kv: kv[1])[0]
            self._failed_attempts_by_ip.pop(lowest_ip, None)
        cur = self._failed_attempts_by_ip.get(ip, 0) + 1
        self._failed_attempts_by_ip[ip] = cur
        return cur

    def _issue_challenge(self, remote_ip: str = "unknown") -> tuple[int, str | None]:
        with self._lock:
            now = time.monotonic()
            if self._is_locked_out_locked(remote_ip, now):
                return 410, None
            expired = [k for k, exp in self._pending_nonces.items() if now >= exp]
            for k in expired:
                self._pending_nonces.pop(k, None)
            while len(self._pending_nonces) >= MAX_PENDING_NONCES:
                oldest = min(self._pending_nonces.items(), key=lambda kv: kv[1])[0]
                self._pending_nonces.pop(oldest, None)
            nonce = secrets.token_hex(16)
            self._pending_nonces[nonce] = now + CHALLENGE_TTL_SECONDS
            return 200, nonce

    def _authenticate(
        self, nonce: str, client_nonce: str, proof: str, remote_ip: str = "unknown"
    ) -> tuple[int, str | None, bytes | None, int]:
        with self._lock:
            now = time.monotonic()
            if self._is_locked_out_locked(remote_ip, now):
                return 410, None, None, 0
            if (
                not isinstance(nonce, str)
                or not isinstance(client_nonce, str)
                or not isinstance(proof, str)
                or not _HEX_RE.match(nonce)
                or not _HEX_RE.match(client_nonce)
                or not _SHA256_HEX_RE.match(proof)
            ):
                self._record_failure_locked(remote_ip)
                return 403, None, None, 0
            exp = self._pending_nonces.pop(nonce, None)
            if exp is None or now >= exp:
                self._record_failure_locked(remote_ip)
                return 403, None, None, 0

            secret_key = f"diyardesk-lan-v4:{self.secret}".encode("utf-8")
            expected_proof = hmac.new(
                secret_key, f"{nonce}:{client_nonce}".encode("utf-8"), hashlib.sha256
            ).hexdigest()
            if not hmac.compare_digest(expected_proof, proof.lower()):
                self._record_failure_locked(remote_ip)
                return 403, None, None, 0

            mac_key, enc_key = derive_session_keys(self.secret, nonce, client_nonce)
            expired_sessions = [sid for sid, s in self._sessions.items() if now >= s["expires_at"]]
            for sid in expired_sessions:
                self._sessions.pop(sid, None)
            while len(self._sessions) >= MAX_ACTIVE_SESSIONS:
                oldest_sid = min(self._sessions.items(), key=lambda kv: kv[1]["expires_at"])[0]
                self._sessions.pop(oldest_sid, None)

            session_id = secrets.token_hex(16)
            self._sessions[session_id] = {
                "mac_key": mac_key,
                "enc_key": enc_key,
                "expires_at": self.expires_at,
                "seen_nonces": {},
            }
            rem = max(0, int(self.expires_at - now))
            return 200, session_id, enc_key, rem

    def _verify_signed(
        self,
        method: str,
        path: str,
        body_bytes: bytes,
        session_id: str | None,
        ts_str: str | None,
        req_nonce: str | None,
        sig_hex: str | None,
        remote_ip: str = "unknown",
    ) -> tuple[int, tuple[str, str, str, bytes] | None]:
        body_hash = hashlib.sha256(body_bytes).hexdigest()
        with self._lock:
            now = time.monotonic()
            if self._is_locked_out_locked(remote_ip, now):
                return 410, None
            if (
                not session_id
                or not ts_str
                or not req_nonce
                or not sig_hex
                or not _HEX_RE.match(req_nonce)
                or not _SHA256_HEX_RE.match(sig_hex)
            ):
                self._record_failure_locked(remote_ip)
                return 403, None
            try:
                ts_val = int(ts_str)
            except ValueError:
                self._record_failure_locked(remote_ip)
                return 403, None
            now_unix = int(time.time())
            if abs(now_unix - ts_val) > MAX_CLOCK_SKEW_SECONDS:
                self._record_failure_locked(remote_ip)
                return 403, None
            sess = self._sessions.get(session_id)
            if sess is None or now >= sess["expires_at"]:
                self._record_failure_locked(remote_ip)
                return 403, None
            seen: dict[str, int] = sess["seen_nonces"]
            expired_nonces = [k for k, exp in seen.items() if exp <= now_unix]
            for k in expired_nonces:
                seen.pop(k, None)
            req_nonce_low = req_nonce.lower()
            if req_nonce_low in seen:
                self._record_failure_locked(remote_ip)
                return 403, None
            canonical = f"{method}\n{path}\n{ts_str}\n{req_nonce}\n{body_hash}".encode("utf-8")
            expected_sig = hmac.new(sess["mac_key"], canonical, hashlib.sha256).hexdigest()
            if not hmac.compare_digest(expected_sig, sig_hex.lower()):
                self._record_failure_locked(remote_ip)
                return 403, None
            while len(seen) >= MAX_SEEN_REQ_NONCES:
                earliest_nonce = min(seen.items(), key=lambda kv: kv[1])[0]
                seen.pop(earliest_nonce, None)
            seen[req_nonce_low] = ts_val + MAX_CLOCK_SKEW_SECONDS
            return 200, (session_id, ts_str, req_nonce, sess["enc_key"])

    def start(self) -> dict[str, Any]:
        if AESGCM is None:
            raise RuntimeError("python3-cryptography is required for LAN Sync v4 encryption")
        self.stop()
        secret = secrets.token_hex(16)
        host_ip = detect_lan_ip()
        listen_host = self.bind_host if self.bind_host is not None else host_ip
        parent = self

        class _PairHandler(BaseHTTPRequestHandler):
            timeout = 15

            def _send_bytes(
                self,
                data: bytes,
                ctype: str,
                extra_headers: dict[str, str] | None = None,
                status: int = 200,
            ) -> None:
                self.send_response(status)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(data)))
                self.send_header("Cache-Control", "no-store")
                self.send_header("Connection", "close")
                if extra_headers:
                    for k, v in extra_headers.items():
                        self.send_header(k, v)
                self.end_headers()
                if data:
                    self.wfile.write(data)

            def _send_encrypted(
                self,
                data: bytes,
                enc_key: bytes,
                aad: bytes,
                extra_headers: dict[str, str] | None = None,
                status: int = 200,
            ) -> None:
                wire = aead_seal(enc_key, data, aad)
                hdrs = {LAN_ENC_HEADER: LAN_ENC_VALUE}
                if extra_headers:
                    hdrs.update(extra_headers)
                self._send_bytes(wire, "application/octet-stream", hdrs, status=status)

            def _remote_ip(self) -> str:
                return self.client_address[0] if self.client_address else "unknown"

            def _check_signed(
                self, method: str, path: str, body: bytes
            ) -> tuple[str, str, str, bytes] | None:
                code, ctx = parent._verify_signed(
                    method,
                    path,
                    body,
                    self.headers.get("X-Diyar-Session"),
                    self.headers.get("X-Diyar-Ts"),
                    self.headers.get("X-Diyar-ReqNonce"),
                    self.headers.get("X-Diyar-Sig"),
                    remote_ip=self._remote_ip(),
                )
                if code == 410:
                    self.send_error(410, "Pairing session expired")
                    return None
                if code == 403 or ctx is None:
                    self.send_error(403, "Invalid or expired session signature")
                    return None
                return ctx

            def do_GET(self) -> None:  # noqa: N802
                if "?" in self.path:
                    self.send_error(400, "Unexpected query string")
                    return
                parsed = urlparse(self.path)
                if parsed.path == "/pair/challenge":
                    code, nonce = parent._issue_challenge(self._remote_ip())
                    if code == 410 or nonce is None:
                        self.send_error(410, "Pairing session expired")
                        return
                    raw = json.dumps({"v": LAN_PROTOCOL_VERSION, "nonce": nonce}).encode("utf-8")
                    self._send_bytes(raw, "application/json; charset=utf-8")
                    return

                ctx = self._check_signed("GET", parsed.path, b"")
                if ctx is None:
                    return
                session_id, ts_str, req_nonce, enc_key = ctx
                r_aad = resp_aad("GET", parsed.path, session_id, ts_str, req_nonce)
                if parsed.path == "/pair/info":
                    state = parent.state_provider() or {}
                    customs = load_custom_themes(parent.custom_dir)
                    payload = {
                        "app": APP_NAME,
                        "version": VERSION,
                        "activeTheme": state.get("theme", "papercut"),
                        "params": state.get("params", {}),
                        "customThemes": [
                            {
                                "id": t.get("id"),
                                "name": t.get("name"),
                                "desc": t.get("desc", ""),
                            }
                            for t in customs
                            if t.get("id")
                        ],
                    }
                    raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
                    self._send_encrypted(raw, enc_key, r_aad)
                    return
                if parsed.path.startswith("/pair/theme/") and parsed.path.endswith(".deskland"):
                    theme_id = parsed.path[len("/pair/theme/") : -len(".deskland")]
                    try:
                        archive = build_theme_deskland_bytes(parent.custom_dir, theme_id)
                    except (ValueError, FileNotFoundError):
                        self.send_error(404, "Theme not found")
                        return
                    self._send_encrypted(
                        archive,
                        enc_key,
                        r_aad,
                        {"Content-Disposition": f'attachment; filename="{Path(theme_id).name}.deskland"'},
                    )
                    return
                self.send_error(404)

            def do_POST(self) -> None:  # noqa: N802
                if "?" in self.path:
                    self.send_error(400, "Unexpected query string")
                    return
                parsed = urlparse(self.path)
                if parsed.path not in ("/pair/auth", "/pair/handoff"):
                    self.send_error(404)
                    return
                try:
                    length = int(self.headers.get("Content-Length", "0"))
                except ValueError:
                    self.send_error(400, "Invalid Content-Length")
                    return
                max_len = MAX_AUTH_BODY_BYTES if parsed.path == "/pair/auth" else MAX_HANDOFF_WIRE_BYTES
                if length <= 0:
                    self.send_error(400, "Invalid payload size")
                    return
                if length > max_len:
                    self.send_error(413, "Payload too large")
                    return
                raw = self.rfile.read(length)
                if len(raw) != length:
                    self.send_error(400, "Incomplete request body")
                    return

                if parsed.path == "/pair/auth":
                    try:
                        data = json.loads(raw.decode("utf-8"))
                    except Exception:
                        self.send_error(400, "Invalid JSON")
                        return
                    if not isinstance(data, dict):
                        self.send_error(400, "Invalid JSON")
                        return
                    nonce = data.get("nonce", "")
                    client_nonce = data.get("clientNonce", "")
                    code, session_id, enc_key, rem = parent._authenticate(
                        nonce,
                        client_nonce,
                        data.get("proof", ""),
                        remote_ip=self._remote_ip(),
                    )
                    if code == 410:
                        self.send_error(410, "Pairing session expired")
                        return
                    if code == 403 or session_id is None or enc_key is None:
                        self.send_error(403, "Invalid pairing proof")
                        return
                    resp = json.dumps(
                        {"ok": True, "v": LAN_PROTOCOL_VERSION, "sessionId": session_id, "expiresIn": rem}
                    ).encode("utf-8")
                    self._send_encrypted(resp, enc_key, auth_resp_aad(nonce, client_nonce))
                    return

                ctx = self._check_signed("POST", parsed.path, raw)
                if ctx is None:
                    return
                session_id, ts_str, req_nonce, enc_key = ctx
                if self.headers.get(LAN_ENC_HEADER, "") != LAN_ENC_VALUE:
                    self.send_error(403, "Encryption required")
                    return
                try:
                    plain = aead_open(enc_key, raw, req_aad("POST", parsed.path, session_id, ts_str, req_nonce))
                except Exception:
                    with parent._lock:
                        parent._record_failure_locked(self._remote_ip())
                    self.send_error(403, "Decryption failed")
                    return
                if not plain or len(plain) > MAX_HANDOFF_BYTES:
                    self.send_error(400, "Invalid payload size")
                    return
                if parent.handoff_handler is None:
                    self.send_error(404)
                    return
                try:
                    theme_id, params = parse_handoff(plain)
                except ValueError as exc:
                    self.send_error(400, str(exc))
                    return
                if not parent.handoff_handler(theme_id, params):
                    self.send_error(404, "Theme not available on this desktop")
                    return
                self._send_encrypted(
                    b'{"ok":true}',
                    enc_key,
                    resp_aad("POST", parsed.path, session_id, ts_str, req_nonce),
                )

            def log_message(self, fmt: str, *args: Any) -> None:
                return

        try:
            httpd = ThreadingHTTPServer((listen_host, 0), _PairHandler)
        except OSError:
            listen_host = "127.0.0.1"
            host_ip = "127.0.0.1"
            httpd = ThreadingHTTPServer((listen_host, 0), _PairHandler)
        httpd.daemon_threads = True
        port = httpd.server_address[1]
        with self._lock:
            self.httpd = httpd
            self.secret = secret
            self.pin = secret
            self.port = port
            self.host_ip = host_ip if self.bind_host is None else listen_host
            self.expires_at = time.monotonic() + self.ttl_seconds
            self.failed_attempts = 0
            self._failed_attempts_by_ip.clear()
            self._pending_nonces.clear()
            self._sessions.clear()
        self.thread = threading.Thread(target=httpd.serve_forever, name="diyardesk-lan-pair", daemon=True)
        self.thread.start()
        return self.info()

    def info(self) -> dict[str, Any]:
        with self._lock:
            remaining = max(0, int(self.expires_at - time.monotonic())) if self.httpd else 0
            return {
                "active": self.httpd is not None and remaining > 0 and self.failed_attempts < MAX_GLOBAL_FAILED_ATTEMPTS,
                "host": self.host_ip,
                "port": self.port,
                "secret": self.secret,
                "pin": self.secret,
                "uri": f"diyardesk://pair?host={self.host_ip}&port={self.port}&secret={self.secret}&v={LAN_PROTOCOL_VERSION}" if self.httpd else "",
                "expiresIn": remaining,
                "protocol": LAN_PROTOCOL_VERSION,
            }

    def stop(self) -> None:
        with self._lock:
            httpd = self.httpd
            self.httpd = None
            self.secret = ""
            self.pin = ""
            self.port = 0
            self.expires_at = 0.0
            self.failed_attempts = 0
            self._failed_attempts_by_ip.clear()
            self._pending_nonces.clear()
            self._sessions.clear()
        if httpd is not None:
            httpd.shutdown()
            httpd.server_close()
        if self.thread is not None:
            self.thread.join(timeout=1.5)
            self.thread = None
