"""Tests for Linux Native Rust + OpenGL 3.3 Core bridge and fallback behavior."""

from __future__ import annotations

from pathlib import Path

import pytest

from deskland_linux.native_gl import (
    NATIVE_GL_THEMES,
    NativeGlHeadless,
    NativeGlLibrary,
    find_native_gl_library,
    is_native_gl_theme,
    should_use_native_gl,
)
from deskland_linux.native_settings import SettingsI18n, format_param_value, is_toggle_param


def test_should_use_native_gl_routing():
    for tid in ("papercut", "meadow", "beach", "istanbul", "studio-glass", "liquidglass", "ai-mascots", "eye-within-words", "cosmic-eye", "ascii-clownfish", "ascii-jellyfish", "ascii-shark", "ascii-lotus", "ascii-cat-knight", "turkish-flag", "lull-focus", "lily", "lavalamp"):
        assert is_native_gl_theme(tid)
        assert should_use_native_gl(tid, available=True)

    assert is_toggle_param({"key": "autoBlink", "min": 0, "max": 1, "step": 1})
    assert is_toggle_param({"key": "showCodePanel", "type": "toggle"})

    # Custom video themes are routed to native video, not Rust GL
    assert not should_use_native_gl("custom-video-bg", available=True, theme_meta={"engine": "native-video"})
    assert not is_native_gl_theme("custom-video-bg", {"engine": "native-video"})

    # Custom GLSL / Rust plugin themes route to native GL
    assert should_use_native_gl("custom-shader", available=True, theme_meta={"engine": "opengl-glsl"})
    assert should_use_native_gl("custom-plugin", available=True, theme_meta={"engine": "opengl-rust"})

    # Missing library returns False
    assert not should_use_native_gl("papercut", available=False)
    assert not should_use_native_gl("ai-mascots", available=False)


def test_is_native_gl_theme_for_builtins_and_custom_gl():
    assert is_native_gl_theme("software-world")
    assert is_native_gl_theme("papercut")
    assert not is_native_gl_theme("custom-unknown-theme")
    assert is_native_gl_theme("custom-shader", {"engine": "opengl-glsl"})


def test_native_settings_i18n_and_param_formatting():
    tr = SettingsI18n(code="tr")
    assert tr.ui("rustOpenGl") == "Rust OpenGL"
    assert "Kâğıt" in tr.theme_name("papercut")
    assert tr.group_name("papercut", 0) != ""
    assert tr.param_label("papercut", "time") != ""
    opts = tr.param_options("papercut", "time", ["0", "1", "2", "3", "4"])
    assert len(opts) == 5 and opts[0] != "0"

    assert is_toggle_param({"key": "showBoy", "min": 0, "max": 1, "step": 1, "default": 1})
    assert not is_toggle_param({"key": "flow", "min": 0, "max": 2, "step": 0.1, "default": 1})
    assert not is_toggle_param({"key": "palette", "options": ["A", "B"], "default": 0})
    assert format_param_value({"step": 0.05, "format": "times"}, 1.25) == "1.25×"
    assert format_param_value({"step": 0.05, "format": "pct"}, 0.75) == "75%"
    assert format_param_value({"step": 1, "unit": "px"}, 18) == "18px"


def test_live_libdiyardesk_gl_headless_png_render(tmp_path: Path):
    lib_path = find_native_gl_library()
    if lib_path is None:
        pytest.skip("libdiyardesk_gl.so not built yet")

    lib = NativeGlLibrary.get(force_reload=True)
    assert lib is not None
    assert lib.path == lib_path
    for tid in NATIVE_GL_THEMES:
        assert lib.is_native_theme(tid), f"Rust library did not recognize native theme {tid}"
    assert not lib.is_native_theme("custom-html-theme")

    headless = NativeGlHeadless(320, 180, 1.0)
    try:
        headless.post_json({"t": "theme", "id": "istanbul"})
        headless.post_json({"t": "icons", "vis": True, "r": [[24, 24, 80, 96]]})
        out_png = tmp_path / "istanbul_linux_gl.png"
        assert headless.render_to_png(out_png, dt=0.033)
        assert out_png.is_file()
        raw = out_png.read_bytes()
        assert raw[:8] == b"\x89PNG\r\n\x1a\n"
        assert len(raw) > 2000
    finally:
        headless.destroy()


def test_frame_pacer_throttles_and_recovers_from_stall():
    from deskland_linux.native_gl import FramePacer

    pacer = FramePacer(target_fps=30, stall_sec=1.2)
    pacer.reset(10.0)
    # First frame queues immediately and marks render_pending
    assert pacer.should_queue_render(1_000_000, 10.0) is True
    assert pacer.render_pending is True
    # Subsequent frame while still pending is suppressed (no commit stacking)
    assert pacer.should_queue_render(1_040_000, 10.04) is False

    # Render completes -> dt clamped & next frame throttled to ~30fps
    dt = pacer.on_render_complete(10.033)
    assert 0.03 <= dt <= 0.04
    assert pacer.render_pending is False
    assert pacer.should_queue_render(1_016_000, 10.049) is False
    assert pacer.should_queue_render(1_035_000, 10.068) is True

    # Stall recovery after stall_sec (e.g. OBS/PipeWire DMA-BUF renegotiation)
    assert pacer.should_queue_render(1_500_000, 10.5) is False
    assert pacer.should_queue_render(2_400_000, 11.4) is True
    assert pacer.is_stalled(11.4) is True

    # Low-power mode caps effective FPS at 15
    pacer.set_low_mode(True)
    assert pacer.effective_fps == 15


