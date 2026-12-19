"""Wallpaper surface: Native Rust OpenGL 3.3 / hardware video + X11/layer-shell/static attachment."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import threading
import time
from pathlib import Path
from typing import Any, Callable

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("Gio", "2.0")

from gi.repository import Gdk, Gio, GLib, Gtk  # noqa: E402

from .audio import NativeAudioPlayer, resolve_theme_audio_path  # noqa: E402
from .config import config_dir, resources_dir  # noqa: E402
from .desktop_env import (  # noqa: E402
    COSMIC_PANEL_INSETS,
    is_cosmic_desktop,
    select_wallpaper_backend,
)
from .displays import MonitorInfo, detect_compositor_monitors  # noqa: E402
from .icons import make_adapter  # noqa: E402
from .mpv_player import MpvVideoBackend, create_native_video_widget, find_theme_video_file  # noqa: E402
from .native_gl import (  # noqa: E402
    NativeGlArea,
    NativeGlHeadless,
    NativeGlLibrary,
    build_custom_gl_message,
    should_use_native_gl,
)
from .pause import PauseMonitor  # noqa: E402
from .power import PowerMonitor, PowerState  # noqa: E402
from .scheduler import compute_solar_phase, detect_os_dark_mode  # noqa: E402
from .static_wallpaper import StaticWallpaper  # noqa: E402
from .sysbridge import LocalAudioMeter, SystemStatsSampler  # noqa: E402
from .virtual_icons import VirtualIconsOverlay, merge_host_and_virtual_icons  # noqa: E402
from .watchdog import ResourceWatchdog, find_monitored_pids, sample_processes  # noqa: E402
from .windows import (  # noqa: E402
    detect_active_windows,
    detect_workspace_state,
    query_gnome_shell_windows_async,
)


def plasma_pause_path() -> Path:
    """Return path to the KDE Plasma wallpaper manual-pause state file."""
    base = Path(os.environ.get("XDG_CACHE_HOME") or (Path.home() / ".cache"))
    return base / "deskland" / "pause.json"


def load_layer_shell():
    try:
        gi.require_version("GtkLayerShell", "0.1")
        from gi.repository import GtkLayerShell  # noqa: F401

        # Compositors without wlr-layer-shell (e.g. GNOME Shell / Mutter) still
        # ship the library and assert inside init_for_window() if not guarded.
        if hasattr(GtkLayerShell, "is_supported") and not GtkLayerShell.is_supported():
            return None
        return GtkLayerShell
    except (ValueError, ImportError):
        return None


def _is_x11_display() -> bool:
    display = Gdk.Display.get_default()
    if display is not None:
        name = type(display).__name__.lower()
        if "x11" in name:
            return True
        if "wayland" in name:
            return False
    return bool(os.environ.get("DISPLAY")) and not os.environ.get("WAYLAND_DISPLAY")


def _has_plasma_wallpaper_plugin(plugin_id: str = "org.deskland.preview") -> bool:
    data_home = Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local" / "share"))
    candidates = [data_home / "plasma" / "wallpapers" / plugin_id]
    for base in os.environ.get("XDG_DATA_DIRS", "/usr/local/share:/usr/share").split(":"):
        if base:
            candidates.append(Path(base) / "plasma" / "wallpapers" / plugin_id)
    return any((c / "metadata.json").is_file() for c in candidates)


def call_gnome_shell_extension(method: str, timeout_ms: int = 300) -> Any | None:
    """Invoke a zero-arg method on org.deskland.GnomeShell and unpack the result."""
    try:
        bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        res = bus.call_sync(
            "org.deskland.GnomeShell",
            "/org/deskland/GnomeShell",
            "org.deskland.GnomeShell",
            method,
            None,
            None,
            Gio.DBusCallFlags.NO_AUTO_START,
            timeout_ms,
            None,
        )
        unpacked = res.unpack()
        return unpacked[0] if unpacked else None
    except Exception:
        return None


def has_gnome_wallpaper_extension() -> bool:
    return call_gnome_shell_extension("Ping") == "ok"


def compute_caelestia_insets(shell_config: dict[str, Any] | None = None) -> tuple[int, int, int, int]:
    """Return safe (top, right, bottom, left) px to clear Caelestia's empty-workspace drawer mask."""
    cfg = shell_config if isinstance(shell_config, dict) else {}
    border_cfg = cfg.get("border") if isinstance(cfg.get("border"), dict) else {}
    try:
        border_thickness = max(0, int(border_cfg.get("thickness", 10)))
    except (TypeError, ValueError):
        border_thickness = 10

    defaults = {"dashboard": 50, "launcher": 50, "session": 30, "sidebar": 80}
    thresholds: list[int] = [0]
    for panel, default_val in defaults.items():
        panel_cfg = cfg.get(panel) if isinstance(cfg.get(panel), dict) else {}
        if panel_cfg.get("enabled", True):
            try:
                thresholds.append(max(0, int(panel_cfg.get("dragThreshold", default_val))))
            except (TypeError, ValueError):
                thresholds.append(default_val)

    drag_padding = max(thresholds)
    if drag_padding <= 0:
        return (0, 0, 0, 0)

    edge = border_thickness + drag_padding + 8
    # Caelestia places its left bar inside bar.clampedWidth (~48px) before dragMaskPadding.
    left = edge + 48
    return (edge, edge, edge, left)


def _has_layer_namespace(layers_data: Any, target: str) -> bool:
    if not isinstance(layers_data, dict):
        return False
    for monitor_info in layers_data.values():
        if not isinstance(monitor_info, dict):
            continue
        levels = monitor_info.get("levels")
        if not isinstance(levels, dict):
            continue
        for level_key in ("2", "3", "top", "overlay"):
            entries = levels.get(level_key)
            if not isinstance(entries, list):
                continue
            for entry in entries:
                if isinstance(entry, dict) and entry.get("namespace") == target:
                    return True
    return False


def detect_layer_shell_safe_insets(
    backend: str,
    layers_data: Any = None,
    caelestia_cfg: dict[str, Any] | None = None,
) -> tuple[int, int, int, int]:
    """Detect edge zones captured by upper layer-shell/shell panels."""
    if backend not in ("layer-shell", "gnome-shell"):
        return (0, 0, 0, 0)

    raw_override = os.environ.get("DESKLAND_SAFE_INSETS", "").strip()
    if raw_override:
        parts = [p.strip() for p in raw_override.split(",")]
        if len(parts) == 4:
            try:
                vals = tuple(max(0, min(400, int(p))) for p in parts)
                return (vals[0], vals[1], vals[2], vals[3])
            except ValueError:
                pass

    if backend == "gnome-shell":
        # GNOME Shell's top bar (~32px) sits above the wallpaper surface.
        return (36, 0, 0, 0)

    if backend == "layer-shell" and is_cosmic_desktop():
        # COSMIC's default top panel sits above the background layer.
        return COSMIC_PANEL_INSETS

    if layers_data is None:
        if not os.environ.get("HYPRLAND_INSTANCE_SIGNATURE"):
            return (0, 0, 0, 0)
        hyprctl = shutil.which("hyprctl")
        if not hyprctl:
            return (0, 0, 0, 0)
        try:
            proc = subprocess.run(
                [hyprctl, "-j", "layers"],
                capture_output=True,
                text=True,
                timeout=1.5,
                check=False,
            )
            if proc.returncode != 0 or not proc.stdout:
                return (0, 0, 0, 0)
            layers_data = json.loads(proc.stdout)
        except (OSError, subprocess.SubprocessError, ValueError):
            return (0, 0, 0, 0)

    if not _has_layer_namespace(layers_data, "caelestia-drawers"):
        return (0, 0, 0, 0)

    if caelestia_cfg is None:
        cfg_path = (
            Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config"))
            / "caelestia"
            / "shell.json"
        )
        try:
            if cfg_path.is_file():
                caelestia_cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            caelestia_cfg = None

    return compute_caelestia_insets(caelestia_cfg)


