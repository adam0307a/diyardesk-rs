"""Tests for resource-saving optimizations on Linux/KDE Plasma."""

from __future__ import annotations

import json
from types import SimpleNamespace
from unittest.mock import MagicMock

from deskland_linux.wallpaper import Wallpaper, plasma_pause_path


def test_select_single_egl_vendor_hybrid_laptop(tmp_path) -> None:
    from deskland_linux.gpu import select_single_egl_vendor

    egl = tmp_path / "egl"
    egl.mkdir()
    (egl / "10_nvidia.json").write_text("{}", encoding="utf-8")
    (egl / "50_mesa.json").write_text("{}", encoding="utf-8")

    drm = tmp_path / "drm"
    (drm / "card1" / "device").mkdir(parents=True)
    (drm / "card1" / "device" / "vendor").write_text("0x10de\n", encoding="utf-8")
    (drm / "card1-HDMI-A-1").mkdir(parents=True)
    (drm / "card1-HDMI-A-1" / "status").write_text("disconnected\n", encoding="utf-8")

    (drm / "card2" / "device").mkdir(parents=True)
    (drm / "card2" / "device" / "vendor").write_text("0x1002\n", encoding="utf-8")
    (drm / "card2-eDP-1").mkdir(parents=True)
    (drm / "card2-eDP-1" / "status").write_text("connected\n", encoding="utf-8")

    # Only AMD eDP panel connected -> locks EGL to Mesa to prevent dual EGL loading.
    assert select_single_egl_vendor({}, drm_root=drm, egl_dir=egl) == str(egl / "50_mesa.json")

    # Respects explicit user override.
    assert select_single_egl_vendor({"__EGL_VENDOR_LIBRARY_FILENAMES": "/custom.json"}, drm_root=drm, egl_dir=egl) is None

    # External NVIDIA monitor connected alongside eDP -> do not force single vendor.
    (drm / "card1-HDMI-A-1" / "status").write_text("connected\n", encoding="utf-8")
    assert select_single_egl_vendor({}, drm_root=drm, egl_dir=egl) is None

    # Only NVIDIA output connected -> locks EGL to NVIDIA.
    (drm / "card2-eDP-1" / "status").write_text("disconnected\n", encoding="utf-8")
    assert select_single_egl_vendor({}, drm_root=drm, egl_dir=egl) == str(egl / "10_nvidia.json")


def _make_fake_plasma_wallpaper() -> Wallpaper:
    wp = Wallpaper.__new__(Wallpaper)
    wp.host = SimpleNamespace(
        i18n=SimpleNamespace(t=lambda k: k),
        settings=SimpleNamespace(
            theme="zen-archipelago",
            virtual_icons=[],
            virtual_bar_collapsed=False,
            virtual_bar_mode="auto",
        ),
        wallpaper_settings_message=lambda: {"t": "settings", "v": {}},
    )
    wp.log = MagicMock()
    wp.backend = "plasma-plugin"
    wp._theme_id = "zen-archipelago"
    wp._closed = False
    wp._ready = False
    wp._manual_pause = False
    wp._last_pause = -1
    wp._last_icons = '{"t":"icons","vis":true,"r":[[0,0,10,10]]}'
    wp._ui_rect = None
    wp._pause_busy = False
    wp._native_audio = MagicMock()
    wp.static_wallpaper = MagicMock()
    wp._static_timeout = 0
    wp._static_file = None
    wp._native_gl = None
    wp._native_headless = None
    wp._native_video = None
    wp._virtual_overlay = None
    wp.window = None
    wp._apply_input_region = MagicMock()
    wp._sync_native_audio = MagicMock()
    wp._poll_pause_once = MagicMock()
    return wp


def test_plasma_pause_state_file_and_theme_switch(tmp_path, monkeypatch) -> None:
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path))
    wp = _make_fake_plasma_wallpaper()

    wp.load_theme("istanbul")
    assert wp._theme_id == "istanbul"
    wp.set_settings({"speed": 1.2})

    # Toggling manual pause writes ~/.cache/deskland/pause.json cleanly.
    wp.set_manual_pause(True)
    data = json.loads(plasma_pause_path().read_text(encoding="utf-8"))
    assert data["paused"] is True

    wp.set_manual_pause(False)
    data = json.loads(plasma_pause_path().read_text(encoding="utf-8"))
    assert data["paused"] is False

    wp.shutdown()
    data = json.loads(plasma_pause_path().read_text(encoding="utf-8"))
    assert data["paused"] is False


def test_app_save_snapshot_skips_slow_wallpaper_renderer(tmp_path, monkeypatch) -> None:
    from deskland_linux import app as app_mod

    saved: list[tuple[str, str]] = []
    copied: list[object] = []
    posted: list[dict[str, object]] = []

    monkeypatch.setattr(app_mod, "pictures_dir", lambda: tmp_path)
    monkeypatch.setattr(
        app_mod,
        "save_share",
        lambda data, dest, kind, _mime="": (saved.append((data, kind)), dest / "snap.png")[1],
    )
    monkeypatch.setattr(app_mod, "copy_image", lambda p: copied.append(p))

    host = app_mod.DesklandHost.__new__(app_mod.DesklandHost)
    host.log = MagicMock()
    host.wallpaper = MagicMock()
    host.i18n = SimpleNamespace(t=lambda k: k)
    host._post_settings = lambda payload: posted.append(payload)  # type: ignore[method-assign]

    host.on_settings_message(
        json.dumps({"t": "saveSnapshot", "thumb": "data:thumb", "png": "data:png"})
    )

    host.wallpaper.request_snapshot.assert_not_called()
    assert saved == [("data:png", "image")]
    assert len(copied) == 1
    assert posted[0]["ok"] is True
    assert posted[0]["thumb"] == "data:thumb"