def test_custom_glsl_and_rust_plugin_live_headless_render(tmp_path: Path):
    """End-to-end test: zip & import BOTH example GLSL + Rust cdylib themes and render via libdiyardesk_gl.so."""
    import shutil
    import zipfile
    from deskland_linux.config import repo_root
    from deskland_linux.importer import import_theme_file
    from deskland_linux.native_gl import (
        NativeGlHeadless,
        NativeGlLibrary,
        build_custom_gl_message,
        is_custom_gl_theme,
        should_use_native_gl,
    )

    if not NativeGlLibrary.is_available():
        pytest.skip("libdiyardesk_gl.so not built")

    examples = repo_root() / "examples" / "custom-gl-themes"
    custom_dir = tmp_path / "custom_themes"

    # 1. Pack & import example GLSL shader theme
    glsl_src = examples / "neon-icons-glsl"
    glsl_zip = tmp_path / "neon-icons-glsl.deskland"
    with zipfile.ZipFile(glsl_zip, "w") as zf:
        for p in glsl_src.rglob("*"):
            if p.is_file():
                zf.write(p, p.relative_to(glsl_src).as_posix())

    glsl_meta = import_theme_file(glsl_zip, custom_dir=custom_dir)
    assert is_custom_gl_theme(glsl_meta) is True
    assert should_use_native_gl(
        glsl_meta["id"], available=True, theme_meta=glsl_meta
    ) is True
    glsl_msg = build_custom_gl_message(glsl_meta)
    assert glsl_msg is not None and glsl_msg["engine"] == "opengl-glsl"

    try:
        headless = NativeGlHeadless(320, 180, 1.0)
    except RuntimeError as exc:
        pytest.skip(f"Headless EGL unavailable: {exc}")

    try:
        headless.post_json({"t": "theme", "id": glsl_meta["id"]})
        headless.post_json(glsl_msg)
        headless.post_json({"t": "settings", "v": {"speed": 1.2, "glow": 1.4, "accent": "#32c5b8"}})
        headless.post_json({"t": "icons", "vis": True, "r": [[40, 40, 110, 120], [180, 60, 250, 140]]})
        glsl_png_path = tmp_path / "glsl.png"
        assert headless.render_to_png(glsl_png_path, dt=0.05) is True
        png_glsl = glsl_png_path.read_bytes()
        assert png_glsl.startswith(b"\x89PNG\r\n\x1a\n")
        assert len(png_glsl) > 500

        # 2. Pack, compile with cargo, import & live-render example Rust cdylib plugin!
        if shutil.which("cargo"):
            rust_src = examples / "aurora-pulse-rust"
            rust_zip = tmp_path / "aurora-pulse-rust.deskland"
            with zipfile.ZipFile(rust_zip, "w") as zf:
                for p in rust_src.rglob("*"):
                    if p.is_file() and "target" not in p.parts:
                        zf.write(p, p.relative_to(rust_src).as_posix())

            rust_meta = import_theme_file(
                rust_zip, custom_dir=custom_dir, allow_native_code=True
            )
            assert rust_meta["engine"] == "opengl-rust"
            rust_msg = build_custom_gl_message(rust_meta)
            assert rust_msg is not None and rust_msg["engine"] == "opengl-rust"

            headless.post_json({"t": "theme", "id": rust_meta["id"]})
            headless.post_json(rust_msg)
            headless.post_json({"t": "settings", "v": {"speed": 1.5, "intensity": 1.3}})
            rust_png_path = tmp_path / "rust.png"
            assert headless.render_to_png(rust_png_path, dt=0.05) is True
            png_rust = rust_png_path.read_bytes()
            assert png_rust.startswith(b"\x89PNG\r\n\x1a\n")
            assert len(png_rust) > 500
            assert png_rust != png_glsl
    finally:
        headless.destroy()


def test_parse_gnome_shell_windows_filters_wallpaper_and_small_windows():
    from deskland_linux.windows import parse_gnome_shell_windows

    raw = (
        '[[101, 200, 140, 1100, 760, "firefox"],'
        '[102, 10, 10, 40, 30, "tiny"],'
        '[103, 0, 0, 1920, 1080, "DiyarDeskWallpaper"]]'
    )
    wins = parse_gnome_shell_windows(raw)
    assert len(wins) == 1
    assert wins[0].wid == 101
    assert wins[0].as_wire_list(scale=1.0) == [101, 200, 140, 1100, 760]


