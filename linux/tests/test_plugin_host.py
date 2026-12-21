"""Unit tests for the Linux out-of-process `plugin_host` protocol helpers."""

from __future__ import annotations

import tempfile
from pathlib import Path

import pytest

from deskland_linux.plugin_host import (
    MAX_PLUGIN_HEIGHT,
    MAX_PLUGIN_PIXELS,
    MAX_PLUGIN_WIDTH,
    ShmFrameBuffer,
    clamp_plugin_size,
    is_allowed_plugin_message,
)


def test_clamp_plugin_size_enforces_bounds_and_aspect() -> None:
    assert clamp_plugin_size(1920, 1080) == (1920, 1080)
    assert clamp_plugin_size(3840, 2160) == (3840, 2160)
    w, h = clamp_plugin_size(8000, 4000)
    assert w <= MAX_PLUGIN_WIDTH and h <= MAX_PLUGIN_HEIGHT
    assert w * h <= MAX_PLUGIN_PIXELS
    with pytest.raises(ValueError):
        clamp_plugin_size(0, 1080)
    with pytest.raises(ValueError):
        clamp_plugin_size(50_000, 50_000)


def test_plugin_message_filter_allows_scene_events_only() -> None:
    assert is_allowed_plugin_message('{"t":"settings","v":{}}')
    assert is_allowed_plugin_message('{"t":"icons","vis":true,"r":[]}')
    assert is_allowed_plugin_message('{"t":"lowMode","v":true}')
    assert not is_allowed_plugin_message('{"t":"hostCaps","hwnd":123}')
    assert not is_allowed_plugin_message('{"t":"customGl","entry":"libx.so"}')
    assert not is_allowed_plugin_message("not-json")


def test_shm_frame_buffer_roundtrip_is_tear_free() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "frames.shm"
        cap = 64 * 64 * 4
        writer = ShmFrameBuffer.create(path, cap)
        reader = ShmFrameBuffer.open(path)
        try:
            assert reader.read_frame_if_newer(0) is None
            px = bytes([0xAB]) * (4 * 4 * 4)
            writer.write_frame(4, 4, px)
            res = reader.read_frame_if_newer(0)
            assert res is not None
            seq, w, h, data = res
            assert (seq, w, h) == (1, 4, 4)
            assert data == px
            assert reader.read_frame_if_newer(seq) is None
            with pytest.raises(ValueError):
                writer.write_frame(128, 128, bytes(128 * 128 * 4))
        finally:
            reader.close()
            writer.close()
