"""Out-of-process isolated host for user-approved Linux `opengl-rust` (`cdylib`) plugins.

Mirrors the Windows `PluginHost` protocol using:
- A private `0700` runtime directory holding an `AF_UNIX` control socket
- A `0600` double-buffered `mmap` RGBA8 frame file with the `"DDPH"` header
- Child process hardening (`PR_SET_NO_NEW_PRIVS`, `RLIMIT_CORE = 0`, `RLIMIT_NOFILE <= 256`,
  `start_new_session=True`, `cwd="/"`) and the `ddgl_plugin_session_*` headless EGL API.
"""

from __future__ import annotations

import ctypes
import json
import math
import mmap
import os
import queue
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any

MAX_PLUGIN_WIDTH = 4096
MAX_PLUGIN_HEIGHT = 2160
MAX_PLUGIN_PIXELS = 3840 * 2160
MIN_PLUGIN_DIM = 64
MAX_CONTROL_MSG_BYTES = 64 * 1024
HANDSHAKE_TIMEOUT_SEC = 5.0
PLUGIN_SHM_MAGIC = 0x4444_5048  # "DDPH"
PLUGIN_SHM_VERSION = 1
SHM_HEADER_BYTES = 64
_HDR_STRUCT = struct.Struct("<IIQQIIII")  # 40 bytes packed inside 64-byte header

FRAME_INTERVAL_NORMAL = 1.0 / 30.0
FRAME_INTERVAL_LOW = 1.0 / 15.0

ALLOWED_PLUGIN_MSG_TYPES: frozenset[str] = frozenset(
    {"settings", "icons", "lowMode", "pause", "environment", "audioLevel", "audio"}
)


def clamp_plugin_size(width: int, height: int) -> tuple[int, int]:
    """Validate and aspect-preservingly clamp plugin dimensions to <= 4096x2160 / 4K px."""
    w = int(width)
    h = int(height)
    if w <= 0 or h <= 0:
        raise ValueError(f"invalid plugin dimensions: {w}x{h}")
    if w > 16_384 or h > 16_384 or (w * h) > 64_000_000:
        raise ValueError(f"plugin dimensions exceed engine limits: {w}x{h}")
    scale = 1.0
    if w > MAX_PLUGIN_WIDTH:
        scale = min(scale, MAX_PLUGIN_WIDTH / w)
    if h > MAX_PLUGIN_HEIGHT:
        scale = min(scale, MAX_PLUGIN_HEIGHT / h)
    pixels = w * h
    if pixels > MAX_PLUGIN_PIXELS:
        scale = min(scale, math.sqrt(MAX_PLUGIN_PIXELS / pixels))
    out_w = max(MIN_PLUGIN_DIM, min(MAX_PLUGIN_WIDTH, int(math.floor(w * scale))))
    out_h = max(MIN_PLUGIN_DIM, min(MAX_PLUGIN_HEIGHT, int(math.floor(h * scale))))
    while out_w * out_h > MAX_PLUGIN_PIXELS and out_w > MIN_PLUGIN_DIM:
        out_w -= 1
    while out_w * out_h > MAX_PLUGIN_PIXELS and out_h > MIN_PLUGIN_DIM:
        out_h -= 1
    return out_w, out_h


def checked_rgba_len(width: int, height: int) -> int | None:
    if width <= 0 or height <= 0 or width > MAX_PLUGIN_WIDTH or height > MAX_PLUGIN_HEIGHT:
        return None
    if width * height > MAX_PLUGIN_PIXELS:
        return None
    return width * height * 4


def is_allowed_plugin_message(raw_json: str | bytes) -> bool:
    """Allow only scene/data messages into isolated plugins; never leak hostCaps/handles."""
    try:
        obj = json.loads(raw_json)
    except Exception:
        return False
    if not isinstance(obj, dict):
        return False
    t = obj.get("t")
    return isinstance(t, str) and t in ALLOWED_PLUGIN_MSG_TYPES