def primary_geometry() -> tuple[Any, int]:
    display = Gdk.Display.get_default()
    if display is None:
        raise RuntimeError("GDK display yok")
    monitor = display.get_primary_monitor() or display.get_monitor(0)
    if monitor is None:
        raise RuntimeError("Monitör bulunamadı")
    return monitor.get_geometry(), max(1, monitor.get_scale_factor())


class Wallpaper:
    """Owns the native OpenGL / video wallpaper surface and all host <-> renderer messages."""

    def __init__(
        self,
        host: Any,
        log: Any,
        backend: str = "auto",
        adapter: str | None = None,
        monitor_info: MonitorInfo | None = None,
        gdk_monitor: Any = None,
        is_primary: bool = True,
        theme_id: str | None = None,
    ) -> None:
        self.host = host
        self.log = log
        self._theme_id = str(
            theme_id
            or getattr(getattr(self.host, "settings", None), "theme", "")
            or "papercut"
        )
        self._native_gl: NativeGlArea | None = None
        self._native_headless: NativeGlHeadless | None = None
        self._virtual_overlay: VirtualIconsOverlay | None = None
        self._real_icons_raw: tuple[bool, list[list[int]], list[str]] = (False, [], [])
        self._ui_rects: list[tuple[int, int, int, int]] = []
        self._adapter_lock = threading.Lock()
        self._adapter = adapter
        self._last_icons: str | None = None
        self._last_pause: int = -1
        self._manual_pause = False
        self._ready = False
        self._icon_busy = False
        self._pause_busy = False
        self._static_timeout = 0
        self._static_file: Path | None = None
        self._icon_timeout = 0
        self._pause_timeout = 0
        self._window_timeout = 0
        self._win_busy = False
        self._pointer_timeout = 0
        self._pointer_active = False
        self._last_pointer: tuple[int, int] | None = None
        self._low_mode = bool(getattr(getattr(self.host, "settings", None), "low_mode", False))
        self._disable_auto_pause = bool(getattr(getattr(self.host, "settings", None), "disable_auto_pause", False))
        self._closed = False
        self._is_primary = bool(is_primary)

        if monitor_info is not None:
            geo = Gdk.Rectangle()
            geo.x = monitor_info.x
            geo.y = monitor_info.y
            geo.width = monitor_info.width
            geo.height = monitor_info.height
            scale: float = float(monitor_info.scale)
        else:
            geo, int_scale = primary_geometry()
            scale = float(int_scale)
            # Prefer exact fractional scale from Wayland compositor when available.
            for cm in detect_compositor_monitors():
                if cm.primary:
                    scale = float(cm.scale)
                    break
        self.geo = geo
        self.scale = scale
        self.screen_w = max(1, int(round(geo.width * scale)))
        self.screen_h = max(1, int(round(geo.height * scale)))
        self.monitor = gdk_monitor or (
            Gdk.Display.get_default().get_primary_monitor()
            or Gdk.Display.get_default().get_monitor(0)
        )
        self.icon_adapter = make_adapter(
            self.host.desktop_dir(),
            scale,
            self.screen_w,
            self.screen_h,
            origin_x=geo.x,
            origin_y=geo.y,
            forced=self._adapter,
        )
        self.pause_monitor = PauseMonitor(
            int(round(geo.x * scale)),
            int(round(geo.y * scale)),
            self.screen_w,
            self.screen_h,
            scale,
            log,
        )
        self.pause_monitor.low_mode = self._low_mode
        self.power_monitor = PowerMonitor()
        self.resource_watchdog = ResourceWatchdog()
        self._last_watchdog_check = 0.0
        self.mpv_backend = MpvVideoBackend(log)
        self._native_video: Any = None
        self.stats_sampler = SystemStatsSampler()
        self.audio_meter = LocalAudioMeter()
        self._last_stats_ts = 0.0
        self.backend = self._select_backend(backend)
        self._safe_insets = detect_layer_shell_safe_insets(self.backend)
        self.static_wallpaper = StaticWallpaper(log)
        self._native_audio = NativeAudioPlayer(log)
        self.window: Gtk.Window | None = None
        self._ui_rect: tuple[int, int, int, int] | None = None
        self._create_surface()
        self.log.write(
            f"Duvar kağıdı yüzeyi: backend={self.backend}, "
            f"ekran={self.screen_w}x{self.screen_h}@{scale}, "
            f"simge adaptörü={self.icon_adapter.name}"
        )
        self._reschedule_poll_timers()

    def _is_low_mode(self) -> bool:
        settings = getattr(self.host, "settings", None)
        if settings is not None and hasattr(settings, "low_mode"):
            self._low_mode = bool(settings.low_mode)
        return bool(getattr(self, "_low_mode", False))

    def _reschedule_poll_timers(self) -> None:
        if getattr(self, "_icon_timeout", 0):
            GLib.source_remove(self._icon_timeout)
            self._icon_timeout = 0
        if getattr(self, "_pause_timeout", 0):
            GLib.source_remove(self._pause_timeout)
            self._pause_timeout = 0
        if getattr(self, "_window_timeout", 0):
            GLib.source_remove(self._window_timeout)
            self._window_timeout = 0
        if getattr(self, "_pointer_timeout", 0):
            GLib.source_remove(self._pointer_timeout)
            self._pointer_timeout = 0
        if self._closed:
            return
        low = self._is_low_mode()
        if self.backend == "plasma-plugin":
            icon_interval = 3500 if low else 2000
        else:
            icon_interval = 1500 if low else 400
        pause_interval = 1000 if low else 500
        self._icon_timeout = GLib.timeout_add(icon_interval, self._poll_icons)
        self._pause_timeout = GLib.timeout_add(pause_interval, self._poll_pause)
        if self.backend != "plasma-plugin":
            gnome_fast = "gnome" in (os.environ.get("XDG_CURRENT_DESKTOP") or "").lower()
            win_interval = (120 if low else 33) if gnome_fast else (200 if low else 90)
            self._window_timeout = GLib.timeout_add(win_interval, self._poll_windows_fast)
        if self.backend == "x11":
            pointer_interval = 80 if low else 40
            self._pointer_timeout = GLib.timeout_add(pointer_interval, self._poll_x11_pointer)

    def _write_plasma_pause(self, paused: bool) -> None:
        path = plasma_pause_path()
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            tmp = path.with_suffix(".json.tmp")
            tmp.write_text(
                json.dumps({"paused": bool(paused), "ts": int(time.time() * 1000)}),
                encoding="utf-8",
            )
            os.replace(tmp, path)
        except OSError as exc:
            self.log.exception("Plasma pause durumu yazılamadı", exc)

    # ---------------------------------------------------------------- surface
    def _select_backend(self, requested: str) -> str:
        return select_wallpaper_backend(
            requested,
            os.environ,
            has_plasma_plugin=_has_plasma_wallpaper_plugin(),
            has_gnome_extension=has_gnome_wallpaper_extension(),
            has_layer_shell=load_layer_shell() is not None,
        )

    def _ensure_plasma_plugin(self) -> None:
        dbus = "qdbus6" if shutil.which("qdbus6") else "qdbus"
        if not shutil.which(dbus):
            return
        script = (
            "var ds = desktops();"
            "for (var i = 0; i < ds.length; i++) {"
            'if (ds[i].wallpaperPlugin !== "org.deskland.preview") {'
            'ds[i].wallpaperPlugin = "org.deskland.preview";'
            "}"
            "}"
        )
        try:
            subprocess.run(
                [
                    dbus,
                    "org.kde.plasmashell",
                    "/PlasmaShell",
                    "org.kde.PlasmaShell.evaluateScript",
                    script,
                ],
                capture_output=True,
                timeout=5,
                check=False,
            )
        except (OSError, subprocess.SubprocessError):
            pass

    def _attach_layer_shell(
        self, window: Gtk.Window, layer_shell: Any, namespace: str
    ) -> None:
        layer_shell.init_for_window(window)
        layer_shell.set_namespace(window, namespace)
        layer = layer_shell.Layer.BACKGROUND
        if namespace == "deskland":
            override = os.environ.get("DESKLAND_LAYER", "").lower()
            if override in ("background", "bottom", "top", "overlay"):
                layer = getattr(layer_shell.Layer, override.upper())
        layer_shell.set_layer(window, layer)
        for edge in (
            layer_shell.Edge.TOP,
            layer_shell.Edge.BOTTOM,
            layer_shell.Edge.LEFT,
            layer_shell.Edge.RIGHT,
        ):
            layer_shell.set_anchor(window, edge, True)
        layer_shell.set_exclusive_zone(window, -1)
        layer_shell.set_keyboard_mode(window, layer_shell.KeyboardMode.NONE)
        if self.monitor is not None:
            layer_shell.set_monitor(window, self.monitor)

    def _create_surface(self) -> None:
        if self.backend == "plasma-plugin":
            # org.deskland.preview renders live inside plasmashell via libdiyardesk_plasma_gl.so
            # and reads settings.json + icons.json directly.
            self._ensure_plasma_plugin()
            self._write_plasma_pause(self._manual_pause)
            self.log.write("KDE Plasma yerel OpenGL duvar kağıdı eklentisi aktif: org.deskland.preview")
            return
        if self.backend == "static":
            self.log.write("Statik headless Rust OpenGL modu aktif (--static / fallback)")
            return

        window = Gtk.Window(type=Gtk.WindowType.TOPLEVEL)
        window.set_title("DiyarDeskWallpaper")
        window.set_decorated(False)
        window.set_resizable(False)
        window.set_skip_taskbar_hint(True)
        window.set_skip_pager_hint(True)
        window.set_accept_focus(False)
        window.set_focus_on_map(False)
        window.set_can_focus(False)
        window.connect("realize", self._on_realize)

        if self.backend == "layer-shell":
            layer_shell = load_layer_shell()
            if layer_shell is None:
                self.backend = "x11" if os.environ.get("DISPLAY") else "static"
                return self._create_surface()
            self._attach_layer_shell(window, layer_shell, "deskland")
        elif self.backend == "gnome-shell":
            window.set_default_size(self.geo.width, self.geo.height)
            window.set_size_request(self.geo.width, self.geo.height)
            window.resize(self.geo.width, self.geo.height)
        else:
            window.set_type_hint(Gdk.WindowTypeHint.DESKTOP)
            window.set_keep_below(True)
            window.stick()
            window.set_default_size(self.geo.width, self.geo.height)
            window.set_size_request(self.geo.width, self.geo.height)
            window.move(self.geo.x, self.geo.y)
            window.resize(self.geo.width, self.geo.height)

        window.show_all()
        self.window = window
        if self.backend == "gnome-shell":
            GLib.idle_add(lambda: (call_gnome_shell_extension("LowerWallpaper"), False)[1])
        elif self.backend == "x11":
            GLib.timeout_add_seconds(2, self._keep_below)

    def _apply_input_region(self) -> None:
        if self._closed or self.window is None:
            return
        gdk_window = self.window.get_window()
        if gdk_window is None:
            return
        try:
            import cairo

            click_through_layer_shell = bool(os.environ.get("DESKLAND_CLICK_THROUGH"))
            if self.backend in ("layer-shell", "gnome-shell") and not click_through_layer_shell:
                # Wayland layer-shell desktops have no underlying desktop-icon
                # window, so allow pointer clicks/drags on uncovered desktop areas.
                region = cairo.Region(
                    cairo.RectangleInt(0, 0, max(1, self.geo.width), max(1, self.geo.height))
                )
                pass_through = False
            elif self.backend == "x11" and (
                getattr(self, "_ui_rects", None)
                or (
                    self._ui_rect is not None
                    and self._ui_rect[2] > 0
                    and self._ui_rect[3] > 0
                )
            ):
                region = cairo.Region()
                ui_rects = list(getattr(self, "_ui_rects", []) or [])
                if not ui_rects and self._ui_rect is not None:
                    ui_rects = [self._ui_rect]
                for x, y, w, h in ui_rects:
                    if w > 0 and h > 0:
                        region.union(cairo.RectangleInt(x, y, w, h))
                pass_through = False
            else:
                region = cairo.Region()
                pass_through = True

            targets: list[tuple[Any, Any]] = [
                (self.window, gdk_window),
            ]
            v_overlay = getattr(self, "_virtual_overlay", None)
            native_gl = getattr(self, "_native_gl", None)
            native_vid = getattr(self, "_native_video", None)
            active_widget = (
                v_overlay.widget
                if v_overlay is not None
                else (
                    native_gl.widget
                    if native_gl is not None
                    else (native_vid.widget if native_vid is not None else None)
                )
            )
            if active_widget is not None:
                targets.append((active_widget, active_widget.get_window()))
            try:
                for child_gw in gdk_window.get_children():
                    targets.append((None, child_gw))
            except (AttributeError, TypeError):
                pass

            for widget, gdk_win in targets:
                if widget is not None:
                    try:
                        widget.input_shape_combine_region(region)
                    except (AttributeError, TypeError):
                        pass
                if gdk_win is not None:
                    try:
                        gdk_win.set_pass_through(pass_through)
                    except (AttributeError, TypeError):
                        pass
                    try:
                        gdk_win.input_shape_combine_region(region, 0, 0)
                    except (AttributeError, TypeError):
                        pass
        except (ImportError, AttributeError, TypeError):
            pass

    def _on_ui_rect(self, raw: Any) -> None:
        if isinstance(raw, (list, tuple)) and len(raw) == 4:
            try:
                x, y, w, h = (int(raw[0]), int(raw[1]), int(raw[2]), int(raw[3]))
                if w > 0 and h > 0:
                    self._ui_rect = (x, y, w, h)
                    self._apply_input_region()
                    return
            except (TypeError, ValueError):
                pass
        self._ui_rect = None
        self._apply_input_region()

    @staticmethod
    def _on_x11_offscreen_realize(window: Gtk.Window, off_x: int, off_y: int) -> None:
        gdk_window = window.get_window()
        if gdk_window is not None:
            try:
                gdk_window.set_override_redirect(True)
            except (AttributeError, TypeError):
                pass
        window.move(off_x, off_y)

    def _on_realize(self, window: Gtk.Window) -> None:
        gdk_window = window.get_window()
        if gdk_window is None:
            return
        self._apply_input_region()
        if self.backend == "x11":
            try:
                gdk_window.set_type_hint(Gdk.WindowTypeHint.DESKTOP)
                gdk_window.lower()
            except (AttributeError, TypeError):
                pass

    def _keep_below(self) -> bool:
        if self._closed or self.backend != "x11" or self.window is None:
            return False
        gdk_window = self.window.get_window()
        if gdk_window is not None:
            try:
                gdk_window.lower()
            except (AttributeError, TypeError):
                pass
        return True

    # ---------------------------------------------------------------- native GL
    @property
    def native_gl_active(self) -> bool:
        native_gl = getattr(self, "_native_gl", None)
        native_hl = getattr(self, "_native_headless", None)
        return bool(
            (native_gl is not None and native_gl.is_running)
            or (native_hl is not None and native_hl.is_running)
            or native_gl is not None
        )

    def _should_use_native_gl(self, theme_id: str) -> bool:
        if self.backend == "plasma-plugin":
            return False
        themes = getattr(self.host, "themes", None)
        theme_meta = themes.find(theme_id) if themes is not None else None
        return should_use_native_gl(
            theme_id,
            available=NativeGlLibrary.is_available(),
            theme_meta=theme_meta,
        )

    def _post_active(self, payload: Any) -> None:
        native_gl = getattr(self, "_native_gl", None)
        native_hl = getattr(self, "_native_headless", None)
        native_vid = getattr(self, "_native_video", None)
        if native_gl is not None:
            native_gl.post_json(payload)
        elif native_hl is not None:
            native_hl.post_json(payload)
        elif native_vid is not None:
            try:
                data = json.loads(payload) if isinstance(payload, str) else payload
                if isinstance(data, dict):
                    kind = data.get("t")
                    if kind == "pause":
                        native_vid.set_paused(bool(data.get("v")))
                    elif kind == "settings":
                        params = data.get("v") or data.get("params") or {}
                        native_vid.update_params(
                            float(params.get("speed", 1.0)),
                            float(params.get("brightness", 1.0)),
                        )
            except Exception:
                pass

    def _attach_window_child(self, widget: Any) -> None:
        if self.window is None or widget is None:
            return
        try:
            for child in list(self.window.get_children()):
                if child is not widget:
                    self.window.remove(child)
        except Exception:
            pass
        if widget.get_parent() is None:
            self.window.add(widget)
        self.window.show_all()
        self._apply_input_region()

    def _stop_native_gl(self) -> None:
        v_overlay = getattr(self, "_virtual_overlay", None)
        if v_overlay is not None:
            try:
                parent = v_overlay.widget.get_parent()
                if parent is not None:
                    parent.remove(v_overlay.widget)
            except Exception:
                pass
            try:
                v_overlay.destroy()
            except Exception:
                pass
            self._virtual_overlay = None
        native_gl = getattr(self, "_native_gl", None)
        if native_gl is not None:
            try:
                parent = native_gl.widget.get_parent()
                if parent is not None:
                    parent.remove(native_gl.widget)
            except Exception:
                pass
            try:
                native_gl.destroy()
            except Exception:
                pass
            self._native_gl = None
        native_hl = getattr(self, "_native_headless", None)
        if native_hl is not None:
            try:
                native_hl.destroy()
            except Exception:
                pass
            self._native_headless = None

    def _merged_native_icons_message(self) -> dict[str, Any]:
        real_vis, real_rects, real_labels = getattr(
            self, "_real_icons_raw", (False, [], [])
        )
        settings = getattr(self.host, "settings", None)
        v_icons = list(getattr(settings, "virtual_icons", []) or [])
        v_mode = str(getattr(settings, "virtual_bar_mode", "auto") or "auto")
        scale = float(getattr(self, "scale", 1.0) or 1.0)
        vis, rects, labels = merge_host_and_virtual_icons(
            real_vis, real_rects, real_labels, v_icons, scale, mode=v_mode
        )
        msg: dict[str, Any] = {"t": "icons", "vis": vis, "r": rects}
        if any(labels):
            msg["n"] = labels
        return msg

    def push_merged_native_icons(self) -> None:
        if self._closed:
            return
        native_gl = getattr(self, "_native_gl", None)
        native_hl = getattr(self, "_native_headless", None)
        if native_gl is None and native_hl is None:
            return
        msg = self._merged_native_icons_message()
        encoded = json.dumps(msg, ensure_ascii=False, separators=(",", ":"))
        if native_gl is not None:
            native_gl.post_json(encoded)
        if native_hl is not None:
            native_hl.post_json(encoded)
            if self.backend == "static":
                self._schedule_static_render(180)
        self.host.on_icons_message(msg)

    def _on_overlay_virtual_icons_changed(
        self, icons: list[dict[str, Any]], persist: bool
    ) -> None:
        self.host.on_virtual_icons_saved(icons, persist=persist, source_wallpaper=self)
        self.push_merged_native_icons()

    def _on_overlay_ui_rects(self, rects: list[tuple[int, int, int, int]]) -> None:
        self._ui_rects = list(rects)
        self._apply_input_region()

    def _sync_native_gl_state(self, theme_id: str) -> None:
        low = self._is_low_mode()
        target = self._native_gl or self._native_headless
        if target is None:
            return
        target.set_low_mode(low)
        target.post_json({"t": "lowMode", "v": low})
        target.post_json({"t": "theme", "id": theme_id})
        themes = getattr(self.host, "themes", None)
        theme_meta = themes.find(theme_id) if themes is not None else None
        custom_gl_msg = build_custom_gl_message(theme_meta)
        if custom_gl_msg is not None:
            target.post_json(custom_gl_msg)
        settings = getattr(self.host, "settings", None)
        solar_sync = bool(getattr(settings, "solar_sync", False))
        target.post_json(compute_solar_phase(dark_mode=detect_os_dark_mode(), solar_sync=solar_sync))
        target.post_json(self.host.wallpaper_settings_message())
        self.push_merged_native_icons()
        if getattr(self, "_last_windows", None) is not None:
            target.post_json(self._last_windows)
        if getattr(self, "_last_workspace", None) is not None:
            target.post_json(self._last_workspace)
        v_overlay = getattr(self, "_virtual_overlay", None)
        if v_overlay is not None and settings is not None:
            real_vis, real_rects, _ = getattr(self, "_real_icons_raw", (False, [], []))
            v_overlay.set_state(
                list(getattr(settings, "virtual_icons", []) or []),
                mode=str(getattr(settings, "virtual_bar_mode", "auto") or "auto"),
                collapsed=getattr(settings, "virtual_bar_collapsed", None),
                has_real_icons=bool(real_vis and real_rects),
            )

    def _start_native_gl(self, theme_id: str) -> bool:
        if self._closed or not NativeGlLibrary.is_available():
            return False
        if self.backend == "static":
            if self._native_headless is None:
                try:
                    self._native_headless = NativeGlHeadless(
                        self.screen_w, self.screen_h, self.scale, log=self.log
                    )
                except Exception as exc:
                    self.log.exception("Headless Rust OpenGL başlatılamadı", exc)
                    self._native_headless = None
                    return False
            self._ready = True
            self._sync_native_gl_state(theme_id)
            self._sync_native_audio()
            self._last_icons = None
            self._last_pause = -1
            self._kick_polls()
            self._schedule_static_render(120)
            return True

        if self.window is None:
            return False
        if self._native_gl is None:
            try:
                self._native_gl = NativeGlArea(
                    self.screen_w,
                    self.screen_h,
                    self.scale,
                    on_message=self._on_message,
                    log=self.log,
                )
            except Exception as exc:
                self.log.exception("Gtk.GLArea Rust OpenGL başlatılamadı", exc)
                self._native_gl = None
                return False
            try:
                self._virtual_overlay = VirtualIconsOverlay(
                    self._native_gl.widget,
                    logical_w=self.geo.width,
                    logical_h=self.geo.height,
                    safe_insets=self._safe_insets,
                    on_icons_changed=self._on_overlay_virtual_icons_changed,
                    on_collapsed_changed=self.host.on_virtual_bar_collapsed,
                    on_pass_mouse=self._native_gl.dispatch_mouse,
                    on_ui_rects_changed=self._on_overlay_ui_rects,
                )
                self._attach_window_child(self._virtual_overlay.widget)
            except Exception as exc:
                self.log.exception("Sanal ikon katmanı başlatılamadı; doğrudan GL kullanılacak", exc)
                self._virtual_overlay = None
                self._attach_window_child(self._native_gl.widget)
        self._ready = True
        self._sync_native_gl_state(theme_id)
        self._sync_native_audio()
        self._last_icons = None
        self._last_pause = -1
        self._kick_polls()
        return True

    # ---------------------------------------------------------------- themes
    @property
    def theme_id(self) -> str:
        return self._theme_id

    def _should_use_native_video(self, theme_id: str) -> Path | None:
        if self.backend in ("plasma-plugin", "static"):
            return None
        themes = getattr(self.host, "themes", None)
        meta = themes.find(theme_id) if themes is not None else None
        if isinstance(meta, dict):
            eng = str(meta.get("engine") or "").strip().lower()
            mtype = str(meta.get("mediaType") or "").strip().lower()
            tdir = str(meta.get("themeDir") or "").strip()
            entry = str(meta.get("entry") or "").strip()
            if (eng == "native-video" or mtype == "video") and tdir and entry:
                cand = Path(tdir) / entry
                if cand.is_file():
                    return cand
        custom_dir = getattr(self.host, "custom_themes_dir", None)
        if custom_dir is not None and theme_id:
            return find_theme_video_file(Path(custom_dir) / theme_id)
        return None

    def _stop_native_video(self) -> None:
        nv = getattr(self, "_native_video", None)
        if nv is None:
            return
        try:
            parent = nv.widget.get_parent()
            if parent is not None:
                parent.remove(nv.widget)
        except Exception:
            pass
        try:
            nv.destroy()
        except Exception:
            pass
        self._native_video = None

    def _start_native_video(self, theme_id: str, vpath: Path) -> bool:
        if self._closed or self.window is None:
            return False
        settings = getattr(self.host, "settings", None)
        params = settings.for_theme(theme_id) if settings is not None else {}
        spd = float(params.get("speed", 1.0))
        bright = float(params.get("brightness", 1.0))
        nv = create_native_video_widget(
            vpath, self.backend, speed=spd, brightness=bright, log=self.log
        )
        if nv is None:
            if self.backend == "x11":
                gdk_win = self.window.get_window()
                wid = gdk_win.get_xid() if gdk_win is not None and hasattr(gdk_win, "get_xid") else None
                if self.mpv_backend.start(vpath, wid=wid, speed=spd, brightness=bright):
                    self._stop_native_gl()
                    self._stop_native_video()
                    self._ready = True
                    return True
            return False
        self._stop_native_gl()
        self._stop_native_video()
        mpv = getattr(self, "mpv_backend", None)
        if mpv is not None:
            mpv.stop()
        self._native_video = nv
        self._attach_window_child(nv.widget)
        self._ready = True
        self._last_pause = -1
        self._kick_polls()
        self.log.write(f"Yerel donanım video motoru başlatıldı ({nv.backend_name}): {vpath.name}")
        return True

    def load_theme(self, theme_id: str) -> None:
        self._native_audio.stop()
        self._ui_rect = None
        self._apply_input_region()
        self._theme_id = str(
            theme_id
            or getattr(getattr(self.host, "settings", None), "theme", "")
            or getattr(self, "_theme_id", "papercut")
        )
        self._ready = False
        self._last_pause = -1

        if self.backend == "plasma-plugin":
            return

        if self._should_use_native_gl(self._theme_id):
            self._stop_native_video()
            mpv = getattr(self, "mpv_backend", None)
            if mpv is not None:
                mpv.stop()
            if self._start_native_gl(self._theme_id):
                self.log.write(f"Yerel Rust OpenGL teması yüklendi: {self._theme_id}")
                return

        vpath = self._should_use_native_video(self._theme_id)
        if vpath is not None and self._start_native_video(self._theme_id, vpath):
            return

        self._stop_native_gl()
        self._stop_native_video()
        self.log.write(f"Tema için yerel motor başlatılamadı: {self._theme_id}")

    def reload(self) -> None:
        if self.backend == "plasma-plugin":
            self._write_plasma_pause(self._manual_pause)
            return
        if getattr(self, "_native_gl", None) is not None or getattr(self, "_native_headless", None) is not None:
            self._sync_native_gl_state(getattr(self, "_theme_id", ""))
            if self.backend == "static":
                self._schedule_static_render(120)
            return
        self.load_theme(self._theme_id)

    # ---------------------------------------------------------------- messages
    def _on_message(self, text: str) -> None:
        if text == "ready":
            self._ready = True
            return
        try:
            message = json.loads(text)
        except ValueError:
            return
        if not isinstance(message, dict):
            return
        kind = message.get("t")
        if kind == "ready":
            self._ready = True
        elif kind == "uiRect":
            self._on_ui_rect(message.get("r"))
        elif kind == "setAudioPlay":
            self.host.on_wallpaper_audio_play(bool(message.get("v")))
        elif kind == "saveVirtualIcons":
            self.host.on_virtual_icons_saved(message.get("v"))
        elif kind == "saveVirtualBarCollapsed":
            self.host.on_virtual_bar_collapsed(message.get("v"))
        elif kind == "catShoreCopy":
            self._handle_cat_shore_copy(str(message.get("text") or ""))
        elif kind == "catShoreNotify":
            self._handle_cat_shore_notify(
                str(message.get("title") or "DiyarDesk"),
                str(message.get("body") or ""),
            )
        elif kind == "catShorePrompt":
            GLib.idle_add(self._handle_cat_shore_prompt, dict(message))

    def _handle_cat_shore_copy(self, text: str) -> None:
        if not text:
            return
        try:
            cb = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
            cb.set_text(text, -1)
            cb.store()
        except Exception as exc:
            self.log.exception("Pano kopyalama hatası", exc)

    def _handle_cat_shore_notify(self, title: str, body: str) -> None:
        try:
            import shutil
            import subprocess

            notify = shutil.which("notify-send")
            if notify:
                subprocess.Popen(
                    [notify, "-a", "DiyarDesk", title, body],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )
        except Exception:
            pass

    def _handle_cat_shore_prompt(self, msg: dict[str, Any]) -> bool:
        if self._closed:
            return False
        kind = str(msg.get("kind") or "")
        try:
            if kind == "pasteClip":
                cb = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
                clip_txt = (cb.wait_for_text() or "").strip()
                if clip_txt:
                    self._post_active({"t": "catShoreAction", "op": "addClip", "body": clip_txt})
                    return False

            title_map = {
                "addTask": "Yeni Görev Ekle",
                "editNote": "Not Defteri",
                "addEvent": f"Takvim Etkinliği ({msg.get('date', '')})",
                "pasteClip": "Pano Klibi Ekle",
            }
            dlg = Gtk.Dialog(title=title_map.get(kind, "DiyarDesk"))
            dlg.set_modal(True)
            dlg.set_keep_above(True)
            dlg.set_position(Gtk.WindowPosition.CENTER)
            dlg.set_default_size(400, 260 if kind in ("editNote", "pasteClip") else 160)
            dlg.add_buttons(
                Gtk.STOCK_CANCEL, Gtk.ResponseType.CANCEL,
                Gtk.STOCK_OK, Gtk.ResponseType.OK,
            )
            dlg.set_default_response(Gtk.ResponseType.OK)
            box = dlg.get_content_area()
            box.set_spacing(8)
            box.set_border_width(12)

            if kind == "addTask":
                e_title = Gtk.Entry()
                e_title.set_placeholder_text("Görev başlığı (ör. Sunumu hazırla)")
                e_title.set_activates_default(True)
                e_meta = Gtk.Entry()
                e_meta.set_placeholder_text("Not / saat (ör. Odak · 30 dk)")
                e_meta.set_activates_default(True)
                box.pack_start(Gtk.Label(label="Görev:", xalign=0.0), False, False, 0)
                box.pack_start(e_title, False, False, 0)
                box.pack_start(Gtk.Label(label="Detay / Saat:", xalign=0.0), False, False, 0)
                box.pack_start(e_meta, False, False, 0)
                dlg.show_all()
                e_title.grab_focus()
                resp = dlg.run()
                t_val = e_title.get_text().strip()
                m_val = e_meta.get_text().strip()
                dlg.destroy()
                if resp == Gtk.ResponseType.OK and t_val:
                    self._post_active({"t": "catShoreAction", "op": "addTask", "title": t_val, "meta": m_val})

            elif kind == "editNote":
                e_title = Gtk.Entry()
                e_title.set_text(str(msg.get("title") or "Notepad"))
                tv = Gtk.TextView()
                tv.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
                buf = tv.get_buffer()
                buf.set_text(str(msg.get("text") or ""))
                sc = Gtk.ScrolledWindow()
                sc.set_policy(Gtk.PolicyType.AUTOMATIC, Gtk.PolicyType.AUTOMATIC)
                sc.set_min_content_height(150)
                sc.add(tv)
                box.pack_start(Gtk.Label(label="Başlık:", xalign=0.0), False, False, 0)
                box.pack_start(e_title, False, False, 0)
                box.pack_start(Gtk.Label(label="Notlarınız:", xalign=0.0), False, False, 0)
                box.pack_start(sc, True, True, 0)
                dlg.show_all()
                tv.grab_focus()
                resp = dlg.run()
                t_val = e_title.get_text().strip()
                start_it, end_it = buf.get_bounds()
                txt_val = buf.get_text(start_it, end_it, True)
                dlg.destroy()
                if resp == Gtk.ResponseType.OK:
                    self._post_active({"t": "catShoreAction", "op": "setNote", "title": t_val, "text": txt_val})

            elif kind == "addEvent":
                e_time = Gtk.Entry()
                e_time.set_text("14:00")
                e_time.set_activates_default(True)
                e_title = Gtk.Entry()
                e_title.set_placeholder_text("Etkinlik başlığı")
                e_title.set_activates_default(True)
                e_meta = Gtk.Entry()
                e_meta.set_placeholder_text("Etiket / süre (ör. İş · 45 dk)")
                e_meta.set_activates_default(True)
                box.pack_start(Gtk.Label(label="Saat (SS:DD):", xalign=0.0), False, False, 0)
                box.pack_start(e_time, False, False, 0)
                box.pack_start(Gtk.Label(label="Etkinlik:", xalign=0.0), False, False, 0)
                box.pack_start(e_title, False, False, 0)
                box.pack_start(Gtk.Label(label="Etiket:", xalign=0.0), False, False, 0)
                box.pack_start(e_meta, False, False, 0)
                dlg.show_all()
                e_title.grab_focus()
                resp = dlg.run()
                tm_val = e_time.get_text().strip()
                t_val = e_title.get_text().strip()
                m_val = e_meta.get_text().strip()
                dlg.destroy()
                if resp == Gtk.ResponseType.OK and t_val:
                    self._post_active({
                        "t": "catShoreAction",
                        "op": "addEvent",
                        "date": str(msg.get("date") or ""),
                        "time": tm_val,
                        "title": t_val,
                        "meta": m_val,
                    })

            elif kind == "pasteClip":
                e_title = Gtk.Entry()
                e_title.set_placeholder_text("Klip başlığı (isteğe bağlı)")
                tv = Gtk.TextView()
                tv.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
                buf = tv.get_buffer()
                sc = Gtk.ScrolledWindow()
                sc.set_policy(Gtk.PolicyType.AUTOMATIC, Gtk.PolicyType.AUTOMATIC)
                sc.set_min_content_height(130)
                sc.add(tv)
                box.pack_start(Gtk.Label(label="Başlık:", xalign=0.0), False, False, 0)
                box.pack_start(e_title, False, False, 0)
                box.pack_start(Gtk.Label(label="Metin / Pano Klibi:", xalign=0.0), False, False, 0)
                box.pack_start(sc, True, True, 0)
                dlg.show_all()
                tv.grab_focus()
                resp = dlg.run()
                t_val = e_title.get_text().strip()
                start_it, end_it = buf.get_bounds()
                b_val = buf.get_text(start_it, end_it, True).strip()
                dlg.destroy()
                if resp == Gtk.ResponseType.OK and b_val:
                    self._post_active({"t": "catShoreAction", "op": "addClip", "title": t_val, "body": b_val})
            else:
                dlg.destroy()
        except Exception as exc:
            self.log.exception("Cat Shore widget penceresi hatası", exc)
        return False

    def send_virtual_state(self) -> None:
        if self._closed:
            return
        settings = getattr(self.host, "settings", None)
        if settings is None:
            return
        v_overlay = getattr(self, "_virtual_overlay", None)
        if v_overlay is not None:
            real_vis, real_rects, _ = getattr(self, "_real_icons_raw", (False, [], []))
            v_overlay.set_state(
                list(settings.virtual_icons),
                mode=settings.virtual_bar_mode,
                collapsed=settings.virtual_bar_collapsed,
                has_real_icons=bool(real_vis and real_rects),
            )
        if getattr(self, "_native_gl", None) is not None or getattr(self, "_native_headless", None) is not None:
            self.push_merged_native_icons()

    def _kick_polls(self) -> None:
        GLib.idle_add(self._poll_icons_once)
        GLib.idle_add(self._poll_pause_once)

    def _sync_native_audio(self) -> None:
        if self._closed or self.backend not in (
            "layer-shell",
            "gnome-shell",
            "x11",
        ):
            self._native_audio.stop()
            return
        theme_id = self.host.settings.theme
        theme_meta = self.host.themes.find(theme_id)
        params = self.host.settings.for_theme(theme_id)
        play = bool(params.get("audioPlay"))
        paused = self._last_pause != 0 or self._manual_pause
        path = resolve_theme_audio_path(
            theme_meta,
            params,
            getattr(self.host, "audio_dir", None),
            resources_dir(),
        )
        self._native_audio.sync(play=play, paused=paused, path=path)

    def set_settings(self, values: dict[str, Any]) -> None:
        if values:
            self._post_active({"t": "settings", "v": values})
            if "audioPlay" in values or "audioFile" in values:
                self._sync_native_audio()
            if self.backend == "static":
                self._schedule_static_render(160 if getattr(self, "_native_headless", None) is not None else 400)

    def reset(self) -> None:
        self._post_active({"t": "reset"})
        self._sync_native_audio()
        if self.backend == "static":
            self._schedule_static_render(160 if getattr(self, "_native_headless", None) is not None else 400)

    def set_manual_pause(self, value: bool) -> None:
        self._manual_pause = bool(value)
        if self.backend == "plasma-plugin":
            self._write_plasma_pause(self._manual_pause)
        self._last_pause = -1
        self._poll_pause_once()

    def set_low_mode(self, enabled: bool) -> None:
        self._low_mode = bool(enabled)
        self.pause_monitor.low_mode = self._low_mode
        self._reschedule_poll_timers()
        native_gl = getattr(self, "_native_gl", None)
        if native_gl is not None:
            native_gl.set_low_mode(self._low_mode)
        native_hl = getattr(self, "_native_headless", None)
        if native_hl is not None:
            native_hl.set_low_mode(self._low_mode)
        self._post_active({"t": "lowMode", "v": self._low_mode})
        self._last_pause = -1
        self._poll_pause_once()
        if self.backend == "static":
            self._schedule_static_render(1600 if self._low_mode else 400)

    def set_disable_auto_pause(self, enabled: bool) -> None:
        self._disable_auto_pause = bool(enabled)
        self._last_pause = -1
        self._poll_pause_once()

    # ---------------------------------------------------------------- icons
    def _poll_icons(self) -> bool:
        if self._closed:
            return False
        if self._icon_busy:
            return True
        self._icon_busy = True
        threading.Thread(target=self._read_icons, daemon=True).start()
        return True

    def _read_icons(self) -> None:
        win_message: dict[str, Any] | None = None
        ws_message: dict[str, Any] | None = None
        try:
            visible, rects = self.icon_adapter.read()
            raw_rects = [rect.as_array() for rect in rects]
            settings = getattr(getattr(self, "host", None), "settings", None)
            window_aware = bool(getattr(settings, "window_aware", False))
            is_quiet_snow = getattr(self, "_theme_id", "") == "quietsnow"
            if window_aware or is_quiet_snow:
                wins: list[Any] = []
                if window_aware and not is_quiet_snow and not raw_rects:
                    wins = detect_active_windows()
                ws_id, panels = detect_workspace_state()
                ox = getattr(getattr(self, "geo", None), "x", 0)
                oy = getattr(getattr(self, "geo", None), "y", 0)
                sc = float(getattr(self, "scale", 1.0) or 1.0)
                # Live window rectangles are streamed by the fast `_poll_windows_fast` timer.
                ws_message = {
                    "t": "workspace",
                    "id": ws_id,
                    "panels": [p.as_rect(scale=sc, offset_x=ox, offset_y=oy) for p in panels],
                }
                if window_aware and not is_quiet_snow and not raw_rects and wins:
                    # On iconless tiling Wayland desktops (Hyprland/Sway/niri), let themes
                    # react seamlessly to open windows when window-aware scenery is enabled.
                    raw_rects = [w.as_icon_rect(scale=sc, offset_x=ox, offset_y=oy) for w in wins]
                    visible = True
            message: dict[str, Any] = {
                "t": "icons",
                "vis": bool(visible),
                "r": raw_rects,
            }
            if any(rect.label for rect in rects):
                message["n"] = [rect.label for rect in rects]
        except Exception as exc:  # adapter must never kill the timer
            self.log.exception("Simge okuma hatası", exc)
            message = None
        GLib.idle_add(self._apply_icons, message, win_message, ws_message)

    def _poll_icons_once(self) -> bool:
        if not self._icon_busy:
            self._poll_icons()
        return False

    # ------------------------------------------------------- live window stream
    def _wants_live_windows(self) -> bool:
        if self._closed or self.backend == "plasma-plugin":
            return False
        if getattr(self, "_native_gl", None) is None and getattr(self, "_native_headless", None) is None:
            return False
        settings = getattr(getattr(self, "host", None), "settings", None)
        return bool(getattr(settings, "window_aware", False)) or getattr(self, "_theme_id", "") == "quietsnow"

    def _poll_windows_fast(self) -> bool:
        if self._closed:
            self._window_timeout = 0
            return False
        if not self._ready or getattr(self, "_win_busy", False) or not self._wants_live_windows():
            return True
        self._win_busy = True
        desktop = (os.environ.get("XDG_CURRENT_DESKTOP") or "").lower()
        if "gnome" in desktop and not any(
            os.environ.get(k) for k in ("HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK", "NIRI_SOCKET")
        ):
            if query_gnome_shell_windows_async(self._on_live_windows):
                return True
            self._win_busy = False
            return True

        def _worker() -> None:
            try:
                wins = detect_active_windows()
            except Exception:
                wins = None
            GLib.idle_add(self._on_live_windows, wins)

        threading.Thread(target=_worker, daemon=True).start()
        return True

    def _on_live_windows(self, wins: list[Any] | None) -> bool:
        self._win_busy = False
        if self._closed or wins is None or not self._ready:
            return False
        ox = getattr(getattr(self, "geo", None), "x", 0)
        oy = getattr(getattr(self, "geo", None), "y", 0)
        sc = float(getattr(self, "scale", 1.0) or 1.0)
        msg = {
            "t": "windows",
            "r": [w.as_wire_list(scale=sc, offset_x=ox, offset_y=oy) for w in wins],
        }
        enc = json.dumps(msg, ensure_ascii=False, separators=(",", ":"))
        if enc != getattr(self, "_last_windows", None):
            self._last_windows = enc
            self._post_active(enc)
        return False

    def _apply_icons(
        self,
        message: dict[str, Any] | None,
        win_message: dict[str, Any] | None = None,
        ws_message: dict[str, Any] | None = None,
    ) -> bool:
        self._icon_busy = False
        if self._closed:
            return False
        if win_message is not None:
            w_enc = json.dumps(win_message, ensure_ascii=False, separators=(",", ":"))
            if w_enc != getattr(self, "_last_windows", None):
                self._last_windows = w_enc
                if self._ready:
                    self._post_active(w_enc)
        if ws_message is not None:
            ws_enc = json.dumps(ws_message, ensure_ascii=False, separators=(",", ":"))
            if ws_enc != getattr(self, "_last_workspace", None):
                self._last_workspace = ws_enc
                if self._ready:
                    self._post_active(ws_enc)
        if message is None:
            return False
        self._real_icons_raw = (
            bool(message.get("vis")),
            list(message.get("r") or []),
            list(message.get("n") or []),
        )
        v_overlay = getattr(self, "_virtual_overlay", None)
        if v_overlay is not None:
            v_overlay.set_has_real_icons(bool(self._real_icons_raw[0] and self._real_icons_raw[1]))
        encoded = json.dumps(message, ensure_ascii=False, separators=(",", ":"))
        if encoded == self._last_icons:
            return False
        self._last_icons = encoded
        if self._ready:
            if getattr(self, "_native_gl", None) is not None or getattr(self, "_native_headless", None) is not None:
                self.push_merged_native_icons()
        else:
            self.host.on_icons_message(message)
        if self.backend == "static":
            self._schedule_static_render(220)
        self.log.write(f"Simge değişimi: {len(message['r'])} adet")
        return False

    # ---------------------------------------------------------------- pause
    def _poll_pause(self) -> bool:
        if self._closed:
            return False
        if self.backend in ("plasma-plugin", "static"):
            # Static and Plasma render surfaces stay paused at rest so XFCE/X11
            # and Plasma hosts keep near-zero idle GPU/CPU usage.
            GLib.idle_add(self._apply_pause, True)
            return False
        if self._pause_busy:
            return True
        self._pause_busy = True
        threading.Thread(target=self._read_pause, daemon=True).start()
        return True

    def _read_pause(self) -> None:
        power_state = PowerState()
        pm = getattr(self, "power_monitor", None)
        if pm is not None:
            try:
                power_state = pm.poll()
            except Exception as exc:
                self.log.exception("Güç durumu okuma hatası", exc)
        try:
            disable_auto = bool(getattr(self, "_disable_auto_pause", False))
            if power_state.locked:
                auto = True
            elif disable_auto:
                auto = False
            elif power_state.power_saver:
                auto = True
            else:
                auto = self.pause_monitor.should_pause()
        except Exception as exc:
            self.log.exception("Duraklatma algılama hatası", exc)
            auto = False
        GLib.idle_add(self._apply_pause, auto, power_state)

    def _poll_pause_once(self) -> bool:
        if not self._pause_busy:
            self._poll_pause()
        return False

    def push_environment(self, force: bool = False) -> None:
        host = getattr(self, "host", None)
        if host is None or self._closed or not self._ready:
            return
        if (
            getattr(self, "_native_gl", None) is None
            and getattr(self, "_native_headless", None) is None
        ):
            return
        settings = getattr(host, "settings", None)
        solar_sync = bool(getattr(settings, "solar_sync", False))
        now = time.monotonic()
        last_ts = float(getattr(self, "_last_env_ts", 0.0))
        if not force and (now - last_ts) < 60.0:
            return
        self._last_env_ts = now
        payload = compute_solar_phase(dark_mode=detect_os_dark_mode(), solar_sync=solar_sync)
        encoded = json.dumps(payload, ensure_ascii=False, separators=(",", ":"))
        if force or encoded != getattr(self, "_last_env", None):
            self._last_env = encoded
            self._post_active(encoded)

    def sync_mpv_video(self) -> None:
        mpv = getattr(self, "mpv_backend", None)
        host = getattr(self, "host", None)
        if mpv is None or host is None:
            return
        settings = getattr(self.host, "settings", None)
        tid = str(getattr(self, "_theme_id", "") or "")

        nv = getattr(self, "_native_video", None)
        if nv is not None:
            params = settings.for_theme(tid) if settings is not None else {}
            nv.update_params(
                float(params.get("speed", 1.0)),
                float(params.get("brightness", 1.0)),
            )
            return

        vpath = self._should_use_native_video(tid)
        if vpath is not None and self._start_native_video(tid, vpath):
            return
        mpv.stop()

    def _tick_system_bridge_and_watchdog(self) -> None:
        host = getattr(self, "host", None)
        if self._closed or host is None:
            return
        now = time.monotonic()
        # 1. Host & helper RAM/CPU watchdog every 10s
        rw = getattr(self, "resource_watchdog", None)
        if rw is not None and (now - float(getattr(self, "_last_watchdog_check", 0.0))) >= 10.0:
            self._last_watchdog_check = now
            pids = find_monitored_pids()
            if pids:
                reason = rw.evaluate(sample_processes(pids), now)
                if reason is not None:
                    self.log.write(f"Kaynak sınır aşımı algılandı ({reason}); duvar kağıdı yenileniyor")
                    rw.reset()
                    self.reload()
        # 2. Opt-in local System Stats & Audio Reactive bridge
        settings = getattr(host, "settings", None)
        bridge_on = bool(getattr(settings, "system_bridge", False))
        am = getattr(self, "audio_meter", None)
        if not bridge_on:
            if am is not None:
                am.stop()
            return
        if self._last_pause == 1 or not self._ready:
            return
        if am is not None:
            am.start()
            self._post_active(am.latest_payload())
        sampler = getattr(self, "stats_sampler", None)
        if sampler is not None and (now - float(getattr(self, "_last_stats_ts", 0.0))) >= 2.0:
            self._last_stats_ts = now
            self._post_active(sampler.sample())

    def _apply_pause(self, auto: bool, power_state: PowerState | None = None) -> bool:
        self._pause_busy = False
        if self._closed:
            return False
        self.push_environment(force=False)
        self._tick_system_bridge_and_watchdog()
        locked = bool(power_state and power_state.locked)
        effective_auto = True if locked else (False if getattr(self, "_disable_auto_pause", False) else bool(auto))
        pause = (
            True
            if self.backend in ("plasma-plugin", "static")
            else bool(effective_auto or self._manual_pause)
        )
        value = 1 if pause else 0
        if value == self._last_pause:
            return False
        self._last_pause = value
        self._sync_native_audio()
        native_gl = getattr(self, "_native_gl", None)
        native_hl = getattr(self, "_native_headless", None)
        native_vid = getattr(self, "_native_video", None)
        if pause and getattr(self, "_pointer_active", False):
            self._pointer_active = False
            self._last_pointer = None
            if native_gl is not None:
                native_gl.dispatch_mouse(3, -1.0, -1.0)
        if native_gl is not None:
            native_gl.set_paused(pause)
        if native_hl is not None:
            native_hl.set_paused(pause)
        if native_vid is not None:
            native_vid.set_paused(pause)
        self.log.write("Duraklatıldı" if pause else "Devam ediyor")
        return False

    # ---------------------------------------------------------------- X11 hover
    @staticmethod
    def _is_x11_point_over_desktop(screen: Any, rx: int, ry: int) -> bool:
        """Return True when (rx, ry) is not occluded by a visible non-desktop X11 window."""
        if screen is None or not hasattr(screen, "get_window_stack"):
            return True
        try:
            stack = screen.get_window_stack() or []
        except Exception:
            return True
        desktop_hint = Gdk.WindowTypeHint.DESKTOP
        dock_hint = Gdk.WindowTypeHint.DOCK
        hidden_mask = Gdk.WindowState.ICONIFIED | Gdk.WindowState.WITHDRAWN
        for win in stack:
            if win is None:
                continue
            try:
                if hasattr(win, "is_visible") and not win.is_visible():
                    continue
                if win.get_state() & hidden_mask:
                    continue
                if win.get_type_hint() in (desktop_hint, dock_hint):
                    continue
                wx, wy, ww, wh = win.get_geometry()
                if ww > 0 and wh > 0 and wx <= rx < wx + ww and wy <= ry < wy + wh:
                    return False
            except Exception:
                continue
        return True

    def _poll_x11_pointer(self) -> bool:
        if self._closed or self.backend != "x11":
            self._pointer_timeout = 0
            return False
        if not self._ready or self._last_pause != 0:
            return True
        native_gl = getattr(self, "_native_gl", None)
        if native_gl is None:
            return True
        try:
            display = Gdk.Display.get_default()
            seat = display.get_default_seat() if display is not None else None
            pointer = seat.get_pointer() if seat is not None else None
            if pointer is None:
                return True
            screen, rx, ry = pointer.get_position()
            inside = (
                self.geo.x <= rx < self.geo.x + self.geo.width
                and self.geo.y <= ry < self.geo.y + self.geo.height
            )
            over_desktop = inside and self._is_x11_point_over_desktop(screen, rx, ry)
            if over_desktop:
                lx = int(rx - self.geo.x)
                ly = int(ry - self.geo.y)
                last = self._last_pointer
                if not self._pointer_active or last is None or abs(lx - last[0]) + abs(ly - last[1]) >= 2:
                    self._pointer_active = True
                    self._last_pointer = (lx, ly)
                    native_gl.dispatch_mouse(0, float(lx), float(ly))
            elif self._pointer_active:
                self._pointer_active = False
                self._last_pointer = None
                native_gl.dispatch_mouse(3, -1.0, -1.0)
        except Exception:
            pass
        return True

    # ---------------------------------------------------------------- share
    def request_snapshot(
        self,
        done: Callable[[str | None, str | None, str | None], None],
        opts: dict[str, Any] | None = None,
    ) -> None:
        native_gl = getattr(self, "_native_gl", None)
        if native_gl is not None:
            native_gl.request_snapshot(done)
            return
        native_hl = getattr(self, "_native_headless", None)
        if native_hl is not None:
            thumb, full, err = native_hl.render_snapshot_data_urls(dt=0.033)
            done(thumb, full, err)
            return
        if self.backend == "plasma-plugin" and NativeGlLibrary.is_available():
            settings = getattr(self.host, "settings", None)
            theme_id = str(getattr(settings, "theme", "") or getattr(self, "_theme_id", ""))
            themes = getattr(self.host, "themes", None)
            theme_meta = themes.find(theme_id) if themes is not None else None
            try:
                headless = NativeGlHeadless(self.screen_w, self.screen_h, self.scale, log=self.log)
                headless.post_json({"t": "theme", "id": theme_id})
                custom_msg = build_custom_gl_message(theme_meta)
                if custom_msg is not None:
                    headless.post_json(custom_msg)
                headless.post_json(self.host.wallpaper_settings_message())
                if self._last_icons is not None:
                    headless.post_json(self._last_icons)
                thumb, full, err = headless.render_snapshot_data_urls(dt=0.033)
                headless.destroy()
                done(thumb, full, err)
                return
            except Exception as exc:
                self.log.exception("Plasma headless OpenGL snapshot hatası", exc)
                done(None, None, str(exc))
                return
        done(None, None, self.host.i18n.t("errNotReady"))

    # ---------------------------------------------------------------- static
    def _schedule_static_render(self, delay_ms: int = 2000) -> None:
        if self.backend != "static" or self._closed:
            return
        if self._static_timeout:
            GLib.source_remove(self._static_timeout)
        self._static_timeout = GLib.timeout_add(delay_ms, self._static_render)

    def _static_render(self) -> bool:
        self._static_timeout = 0
        if self._closed:
            return False
        native_hl = getattr(self, "_native_headless", None)
        if native_hl is not None:
            target = config_dir() / f"render-{int(time.time() * 1000)}.png"
            try:
                was_paused = self._last_pause == 1
                native_hl.set_paused(False)
                ok = native_hl.render_to_png(target, dt=0.033)
                if was_paused:
                    native_hl.set_paused(True)
                if ok and self.static_wallpaper.apply(target):
                    previous = self._static_file
                    self._static_file = target
                    if previous is not None and previous != target:
                        try:
                            previous.unlink()
                        except OSError:
                            pass
            except Exception as exc:
                self.log.exception("Headless Rust OpenGL statik kare oluşturulamadı", exc)
        return False

    # ---------------------------------------------------------------- lifecycle
    def shutdown(self) -> None:
        if self._closed:
            return
        self._closed = True
        self._native_audio.stop()
        mpv = getattr(self, "mpv_backend", None)
        if mpv is not None:
            mpv.stop()
        am = getattr(self, "audio_meter", None)
        if am is not None:
            am.stop()
        if self.backend == "plasma-plugin":
            self._write_plasma_pause(False)
        if self._static_timeout:
            GLib.source_remove(self._static_timeout)
        if getattr(self, "_icon_timeout", 0):
            GLib.source_remove(self._icon_timeout)
            self._icon_timeout = 0
        if getattr(self, "_pause_timeout", 0):
            GLib.source_remove(self._pause_timeout)
            self._pause_timeout = 0
        if getattr(self, "_window_timeout", 0):
            GLib.source_remove(self._window_timeout)
            self._window_timeout = 0
        if getattr(self, "_pointer_timeout", 0):
            GLib.source_remove(self._pointer_timeout)
            self._pointer_timeout = 0
        self.static_wallpaper.restore()
        self._stop_native_gl()
        self._stop_native_video()
        if self._static_file is not None:
            try:
                self._static_file.unlink()
            except OSError:
                pass
            self._static_file = None
        if self.window is not None:
            try:
                self.window.destroy()
            except Exception:
                pass
            self.window = None
