from __future__ import annotations

import hashlib
import hmac
import http.client
import io
import json
import secrets
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path

from deskland_linux.config import SettingsStore
from deskland_linux.displays import (
    MonitorInfo,
    compute_span_rect,
    filter_icons_for_monitor,
    parse_hyprland_monitors,
    parse_sway_outputs,
    parse_xrandr_monitors,
)
from deskland_linux.importer import import_theme_file
from deskland_linux.lan_sync import MAX_FAILED_ATTEMPTS, MAX_HANDOFF_BYTES, LanPairingServer


def _handshake_v3(base: str, secret: str) -> tuple[str, bytes]:
    with urllib.request.urlopen(f"{base}/pair/challenge") as resp:
        chal = json.loads(resp.read().decode("utf-8"))
    assert chal["v"] == 3
    nonce = chal["nonce"]
    client_nonce = secrets.token_hex(16)
    secret_key = f"diyardesk-lan-v3:{secret}".encode("utf-8")
    proof = hmac.new(secret_key, f"{nonce}:{client_nonce}".encode("utf-8"), hashlib.sha256).hexdigest()
    auth_body = json.dumps({"nonce": nonce, "clientNonce": client_nonce, "proof": proof}).encode("utf-8")
    req = urllib.request.Request(
        f"{base}/pair/auth",
        data=auth_body,
        method="POST",
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(req) as resp:
        auth_resp = json.loads(resp.read().decode("utf-8"))
    assert auth_resp["v"] == 3
    session_key = hmac.new(secret_key, f"session:{nonce}:{client_nonce}".encode("utf-8"), hashlib.sha256).digest()
    return auth_resp["sessionId"], session_key


def _signed_headers(
    method: str, path: str, session_id: str, session_key: bytes, body: bytes = b"", req_nonce: str | None = None
) -> dict[str, str]:
    ts = str(int(time.time()))
    rn = req_nonce or secrets.token_hex(16)
    body_hash = hashlib.sha256(body).hexdigest()
    canonical = f"{method}\n{path}\n{ts}\n{rn}\n{body_hash}".encode("utf-8")
    sig = hmac.new(session_key, canonical, hashlib.sha256).hexdigest()
    return {
        "X-Diyar-Session": session_id,
        "X-Diyar-Ts": ts,
        "X-Diyar-ReqNonce": rn,
        "X-Diyar-Sig": sig,
    }


def test_parse_hyprland_sway_xrandr_and_fractional_scaling() -> None:
    hypr_json = json.dumps(
        [
            {"name": "eDP-1", "x": 0, "y": 0, "width": 2560, "height": 1600, "scale": 1.25, "focused": True, "transform": 0},
            {"name": "DP-1", "x": 2048, "y": 0, "width": 1920, "height": 1080, "scale": 1.0, "focused": False, "transform": 1},
        ]
    )
    mons = parse_hyprland_monitors(hypr_json)
    assert len(mons) == 2
    assert mons[0].width == 2048 and mons[0].height == 1280 and mons[0].scale == 1.25
    assert mons[0].phys_width == 2560 and mons[0].phys_height == 1600
    assert mons[1].width == 1080 and mons[1].height == 1920  # 90-degree rotated

    sway_json = json.dumps(
        [
            {"name": "HDMI-A-1", "active": True, "focused": True, "scale": 1.5, "rect": {"x": 0, "y": 0, "width": 2560, "height": 1440}},
            {"name": "DP-2", "active": False, "rect": {"x": 2560, "y": 0, "width": 1920, "height": 1080}},
        ]
    )
    sway = parse_sway_outputs(sway_json)
    assert len(sway) == 1
    assert sway[0].scale == 1.5 and sway[0].phys_width == 3840

    xrandr_text = (
        "Monitors: 2\n"
        " 0: +*eDP-1 1920/344x1080/194+0+0  eDP-1\n"
        " 1: +HDMI-1 2560/597x1440/336+1920+0  HDMI-1\n"
    )
    xmons = parse_xrandr_monitors(xrandr_text)
    assert len(xmons) == 2
    assert xmons[0].primary is True and xmons[1].x == 1920

    span = compute_span_rect(xmons)
    assert (span.x, span.y, span.width, span.height) == (0, 0, 4480, 1440)


def test_settings_display_mode_roundtrip(tmp_path: Path) -> None:
    sec = MonitorInfo("HDMI-1", 1920, 0, 1920, 1080, 1.0, False)
    rects = [[100, 100, 160, 180], [2000, 120, 2080, 200]]
    assert filter_icons_for_monitor(rects, sec) == [[80, 120, 160, 200]]

    store = SettingsStore(tmp_path)
    store.load()
    assert store.display_mode == "primary"

    for mode in ("independent", "span", "duplicate"):
        store.display_mode = mode
        store.save()
        reloaded = SettingsStore(tmp_path)
        reloaded.load()
        assert reloaded.display_mode == mode

    # Invalid displayMode in JSON must be ignored and keep default "primary"
    store.display_mode = "all"
    store.save()
    fallback = SettingsStore(tmp_path)
    fallback.load()
    assert fallback.display_mode == "primary"


def test_lan_pairing_server_auth_transfer_and_lockout(tmp_path: Path) -> None:
    custom_dir = tmp_path / "custom"
    src_shader = tmp_path / "aurora-custom.frag"
    src_shader.write_text("#version 330 core\nout vec4 c; void main(){c=vec4(1.0);}\n", encoding="utf-8")
    imported = import_theme_file(src_shader, custom_dir=custom_dir)

    srv = LanPairingServer(
        custom_dir=custom_dir,
        state_provider=lambda: {"theme": imported["id"], "params": {"speed": 1.25}},
        bind_host="127.0.0.1",
    )
    info = srv.start()
    try:
        assert info["active"] is True
        assert info["protocol"] == 3
        assert len(info["secret"]) == 32 and int(info["secret"], 16) >= 0
        assert f"&secret={info['secret']}" in info["uri"]
        base = f"http://127.0.0.1:{info['port']}"

        # 0. Unexpected query strings return 400; legacy X-Diyar-Pin header returns 403
        for qs_url in (
            f"{base}/pair/info?pin={info['secret']}",
            f"{base}/pair/challenge?foo=bar",
        ):
            try:
                urllib.request.urlopen(urllib.request.Request(qs_url))
            except urllib.error.HTTPError as err:
                assert err.code == 400
            else:
                raise AssertionError("Expected 400 for unexpected query string")

        try:
            urllib.request.urlopen(
                urllib.request.Request(f"{base}/pair/info", headers={"X-Diyar-Pin": info["secret"]})
            )
        except urllib.error.HTTPError as err:
            assert err.code == 403
        else:
            raise AssertionError("Expected 403 for legacy plaintext PIN header")

        # 1. Challenge-response v3 handshake + signed /pair/info
        session_id, session_key = _handshake_v3(base, info["secret"])
        replay_nonce = secrets.token_hex(16)
        req = urllib.request.Request(
            f"{base}/pair/info",
            headers=_signed_headers("GET", "/pair/info", session_id, session_key, req_nonce=replay_nonce),
        )
        with urllib.request.urlopen(req) as resp:
            payload = json.loads(resp.read().decode("utf-8"))
        assert payload["activeTheme"] == imported["id"]
        assert payload["params"]["speed"] == 1.25
        assert payload["customThemes"][0]["id"] == imported["id"]

        # 1b. Reusing the exact same X-Diyar-ReqNonce is blocked (replay protection)
        replay_req = urllib.request.Request(
            f"{base}/pair/info",
            headers=_signed_headers("GET", "/pair/info", session_id, session_key, req_nonce=replay_nonce),
        )
        try:
            urllib.request.urlopen(replay_req)
        except urllib.error.HTTPError as err:
            assert err.code == 403
        else:
            raise AssertionError("Expected 403 for replayed X-Diyar-ReqNonce")

        # 1c. Expired nonces are pruned without wiping still-valid nonces
        now_unix = int(time.time())
        expired_nonce = "a" * 32
        valid_nonce = "b" * 32
        with srv._lock:
            srv._sessions[session_id]["seen_nonces"][expired_nonce] = now_unix - 1
            srv._sessions[session_id]["seen_nonces"][valid_nonce] = now_unix + 60
        prune_req = urllib.request.Request(
            f"{base}/pair/info",
            headers=_signed_headers("GET", "/pair/info", session_id, session_key),
        )
        with urllib.request.urlopen(prune_req) as resp:
            assert resp.status == 200
        with srv._lock:
            seen_after = srv._sessions[session_id]["seen_nonces"]
            assert expired_nonce not in seen_after
            assert valid_nonce in seen_after

        # 2. Signed request downloads .deskland archive of custom theme
        dl_path = f"/pair/theme/{imported['id']}.deskland"
        dl_req = urllib.request.Request(
            f"{base}{dl_path}",
            headers=_signed_headers("GET", dl_path, session_id, session_key),
        )
        with urllib.request.urlopen(dl_req) as resp:
            raw_zip = resp.read()
        with zipfile.ZipFile(io.BytesIO(raw_zip), "r") as zf:
            assert "main.frag" in zf.namelist()

        # 3. Wrong secrets trigger 403 and lock out only the offending IP (410), not other LAN peers
        with srv._lock:
            already_failed = srv._failed_attempts_by_ip.get("127.0.0.1", 0)
        remaining_to_lockout = MAX_FAILED_ATTEMPTS - already_failed
        for _ in range(remaining_to_lockout):
            try:
                _handshake_v3(base, "0" * 32)
            except urllib.error.HTTPError as err:
                assert err.code == 403
            else:
                raise AssertionError("Expected 403 for invalid pairing proof")

        try:
            urllib.request.urlopen(f"{base}/pair/challenge")
        except urllib.error.HTTPError as err:
            assert err.code == 410
        else:
            raise AssertionError("Expected 410 lockout for offending IP after too many failed attempts")

        assert srv.active is True
        other_code, other_nonce = srv._issue_challenge("10.0.0.99")
        assert other_code == 200 and other_nonce is not None
    finally:
        srv.stop()


def test_lan_pairing_server_accepts_v3_signed_tablet_handoff(tmp_path: Path) -> None:
    received: list[tuple[str, dict]] = []

    def _handoff(theme_id: str, params: dict) -> bool:
        if theme_id != "aurora":
            return False
        received.append((theme_id, params))
        return True

    srv = LanPairingServer(
        custom_dir=tmp_path,
        state_provider=lambda: {},
        bind_host="127.0.0.1",
        handoff_handler=_handoff,
    )
    info = srv.start()
    base = f"http://127.0.0.1:{info['port']}"

    def _body(theme: str) -> bytes:
        payload = {
            "activeTheme": theme,
            "params": {"speed": 1.5, "label": "Ağrı Dağı", "audioFile": "/tablet/a.mp3", "bad": {"x": 1}},
            "impulseState": {"note": "Süt al"},
        }
        return json.dumps(payload, ensure_ascii=False).encode("utf-8")

    try:
        session_id, session_key = _handshake_v3(base, info["secret"])

        def _post_signed(
            body: bytes,
            path: str = "/pair/handoff",
            key_override: bytes | None = None,
            req_nonce: str | None = None,
        ) -> int:
            req_path = path.split("?", 1)[0]
            hdrs = _signed_headers(
                "POST",
                req_path,
                session_id,
                key_override or session_key,
                body=body,
                req_nonce=req_nonce,
            )
            hdrs["Content-Type"] = "application/json; charset=utf-8"
            req = urllib.request.Request(f"{base}{path}", data=body, method="POST", headers=hdrs)
            try:
                with urllib.request.urlopen(req, timeout=5) as resp:
                    assert json.loads(resp.read()) == {"ok": True}
                    return resp.status
            except urllib.error.HTTPError as err:
                return err.code

        replay_nonce = secrets.token_hex(16)
        assert _post_signed(_body("aurora"), req_nonce=replay_nonce) == 200
        assert received == [("aurora", {"speed": 1.5, "label": "Ağrı Dağı"})]
        assert _post_signed(_body("aurora"), req_nonce=replay_nonce) == 403
        assert _post_signed(_body("custom-not-here")) == 404
        assert _post_signed(b"not json") == 400
        assert _post_signed(b"[1, 2]") == 400
        assert _post_signed(b'{"params": {}}') == 400
        assert _post_signed(_body("aurora"), path="/pair/handoff?x=1") == 400
        assert _post_signed(_body("aurora"), path="/pair/other") == 404

        conn = http.client.HTTPConnection("127.0.0.1", info["port"], timeout=5)
        conn.putrequest("POST", "/pair/handoff")
        conn.putheader("Content-Length", str(MAX_HANDOFF_BYTES + 1))
        conn.endheaders()
        assert conn.getresponse().status == 413
        conn.close()

        assert _post_signed(_body("aurora"), key_override=b"0" * 32) == 403
        assert len(received) == 1
    finally:
        srv.stop()