class ShmFrameBuffer:
    """Double-buffered tear-free RGBA8 shared memory backed by a `0600` temp file."""

    def __init__(self, path: Path, fd: int, mm: mmap.mmap, cap_per_buf: int) -> None:
        self.path = path
        self._fd = fd
        self._mm = mm
        self.cap_per_buf = cap_per_buf
        self.total_bytes = SHM_HEADER_BYTES + cap_per_buf * 2

    @classmethod
    def create(cls, path: Path, cap_per_buf: int) -> "ShmFrameBuffer":
        max_buf = MAX_PLUGIN_PIXELS * 4
        if cap_per_buf <= 0 or cap_per_buf > max_buf:
            raise ValueError(f"invalid SHM capacity: {cap_per_buf}")
        total = SHM_HEADER_BYTES + cap_per_buf * 2
        flags = os.O_RDWR | os.O_CREAT | os.O_TRUNC
        fd = os.open(str(path), flags, 0o600)
        try:
            os.ftruncate(fd, total)
            mm = mmap.mmap(fd, total, access=mmap.ACCESS_WRITE)
        except Exception:
            os.close(fd)
            raise
        buf = cls(path, fd, mm, cap_per_buf)
        buf._write_header(seq=0, width=0, height=0, active_buf=0)
        return buf

    @classmethod
    def open(cls, path: Path) -> "ShmFrameBuffer":
        fd = os.open(str(path), os.O_RDWR)
        try:
            size = os.fstat(fd).st_size
            if size < SHM_HEADER_BYTES:
                raise ValueError("SHM file too small")
            hdr_mm = mmap.mmap(fd, SHM_HEADER_BYTES, access=mmap.ACCESS_READ)
            try:
                magic, ver, cap_per_buf, _seq, _w, _h, _ab, _pad = _HDR_STRUCT.unpack_from(
                    hdr_mm, 0
                )
            finally:
                hdr_mm.close()
            if magic != PLUGIN_SHM_MAGIC or ver != PLUGIN_SHM_VERSION:
                raise ValueError("invalid SHM magic/version")
            max_buf = MAX_PLUGIN_PIXELS * 4
            if cap_per_buf <= 0 or cap_per_buf > max_buf:
                raise ValueError(f"invalid SHM capacity: {cap_per_buf}")
            total = SHM_HEADER_BYTES + cap_per_buf * 2
            if size < total:
                raise ValueError("SHM file truncated")
            mm = mmap.mmap(fd, total, access=mmap.ACCESS_WRITE)
        except Exception:
            os.close(fd)
            raise
        return cls(path, fd, mm, cap_per_buf)

    def _read_header(self) -> tuple[int, int, int, int, int, int, int]:
        magic, ver, cap, seq, w, h, active_buf, _pad = _HDR_STRUCT.unpack_from(self._mm, 0)
        return magic, ver, cap, seq, w, h, active_buf

    def _write_header(self, seq: int, width: int, height: int, active_buf: int) -> None:
        _HDR_STRUCT.pack_into(
            self._mm,
            0,
            PLUGIN_SHM_MAGIC,
            PLUGIN_SHM_VERSION,
            self.cap_per_buf,
            seq,
            width,
            height,
            active_buf,
            0,
        )

    def write_frame(self, width: int, height: int, rgba: bytes | bytearray | memoryview) -> None:
        need = checked_rgba_len(width, height)
        if need is None or need > self.cap_per_buf or len(rgba) < need:
            raise ValueError(f"invalid plugin frame size: {width}x{height}")
        _magic, _ver, _cap, seq, _w, _h, active_buf = self._read_header()
        next_buf = 1 - (active_buf & 1)
        off = SHM_HEADER_BYTES + next_buf * self.cap_per_buf
        self._mm[off : off + need] = bytes(memoryview(rgba)[:need])
        next_seq = max(1, seq + 1)
        self._write_header(next_seq, width, height, next_buf)

    def read_frame_if_newer(self, last_seq: int) -> tuple[int, int, int, bytes] | None:
        magic, ver, _cap, seq1, w, h, active_buf = self._read_header()
        if magic != PLUGIN_SHM_MAGIC or ver != PLUGIN_SHM_VERSION:
            return None
        if seq1 == 0 or seq1 == last_seq:
            return None
        need = checked_rgba_len(w, h)
        if need is None or need > self.cap_per_buf:
            return None
        buf_idx = active_buf & 1
        off = SHM_HEADER_BYTES + buf_idx * self.cap_per_buf
        if off + need > self.total_bytes:
            return None
        data = bytes(self._mm[off : off + need])
        _m2, _v2, _c2, seq2, _w2, _h2, _a2 = self._read_header()
        if seq1 != seq2:
            return None
        return seq1, w, h, data

    def close(self) -> None:
        try:
            self._mm.close()
        except Exception:
            pass
        try:
            os.close(self._fd)
        except Exception:
            pass


