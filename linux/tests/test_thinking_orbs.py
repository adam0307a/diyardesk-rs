"""Tests for the ThinkingOrbs theme schema, translations, and X11 hover."""

from __future__ import annotations

import json
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import MagicMock

from deskland_linux import wallpaper as wallpaper_mod
from deskland_linux.config import Log, ThemeRegistry
from deskland_linux.wallpaper import Wallpaper

REPO_ROOT = Path(__file__).resolve().parents[2]
RESOURCES = REPO_ROOT / "resources"


def test_thinking_orbs_registry_and_assets_exist(tmp_path: Path) -> None:
    themes_data = json.loads((RESOURCES / "themes.json").read_text(encoding="utf-8"))
    by_id = {t["id"]: t for t in themes_data["themes"]}
    assert "thinking-orbs" in by_id

    theme = by_id["thinking-orbs"]
    assert theme["status"] == "ready"
    assert theme["product"] == "free"
    assert theme["adaptive"] is True
    assert theme["credit"] == {
        "prefix": "Thanks to",
        "label": "https://github.com/haplollc",
        "url": "https://github.com/haplollc",
    }
    assert (RESOURCES / "thumbs" / "thinking-orbs.webp").is_file()

    params = {p["key"]: p for g in theme["groups"] for p in g["params"]}
    assert params["orbDesign"]["values"] == [
        "working",
        "searching",
        "solving",
        "listening",
        "connecting",
        "weaving",
        "composing",
        "breathing",
        "shaping",
    ]
    assert len(params["orbDesign"]["options"]) == 9
    assert params["orbDesign"]["default"] == "searching"
    assert params["palette"]["values"] == [
        "monochrome-dark",
        "monochrome-light",
        "cobalt",
        "amber",
        "emerald",
    ]

    reg = ThemeRegistry(RESOURCES, Log(tmp_path / "dummy.log"))
    assert reg.allowed("thinking-orbs") is True


def test_thinking_orbs_i18n_parity() -> None:
    themes_data = json.loads((RESOURCES / "themes.json").read_text(encoding="utf-8"))
    theme = next(t for t in themes_data["themes"] if t["id"] == "thinking-orbs")
    base_params = {p["key"]: p for g in theme["groups"] for p in g["params"]}

    for lang_code in ("en", "tr"):
        i18n_data = json.loads((RESOURCES / "i18n" / f"{lang_code}.json").read_text(encoding="utf-8"))
        entry = i18n_data["themes"]["thinking-orbs"]
        assert entry["name"]
        assert entry["desc"]
        assert len(entry["groups"]) == len(theme["groups"])
        for key, param in base_params.items():
            assert key in entry["params"], f"{key} missing in {lang_code}"
            assert entry["params"][key]["label"]
            if "options" in param:
                assert len(entry["params"][key]["options"]) == len(param["options"])


def test_x11_pointer_occlusion_and_forwarding(monkeypatch) -> None:
    desktop_hint = wallpaper_mod.Gdk.WindowTypeHint.DESKTOP
    normal_hint = wallpaper_mod.Gdk.WindowTypeHint.NORMAL
    iconified = wallpaper_mod.Gdk.WindowState.ICONIFIED

    fake_windows = [
        SimpleNamespace(
            is_visible=lambda: True,
            get_state=lambda: 0,
            get_type_hint=lambda: desktop_hint,
            get_geometry=lambda: (0, 0, 1920, 1080),
        ),
        SimpleNamespace(
            is_visible=lambda: True,
            get_state=lambda: iconified,
            get_type_hint=lambda: normal_hint,
            get_geometry=lambda: (400, 300, 600, 400),
        ),
        SimpleNamespace(
            is_visible=lambda: True,
            get_state=lambda: 0,
            get_type_hint=lambda: normal_hint,
            get_geometry=lambda: (500, 400, 300, 200),
        ),
    ]
    fake_screen = SimpleNamespace(get_window_stack=lambda: fake_windows)

    # Inside minimized or desktop window -> desktop is visible; inside visible normal window -> occluded
    assert Wallpaper._is_x11_point_over_desktop(fake_screen, 200, 200) is True
    assert Wallpaper._is_x11_point_over_desktop(fake_screen, 450, 350) is True
    assert Wallpaper._is_x11_point_over_desktop(fake_screen, 600, 500) is False

    wp = Wallpaper.__new__(Wallpaper)
    wp._closed = False
    wp.backend = "x11"
    wp._ready = True
    wp._last_pause = 0
    wp.geo = SimpleNamespace(x=0, y=0, width=1920, height=1080)
    wp._native_gl = MagicMock()
    wp._pointer_active = False
    wp._last_pointer = None
    wp._pointer_timeout = 0

    pos = {"x": 240, "y": 320}
    fake_pointer = SimpleNamespace(get_position=lambda: (fake_screen, pos["x"], pos["y"]))
    fake_seat = SimpleNamespace(get_pointer=lambda: fake_pointer)
    fake_display = SimpleNamespace(get_default_seat=lambda: fake_seat)
    monkeypatch.setattr(wallpaper_mod.Gdk.Display, "get_default", staticmethod(lambda: fake_display))

    assert wp._poll_x11_pointer() is True
    wp._native_gl.dispatch_mouse.assert_called_once_with(0, 240.0, 320.0)

    # Moving onto an occluding normal window emits leave once
    wp._native_gl.reset_mock()
    pos["x"], pos["y"] = 600, 500
    assert wp._poll_x11_pointer() is True
    wp._native_gl.dispatch_mouse.assert_called_once_with(3, -1.0, -1.0)
    assert wp._pointer_active is False

    # Subsequent occluded ticks do not spam leave
    wp._native_gl.reset_mock()
    assert wp._poll_x11_pointer() is True
    wp._native_gl.dispatch_mouse.assert_not_called()