class IsolatedPluginHost:
    """Parent-side supervisor for one isolated Linux `opengl-rust` plugin process."""

    def __init__(
        self,
        theme_dir: str,
        entry: str,
        width: int,
        height: int,
        dpr: float = 1.0,
    ) -> None:
        pw, ph = clamp_plugin_size(width, height)
        cap = checked_rgba_len(pw, ph)
        if cap is None:
            raise ValueError(f"plugin frame overflow: {pw}x{ph}")
        self.theme_dir = str(theme_dir)
        self.entry = str(entry)
        self._last_seq = 0
        self._stop = threading.Event()
        self._cmd_q: queue.Queue[str] = queue.Queue(maxsize=64)

        runtime_base = os.environ.get("XDG_RUNTIME_DIR") or tempfile.gettempdir()
        self._tmp_dir = Path(tempfile.mkdtemp(prefix="dd-ph-", dir=runtime_base))
        try:
            os.chmod(self._tmp_dir, 0o700)
        except OSError:
            pass
        self._sock_path = self._tmp_dir / "ctrl.sock"
        self._shm_path = self._tmp_dir / "frames.shm"
        self._shm = ShmFrameBuffer.create(self._shm_path, cap)

        self._srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._srv.settimeout(HANDSHAKE_TIMEOUT_SEC)
        self._srv.bind(str(self._sock_path))
        try:
            os.chmod(self._sock_path, 0o600)
        except OSError:
            pass
        self._srv.listen(1)

        env = os.environ.copy()
        linux_root = str(Path(__file__).resolve().parent.parent)
        existing_pp = env.get("PYTHONPATH", "")
        env["PYTHONPATH"] = f"{linux_root}{os.pathsep}{existing_pp}" if existing_pp else linux_root

        try:
            self._proc = subprocess.Popen(
                [
                    sys.executable,
                    "-m",
                    "deskland_linux.plugin_host",
                    str(self._sock_path),
                    str(self._shm_path),
                ],
                cwd="/",
                env=env,
                start_new_session=True,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            self._conn, _ = self._srv.accept()
            self._conn.settimeout(2.0)
            init_payload = json.dumps(
                {
                    "t": "init",
                    "themeDir": self.theme_dir,
                    "entry": self.entry,
                    "w": pw,
                    "h": ph,
                    "dpr": float(dpr),
                }
            )
            self._conn.sendall((init_payload + "\n").encode("utf-8"))
        except Exception:
            self.shutdown()
            raise

        self._writer = threading.Thread(target=self._writer_loop, daemon=True)
        self._writer.start()

    def matches(self, theme_dir: str, entry: str) -> bool:
        return self.theme_dir == str(theme_dir) and self.entry == str(entry)

    def is_alive(self) -> bool:
        return hasattr(self, "_proc") and self._proc is not None and self._proc.poll() is None

    def _enqueue(self, msg: str) -> None:
        if len(msg.encode("utf-8")) >= MAX_CONTROL_MSG_BYTES:
            return
        try:
            self._cmd_q.put_nowait(msg)
        except queue.Full:
            pass

    def send_json(self, raw_json: str | bytes) -> None:
        text = raw_json.decode("utf-8", errors="ignore") if isinstance(raw_json, bytes) else raw_json
        if not is_allowed_plugin_message(text):
            return
        self._enqueue(text)

    def set_paused(self, paused: bool) -> None:
        self._enqueue(json.dumps({"t": "pause", "v": bool(paused)}))

    def set_low_mode(self, low: bool) -> None:
        self._enqueue(json.dumps({"t": "lowMode", "v": bool(low)}))

    def resize(self, width: int, height: int, dpr: float = 1.0) -> None:
        try:
            pw, ph = clamp_plugin_size(width, height)
        except ValueError:
            return
        self._enqueue(json.dumps({"t": "resize", "w": pw, "h": ph, "dpr": float(dpr)}))

    def poll_frame(self) -> tuple[int, int, bytes] | None:
        res = self._shm.read_frame_if_newer(self._last_seq)
        if res is None:
            return None
        seq, w, h, data = res
        self._last_seq = seq
        return w, h, data

    def _writer_loop(self) -> None:
        while not self._stop.is_set():
            try:
                msg = self._cmd_q.get(timeout=0.1)
            except queue.Empty:
                continue
            try:
                self._conn.sendall((msg + "\n").encode("utf-8"))
            except OSError:
                break

    def shutdown(self) -> None:
        self._stop.set()
        self._enqueue('{"t":"shutdown"}')
        writer = getattr(self, "_writer", None)
        if writer is not None:
            writer.join(timeout=0.4)
            self._writer = None
        conn = getattr(self, "_conn", None)
        if conn is not None:
            try:
                conn.close()
            except OSError:
                pass
            self._conn = None
        srv = getattr(self, "_srv", None)
        if srv is not None:
            try:
                srv.close()
            except OSError:
                pass
            self._srv = None
        proc = getattr(self, "_proc", None)
        if proc is not None:
            try:
                proc.wait(timeout=0.3)
            except subprocess.TimeoutExpired:
                proc.terminate()
                try:
                    proc.wait(timeout=0.5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=0.5)
            self._proc = None
        shm = getattr(self, "_shm", None)
        if shm is not None:
            shm.close()
            self._shm = None
        tmp_dir = getattr(self, "_tmp_dir", None)
        if tmp_dir is not None:
            shutil.rmtree(tmp_dir, ignore_errors=True)
            self._tmp_dir = None


def _apply_child_hardening() -> None:
    """Apply fail-safe Linux process restrictions that do not break EGL/GPU drivers."""
    try:
        libc = ctypes.CDLL(None)
        # PR_SET_NO_NEW_PRIVS = 38
        libc.prctl(38, 1, 0, 0, 0)
    except Exception:
        pass
    try:
        import resource

        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
        soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        cap = min(256, hard) if hard != resource.RLIM_INFINITY else 256
        if soft > cap:
            resource.setrlimit(resource.RLIMIT_NOFILE, (cap, hard))
    except Exception:
        pass


def _drain_socket_lines(sock: socket.socket, pending: bytearray) -> list[str]:
    try:
        chunk = sock.recv(MAX_CONTROL_MSG_BYTES)
    except BlockingIOError:
        chunk = b""
    else:
        if not chunk:
            raise ConnectionError("parent closed plugin socket")
        if len(pending) + len(chunk) > MAX_CONTROL_MSG_BYTES * 2:
            raise ValueError("control message overflow")
        pending.extend(chunk)
    lines: list[str] = []
    while True:
        pos = pending.find(b"\n")
        if pos < 0:
            break
        raw = bytes(pending[:pos])
        del pending[: pos + 1]
        if len(raw) <= MAX_CONTROL_MSG_BYTES:
            s = raw.decode("utf-8", errors="ignore").strip()
            if s:
                lines.append(s)
    return lines


def run_child(sock_path: str, shm_path: str) -> int:
    _apply_child_hardening()
    from deskland_linux.native_gl import NativeGlLibrary

    shm = ShmFrameBuffer.open(Path(shm_path))
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        sock.settimeout(HANDSHAKE_TIMEOUT_SEC)
        sock.connect(sock_path)
        sock.setblocking(False)
        pending = bytearray()
        deadline = time.monotonic() + HANDSHAKE_TIMEOUT_SEC
        init_line = ""
        while not init_line:
            lines = _drain_socket_lines(sock, pending)
            if lines:
                init_line = lines[0]
                break
            if time.monotonic() >= deadline:
                return 5
            time.sleep(0.01)

        init_val = json.loads(init_line)
        if not isinstance(init_val, dict) or init_val.get("t") != "init":
            return 6
        theme_dir = str(init_val.get("themeDir") or "")
        entry = str(init_val.get("entry") or "")
        if not theme_dir or not entry:
            return 6
        pw, ph = clamp_plugin_size(int(init_val.get("w") or 0), int(init_val.get("h") or 0))
        dpr = float(init_val.get("dpr") or 1.0)

        lib = NativeGlLibrary.get()
        if lib is None or not hasattr(lib.raw, "ddgl_plugin_session_create"):
            return 7
        sess = lib.raw.ddgl_plugin_session_create(
            theme_dir.encode("utf-8"), entry.encode("utf-8"), pw, ph, dpr
        )
        if not sess:
            return 8

        try:
            rgba_len = checked_rgba_len(pw, ph)
            if rgba_len is None or rgba_len > shm.cap_per_buf:
                return 7
            rgba_buf = (ctypes.c_ubyte * rgba_len)()
            cur_w, cur_h = pw, ph
            paused = False
            low_mode = False
            last_tick = time.monotonic()

            while True:
                for line in _drain_socket_lines(sock, pending):
                    try:
                        msg = json.loads(line)
                    except Exception:
                        continue
                    if not isinstance(msg, dict):
                        continue
                    t = msg.get("t")
                    if t == "shutdown":
                        return 0
                    if t == "pause":
                        paused = bool(msg.get("v", False))
                    elif t == "lowMode":
                        low_mode = bool(msg.get("v", False))
                    elif t == "resize":
                        try:
                            nw, nh = clamp_plugin_size(int(msg.get("w") or 0), int(msg.get("h") or 0))
                            nd = float(msg.get("dpr") or 1.0)
                            need = checked_rgba_len(nw, nh)
                            if need is not None and need <= shm.cap_per_buf:
                                if lib.raw.ddgl_plugin_session_resize(sess, nw, nh, nd):
                                    cur_w, cur_h = nw, nh
                                    rgba_buf = (ctypes.c_ubyte * need)()
                        except Exception:
                            pass
                    elif is_allowed_plugin_message(line):
                        lib.raw.ddgl_plugin_session_post_json(sess, line.encode("utf-8"))

                if paused:
                    time.sleep(0.05)
                    last_tick = time.monotonic()
                    continue

                interval = FRAME_INTERVAL_LOW if low_mode else FRAME_INTERVAL_NORMAL
                now = time.monotonic()
                elapsed = now - last_tick
                if elapsed < interval:
                    time.sleep(min(0.016, interval - elapsed))
                    continue
                dt = max(0.0, min(0.25, elapsed))
                last_tick = now
                n = lib.raw.ddgl_plugin_session_render_rgba(
                    sess, float(dt), rgba_buf, len(rgba_buf)
                )
                if n > 0:
                    shm.write_frame(cur_w, cur_h, memoryview(rgba_buf)[:n])
        finally:
            lib.raw.ddgl_plugin_session_destroy(sess)
    except Exception:
        return 1
    finally:
        try:
            sock.close()
        except Exception:
            pass
        shm.close()


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 2:
        return 2
    return run_child(args[0], args[1])


if __name__ == "__main__":
    raise SystemExit(main())
