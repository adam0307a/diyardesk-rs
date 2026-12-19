"""Import external native theme packages (.zip/.deskland), GLSL shaders, images, or videos."""

from __future__ import annotations

import json
import os
import platform
import posixpath
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path
from typing import Any

from .config import atomic_write, config_dir

ARCHIVE_EXTS = {".zip", ".deskland"}
IMAGE_EXTS = {".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"}
VIDEO_EXTS = {".mp4", ".webm", ".mkv", ".mov"}
SHADER_EXTS = {".glsl", ".frag"}
RUST_SOURCE_EXTS = {".rs", ".toml", ".lock"}
NATIVE_BIN_EXTS = {".so", ".dll", ".dylib"}
SUPPORTED_EXTS = ARCHIVE_EXTS | IMAGE_EXTS | VIDEO_EXTS | SHADER_EXTS

ARCHIVE_ALLOWED_EXTS = (
    IMAGE_EXTS
    | VIDEO_EXTS
    | {
        ".json",
        ".glsl",
        ".vert",
        ".frag",
        ".txt",
        ".md",
        ".csv",
        ".ico",
        ".ogv",
        ".mp3",
        ".wav",
        ".ogg",
        ".opus",
        ".m4a",
        ".aac",
        ".flac",
        ".ttf",
        ".otf",
        ".obj",
        ".mtl",
        ".gltf",
        ".glb",
        ".bin",
        ".hdr",
        ".exr",
        ".ktx",
        ".ktx2",
        ".dds",
        ".ply",
        ".stl",
        ".fbx",
    }
)
ARCHIVE_ALLOWED_BASENAMES = {"license", "notice", "readme", "copying", "authors", "changelog"}

MAX_ARCHIVE_BYTES = 150 * 1024 * 1024
MAX_ARCHIVE_FILES = 2000


def _is_allowed_archive_member(file_name: str, *, allow_native: bool = False) -> bool:
    ext = Path(file_name).suffix.lower()
    if ext:
        if ext in ARCHIVE_ALLOWED_EXTS:
            return True
        if allow_native and ext in (RUST_SOURCE_EXTS | NATIVE_BIN_EXTS):
            return True
        return False
    return file_name.lower() in ARCHIVE_ALLOWED_BASENAMES


def _platform_bin_subdir() -> str:
    os_name = "windows" if sys.platform.startswith("win") else ("macos" if sys.platform == "darwin" else "linux")
    raw_arch = (platform.machine() or "x86_64").lower()
    arch = "x86_64" if raw_arch in ("amd64", "x86_64", "x64") else ("aarch64" if raw_arch in ("arm64", "aarch64") else raw_arch)
    return f"{os_name}-{arch}"


def _platform_lib_ext() -> str:
    if sys.platform.startswith("win"):
        return ".dll"
    if sys.platform == "darwin":
        return ".dylib"
    return ".so"


def custom_themes_dir() -> Path:
    override = os.environ.get("DESKLAND_CUSTOM_THEMES_DIR")
    if override:
        return Path(override).expanduser().resolve()
    return config_dir() / "themes"


def registry_path(custom_dir: Path) -> Path:
    return custom_dir / "registry.json"


def load_custom_themes(custom_dir: Path) -> list[dict[str, Any]]:
    path = registry_path(custom_dir)
    try:
        if not path.exists():
            return []
        data = json.loads(path.read_text(encoding="utf-8"))
        themes = data.get("themes") if isinstance(data, dict) else None
        if not isinstance(themes, list):
            return []
        return [t for t in themes if isinstance(t, dict)]
    except (OSError, ValueError):
        return []


def save_custom_themes(custom_dir: Path, themes: list[dict[str, Any]]) -> None:
    custom_dir.mkdir(parents=True, exist_ok=True)
    raw = json.dumps({"themes": themes}, ensure_ascii=False, indent=2).encode("utf-8")
    atomic_write(registry_path(custom_dir), raw)


def _slugify(name: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")
    if not slug:
        slug = "theme"
    return f"custom-{slug[:36]}"


def _unique_id(base: str, existing: set[str], custom_dir: Path) -> str:
    candidate = base
    n = 2
    while candidate in existing or (custom_dir / candidate).exists():
        candidate = f"{base}-{n}"
        n += 1
    return candidate


def _pretty_title(stem: str) -> str:
    cleaned = re.sub(r"[-_]+", " ", stem).strip()
    return cleaned or "Imported Theme"


def _safe_zip_members(
    zf: zipfile.ZipFile, *, allow_native: bool = False
) -> list[tuple[zipfile.ZipInfo, list[str]]]:
    entries: list[tuple[zipfile.ZipInfo, list[str]]] = []
    total_size = 0
    for info in zf.infolist():
        if info.is_dir():
            continue
        # Reject symlinks (Unix mode 0o120000 in upper 16 bits of external_attr)
        if (info.external_attr >> 16) & 0o170000 == 0o120000:
            raise ValueError("Archive contains unsupported symbolic link")
        norm = posixpath.normpath(info.filename.replace("\\", "/"))
        if norm.startswith("/") or norm == ".." or norm.startswith("../"):
            raise ValueError(f"Unsafe archive entry path: {info.filename}")
        parts = [p for p in norm.split("/") if p and p != "."]
        if not parts or any(p == ".." for p in parts):
            raise ValueError(f"Unsafe archive entry path: {info.filename}")
        if parts[0] == "__MACOSX":
            continue
        if not _is_allowed_archive_member(parts[-1], allow_native=allow_native):
            raise ValueError(f"Unsupported file type in theme archive: {info.filename}")
        total_size += max(0, info.file_size)
        if total_size > MAX_ARCHIVE_BYTES:
            raise ValueError("Theme archive exceeds 150 MB size limit")
        if len(entries) >= MAX_ARCHIVE_FILES:
            raise ValueError("Theme archive contains too many files")
        entries.append((info, parts))
    if not entries:
        raise ValueError("Archive contains no files")

    top_dirs = {parts[0] for _, parts in entries if len(parts) > 1}
    has_root_files = any(len(parts) == 1 for _, parts in entries)
    if not has_root_files and len(top_dirs) == 1:
        entries = [(info, parts[1:]) for info, parts in entries]
    return entries


def _sanitize_color(value: Any, fallback: str = "#4a9eff") -> str:
    if isinstance(value, str):
        s = value.strip()
        if re.match(r"^#[0-9a-fA-F]{6}$", s):
            return s.lower()
        if re.match(r"^#[0-9a-fA-F]{3}$", s):
            return ("#" + s[1] * 2 + s[2] * 2 + s[3] * 2).lower()
    return fallback


def _sanitize_groups(raw_groups: Any) -> list[dict[str, Any]]:
    if not isinstance(raw_groups, list):
        return []
    clean_groups: list[dict[str, Any]] = []
    for g in raw_groups:
        if not isinstance(g, dict) or not isinstance(g.get("params"), list):
            continue
        clean_params: list[dict[str, Any]] = []
        for p in g["params"]:
            if not isinstance(p, dict):
                continue
            key = str(p.get("key") or "").strip()
            label = str(p.get("label") or key).strip()
            if not key or not re.match(r"^[a-zA-Z0-9_-]+$", key):
                continue
            item: dict[str, Any] = {"key": key, "label": label[:48]}
            if isinstance(p.get("hint"), str):
                item["hint"] = p["hint"][:180]
            if str(p.get("type") or "").strip().lower() == "color":
                item["type"] = "color"
                item["default"] = _sanitize_color(p.get("default") if "default" in p else p.get("value"))
            elif isinstance(p.get("options"), list) and p["options"]:
                raw_opts = p["options"][:8]
                opts: list[str] = []
                vals: list[Any] = []
                has_obj_opts = False
                for o in raw_opts:
                    if isinstance(o, dict):
                        has_obj_opts = True
                        lbl = str(o.get("label") if o.get("label") is not None else o.get("value", "")).strip()
                        val = o.get("value") if "value" in o else lbl
                        opts.append(lbl[:48] or str(val)[:48])
                        vals.append(val)
                    else:
                        opts.append(str(o)[:48])
                raw_vals = p.get("values")
                if not has_obj_opts and isinstance(raw_vals, list) and len(raw_vals) >= len(opts):
                    vals = list(raw_vals[: len(opts)])
                raw_def = p.get("default")
                if vals:
                    item["options"] = opts
                    item["values"] = vals
                    if raw_def in vals:
                        item["default"] = raw_def
                    elif isinstance(raw_def, str) and raw_def in opts:
                        item["default"] = vals[opts.index(raw_def)]
                    elif isinstance(raw_def, (int, float)) and not isinstance(raw_def, bool):
                        idx = max(0, min(len(vals) - 1, int(raw_def)))
                        item["default"] = vals[idx]
                    else:
                        item["default"] = vals[0]
                else:
                    default_idx = int(raw_def) if isinstance(raw_def, (int, float)) and not isinstance(raw_def, bool) else 0
                    item["options"] = opts
                    item["default"] = max(0, min(len(opts) - 1, default_idx))
            else:
                try:
                    p_min = float(p.get("min", 0))
                    p_max = float(p.get("max", 1))
                    p_step = float(p.get("step", 0.01))
                    p_def = float(p.get("default", p_min))
                except (TypeError, ValueError):
                    continue
                if p_max <= p_min or p_step <= 0:
                    continue
                item["min"] = p_min
                item["max"] = p_max
                item["step"] = p_step
                item["default"] = max(p_min, min(p_max, p_def))
                if p.get("format") in ("times", "percent"):
                    item["format"] = p["format"]
                elif isinstance(p.get("unit"), str) and p["unit"]:
                    item["unit"] = p["unit"][:12]
            clean_params.append(item)
        if clean_params:
            clean_groups.append({"name": str(g.get("name") or "Settings")[:48], "params": clean_params})
    return clean_groups


def _groups_from_settings(raw_settings: Any) -> list[dict[str, Any]]:
    """Convert flat/grouped `manifest.settings` dict (or list) into DiyarDesk `groups`."""
    items: list[tuple[str, dict[str, Any]]] = []
    if isinstance(raw_settings, dict):
        for k, v in raw_settings.items():
            if isinstance(v, dict):
                items.append((str(v.get("key") or k), v))
    elif isinstance(raw_settings, list):
        for v in raw_settings:
            if isinstance(v, dict) and v.get("key"):
                items.append((str(v["key"]), v))
    if not items:
        return []

    grouped: dict[str, list[dict[str, Any]]] = {}
    for key, spec in items:
        group_name = str(spec.get("group") or spec.get("category") or "Settings").strip() or "Settings"
        ptype = str(spec.get("type") or "").strip().lower()
        if ptype in ("button", "label", "folderdropdown", "file"):
            continue
        param: dict[str, Any] = {
            "key": key,
            "label": spec.get("label") or spec.get("title") or spec.get("text") or key,
        }
        if isinstance(spec.get("hint"), str):
            param["hint"] = spec["hint"]
        elif isinstance(spec.get("description"), str):
            param["hint"] = spec["description"]

        raw_default = spec["default"] if "default" in spec else spec.get("value")

        if ptype == "color":
            param["type"] = "color"
            param["default"] = _sanitize_color(raw_default)
        elif ptype in ("checkbox", "boolean", "bool", "toggle"):
            param["options"] = ["Off", "On"]
            param["values"] = [False, True]
            if isinstance(raw_default, bool):
                param["default"] = raw_default
            elif isinstance(raw_default, (int, float)):
                param["default"] = bool(raw_default)
            elif isinstance(raw_default, str):
                param["default"] = raw_default.strip().lower() in ("1", "true", "yes", "on")
            else:
                param["default"] = False
        elif (isinstance(spec.get("options"), list) and spec["options"]) or (
            ptype in ("dropdown", "select") and isinstance(spec.get("items"), list) and spec["items"]
        ):
            param["options"] = spec.get("options") if isinstance(spec.get("options"), list) and spec["options"] else spec["items"]
            if "default" in spec or "value" in spec:
                param["default"] = raw_default
        else:
            param["min"] = spec.get("min", 0)
            param["max"] = spec.get("max", 1)
            param["step"] = spec.get("step", 0.01)
            param["default"] = raw_default if raw_default is not None else param["min"]
            if spec.get("format") in ("times", "percent"):
                param["format"] = spec["format"]
            elif isinstance(spec.get("unit"), str) and spec["unit"]:
                param["unit"] = spec["unit"]

        grouped.setdefault(group_name, []).append(param)

    return _sanitize_groups([{"name": gname, "params": params} for gname, params in grouped.items()])


def _copy_limited(src_fp, dst_fp, remaining_bytes: int) -> int:
    written = 0
    while True:
        chunk = src_fp.read(65536)
        if not chunk:
            break
        written += len(chunk)
        if written > remaining_bytes:
            raise ValueError("Archive uncompressed size exceeds 150 MB limit")
        dst_fp.write(chunk)
    return written


def _find_archive_thumb(theme_dir: Path, theme_id: str, manifest_thumb: Any) -> str:
    if isinstance(manifest_thumb, str) and manifest_thumb.strip():
        val = manifest_thumb.strip()
        if val.startswith(("radial-gradient", "linear-gradient", "#")):
            return val
        rel = val.lstrip("/")
        cand = (theme_dir / rel).resolve()
        try:
            cand.relative_to(theme_dir.resolve())
            if cand.is_file():
                return str(cand)
        except ValueError:
            pass
    for name in (
        "thumb.webp",
        "thumb.png",
        "thumb.jpg",
        "preview.webp",
        "preview.png",
        "preview.jpg",
    ):
        cand = theme_dir / name
        if cand.is_file():
            return str(cand.resolve())
    return (
        "radial-gradient(circle at 28% 35%, rgba(120,210,255,0.45) 0%, transparent 45%), "
        "radial-gradient(circle at 75% 70%, rgba(180,120,255,0.38) 0%, transparent 48%), "
        "linear-gradient(145deg, #1b2738 0%, #243b55 55%, #16222f 100%)"
    )


def _image_wallpaper_frag() -> str:
    """Generate a native OpenGL 3.3 Core GLSL fragment shader for image wallpapers."""
    return """#version 330 core
in vec2 v_uv;
out vec4 fragColor;

uniform float u_time;
uniform vec2 u_res;
uniform float u_brightness;
uniform float u_motion;
uniform float u_dimIcons;
uniform int u_adaptive;
uniform int u_icon_count;
uniform vec4 u_icons[64];
uniform sampler2D u_tex0;
uniform vec2 u_tex0_size;

void main() {
    vec2 res = max(u_res, vec2(1.0));
    vec2 texSize = max(u_tex0_size, vec2(1.0));
    float brightness = clamp(u_brightness > 0.001 ? u_brightness : 1.0, 0.25, 1.5);
    float motion = clamp(u_motion, 0.0, 1.0);
    float dimIcons = clamp(u_dimIcons, 0.0, 1.0);

    float screenAspect = res.x / res.y;
    float imgAspect = texSize.x / texSize.y;
    vec2 uv = vec2(v_uv.x, 1.0 - v_uv.y);
    if (screenAspect > imgAspect) {
        float scale = imgAspect / screenAspect;
        uv.y = (uv.y - 0.5) * scale + 0.5;
    } else {
        float scale = screenAspect / imgAspect;
        uv.x = (uv.x - 0.5) * scale + 0.5;
    }

    if (motion > 0.005) {
        float s = u_time * 0.35;
        float zoom = 1.0 + motion * (0.04 + 0.03 * (0.5 + 0.5 * sin(s)));
        vec2 drift = vec2(sin(s * 0.7) * 0.008, cos(s * 0.53) * 0.006) * motion;
        uv = (uv - 0.5) / zoom + 0.5 + drift;
    }

    vec3 col = texture(u_tex0, clamp(uv, 0.0, 1.0)).rgb * brightness;

    if (u_adaptive != 0 && dimIcons > 0.01 && u_icon_count > 0) {
        vec2 px = vec2(v_uv.x * res.x, (1.0 - v_uv.y) * res.y);
        float halo = 0.0;
        int n = min(u_icon_count, 64);
        for (int i = 0; i < n; i++) {
            vec4 r = u_icons[i];
            vec2 center = r.xy + 0.5 * r.zw;
            vec2 sz = max(r.zw, vec2(32.0));
            float rad = max(sz.x, sz.y) * 0.9;
            float d = length(px - center);
            float a = smoothstep(rad, rad * 0.15, d);
            halo = max(halo, a);
        }
        col = mix(col, vec3(0.031, 0.047, 0.071), halo * clamp(dimIcons, 0.0, 0.75) * 0.65);
    }

    fragColor = vec4(col, 1.0);
}
"""


def _media_params(is_video: bool) -> list[dict[str, Any]]:
    second = (
        {
            "key": "speed",
            "label": "Playback speed",
            "hint": "Speed multiplier for animated video playback",
            "min": 0.25,
            "max": 2.0,
            "step": 0.05,
            "default": 1,
            "format": "times",
        }
        if is_video
        else {
            "key": "motion",
            "label": "Gentle drift",
            "hint": "Slow ambient zoom and drift across the wallpaper",
            "min": 0,
            "max": 1,
            "step": 0.01,
            "default": 0.35,
            "format": "percent",
        }
    )
    return [
        {
            "name": "Appearance",
            "params": [
                {
                    "key": "brightness",
                    "label": "Brightness",
                    "hint": "Overall brightness of the imported wallpaper",
                    "min": 0.4,
                    "max": 1.4,
                    "step": 0.01,
                    "default": 1,
                    "format": "percent",
                },
                second,
                {
                    "key": "dimIcons",
                    "label": "Icon halo",
                    "hint": "Soft dark backdrop behind desktop icons for legibility",
                    "min": 0,
                    "max": 1,
                    "step": 0.01,
                    "default": 0.28,
                    "format": "percent",
                },
            ],
        }
    ]


def _normalize_manifest_engine(raw: Any) -> str:
    val = str(raw or "").strip().lower()
    if val in ("opengl-rust", "rust-opengl", "rust-gl", "rust", "plugin", "cdylib"):
        return "opengl-rust"
    if val in ("opengl-glsl", "opengl", "gl", "glsl", "shader"):
        return "opengl-glsl"
    if val in ("native-video", "video"):
        return "native-video"
    return ""


def inspect_theme_archive(source: Path) -> dict[str, Any]:
    """Inspect a theme file/archive before import and classify its native target engine."""
    src = Path(source)
    if not src.is_file():
        raise ValueError(f"Selected file does not exist: {src}")
    if src.stat().st_size == 0:
        raise ValueError("Selected file is empty.")
    ext = src.suffix.lower()
    if ext not in SUPPORTED_EXTS:
        raise ValueError(f"Unsupported file type: {ext or 'none'}")

    title = _pretty_title(src.stem)
    if ext in SHADER_EXTS or ext in IMAGE_EXTS:
        return {
            "kind": "opengl-glsl",
            "engines": ["opengl-glsl"],
            "requires_native_trust": False,
            "has_rust_source": False,
            "has_prebuilt_binary": False,
            "name": title,
        }

    if ext in VIDEO_EXTS:
        return {
            "kind": "native-video",
            "engines": ["native-video"],
            "requires_native_trust": False,
            "has_rust_source": False,
            "has_prebuilt_binary": False,
            "name": title,
        }

    try:
        zf_ctx = zipfile.ZipFile(src, "r")
    except zipfile.BadZipFile as exc:
        raise ValueError("Archive is corrupted or not a valid ZIP file.") from exc

    with zf_ctx as zf:
        entries = _safe_zip_members(zf, allow_native=True)
        rel_paths = ["/".join(parts) for _, parts in entries]
        rel_lower = {p.lower(): info for (info, parts), p in zip(entries, rel_paths)}

        manifest: dict[str, Any] = {}
        for mname in ("manifest.json", "theme.json"):
            if mname in rel_lower:
                try:
                    raw = zf.read(rel_lower[mname]).decode("utf-8", errors="replace")
                    parsed = json.loads(raw)
                    if isinstance(parsed, dict):
                        manifest = parsed
                        break
                except (OSError, ValueError):
                    pass

        name = str(manifest.get("name") or manifest.get("title") or title)[:60]
        declared = _normalize_manifest_engine(manifest.get("engine"))

        has_cargo = "cargo.toml" in rel_lower
        has_rs = any(p.lower().endswith(".rs") for p in rel_paths)
        has_rust_source = has_cargo and has_rs
        has_prebuilt_binary = any(Path(p).suffix.lower() in NATIVE_BIN_EXTS for p in rel_paths)
        has_rust_plugin = has_rust_source or has_prebuilt_binary or declared == "opengl-rust"
        has_glsl = any(Path(p).suffix.lower() in SHADER_EXTS for p in rel_paths)
        has_video = any(Path(p).suffix.lower() in VIDEO_EXTS for p in rel_paths)

        # Reject archives containing disallowed/native extensions unless they are genuine Rust plugins
        if not has_rust_plugin:
            for _, parts in entries:
                if not _is_allowed_archive_member(parts[-1], allow_native=False):
                    raise ValueError(f"Unsupported file type in theme archive: {'/'.join(parts)}")

        if has_rust_plugin:
            engine = "opengl-rust"
        elif declared == "opengl-glsl" or has_glsl or bool(manifest.get("shader")):
            engine = "opengl-glsl"
        elif declared == "native-video" or has_video:
            engine = "native-video"
        else:
            raise ValueError(
                "Archive must contain a GLSL shader (.frag/.glsl), a Rust OpenGL plugin, or a video file."
            )

        return {
            "kind": engine,
            "engines": [engine],
            "requires_native_trust": engine == "opengl-rust",
            "has_rust_source": has_rust_source,
            "has_prebuilt_binary": has_prebuilt_binary,
            "name": name,
        }


def _safe_rel_file(theme_dir: Path, rel: str, allowed_exts: set[str] | None = None) -> str:
    clean = str(rel or "").strip().lstrip("/").replace("\\", "/")
    if not clean:
        raise ValueError("Empty relative path in theme manifest")
    cand = (theme_dir / clean).resolve()
    try:
        cand.relative_to(theme_dir.resolve())
    except ValueError as exc:
        raise ValueError(f"Unsafe path in theme manifest: {rel}") from exc
    if not cand.is_file():
        raise ValueError(f"Referenced asset not found in archive: {clean}")
    if allowed_exts is not None and cand.suffix.lower() not in allowed_exts:
        raise ValueError(f"Unsupported asset extension: {clean}")
    return clean


def _find_entry_glsl(theme_dir: Path, preferred: str | None = None) -> str:
    if preferred:
        return _safe_rel_file(theme_dir, preferred, SHADER_EXTS)
    for name in ("main.frag", "shader.frag", "main.glsl", "shader.glsl"):
        if (theme_dir / name).is_file():
            return name
    root_frag = sorted(
        p.name for p in theme_dir.iterdir() if p.is_file() and p.suffix.lower() in SHADER_EXTS
    )
    if root_frag:
        return root_frag[0]
    nested_frag = sorted(
        p.relative_to(theme_dir).as_posix()
        for p in theme_dir.rglob("*")
        if p.is_file() and p.suffix.lower() in SHADER_EXTS
    )
    if nested_frag:
        return nested_frag[0]
    raise ValueError("No .frag or .glsl fragment shader found in archive")


def _find_prebuilt_plugin(theme_dir: Path, preferred: str | None = None) -> str | None:
    ext = _platform_lib_ext()
    if preferred:
        clean = str(preferred).strip().lstrip("/").replace("\\", "/")
        cand = (theme_dir / clean).resolve()
        try:
            cand.relative_to(theme_dir.resolve())
            if cand.is_file() and cand.suffix.lower() == ext:
                return clean
        except ValueError:
            pass
    plat_dir = theme_dir / "bin" / _platform_bin_subdir()
    if plat_dir.is_dir():
        for p in sorted(plat_dir.iterdir()):
            if p.is_file() and p.suffix.lower() == ext:
                return p.relative_to(theme_dir).as_posix()
    for p in sorted(theme_dir.iterdir()):
        if p.is_file() and p.suffix.lower() == ext:
            return p.name
    return None


def _compile_rust_plugin(theme_dir: Path, timeout_sec: int = 300) -> str:
    """Compile a Rust `cdylib` theme plugin using system `cargo` into `bin/<plat>/plugin.{so,dll}`."""
    cargo_bin = shutil.which("cargo")
    if not cargo_bin:
        raise ValueError(
            "Rust eklenti paketini kaynak koddan derlemek için sistemde `cargo` (Rust araç zinciri) gerekli."
        )
    cargo_toml = theme_dir / "Cargo.toml"
    if not cargo_toml.is_file():
        raise ValueError("Rust eklenti paketinde Cargo.toml bulunamadı.")
    proc = subprocess.run(
        [cargo_bin, "build", "--release"],
        cwd=str(theme_dir),
        capture_output=True,
        text=True,
        timeout=timeout_sec,
        check=False,
    )
    if proc.returncode != 0:
        tail = (proc.stderr or proc.stdout or "").strip().splitlines()[-12:]
        raise ValueError("Rust eklentisi derlenemedi:\n" + "\n".join(tail))

    ext = _platform_lib_ext()
    rel_dir = theme_dir / "target" / "release"
    built = sorted(
        p for p in rel_dir.iterdir() if p.is_file() and p.suffix.lower() == ext
    ) if rel_dir.is_dir() else []
    if not built:
        raise ValueError(
            f"Cargo derlemesi tamamlandı ancak target/release altında {ext} (`crate-type = [\"cdylib\"]`) bulunamadı."
        )

    out_dir = theme_dir / "bin" / _platform_bin_subdir()
    out_dir.mkdir(parents=True, exist_ok=True)
    out_file = out_dir / f"plugin{ext}"
    shutil.copy2(built[0], out_file)
    shutil.rmtree(theme_dir / "target", ignore_errors=True)
    return out_file.relative_to(theme_dir).as_posix()


def import_theme_file(
    source: Path,
    custom_dir: Path | None = None,
    reserved_ids: set[str] | None = None,
    *,
    preferred_engine: str | None = None,
    allow_native_code: bool = False,
) -> dict[str, Any]:
    """Import a native theme package (OpenGL GLSL, Rust cdylib plugin, or video), shader, image, or video."""
    src = Path(source)
    if not src.is_file():
        raise ValueError(f"Selected file does not exist: {src}")
    if src.stat().st_size == 0:
        raise ValueError("Selected file is empty.")
    ext = src.suffix.lower()
    if ext not in SUPPORTED_EXTS:
        raise ValueError(f"Unsupported file type: {ext or 'none'}")
    if ext not in ARCHIVE_EXTS and src.stat().st_size > MAX_ARCHIVE_BYTES:
        raise ValueError("Selected file exceeds 150 MB size limit.")

    info_scan = inspect_theme_archive(src)
    chosen_engine = _normalize_manifest_engine(preferred_engine)
    if chosen_engine and chosen_engine not in info_scan["engines"]:
        chosen_engine = ""
    if not chosen_engine:
        chosen_engine = info_scan["engines"][0]

    if chosen_engine == "opengl-rust" and not allow_native_code:
        raise PermissionError(
            "Native Rust + OpenGL eklentisi çalıştırılabilir kod içerir; içe aktarmak için güvenlik onayı gereklidir."
        )

    target_root = custom_dir or custom_themes_dir()
    target_root.mkdir(parents=True, exist_ok=True)
    current = load_custom_themes(target_root)
    taken = set(reserved_ids or set()) | {str(t.get("id")) for t in current if t.get("id")}

    theme_id = _unique_id(_slugify(src.stem), taken, target_root)
    theme_dir = target_root / theme_id
    theme_dir.mkdir(parents=True, exist_ok=True)

    try:
        if ext in ARCHIVE_EXTS:
            try:
                zf_ctx = zipfile.ZipFile(src, "r")
            except zipfile.BadZipFile as exc:
                raise ValueError("Archive is corrupted or not a valid ZIP file.") from exc
            with zf_ctx as zf:
                entries = _safe_zip_members(zf, allow_native=(chosen_engine == "opengl-rust"))
                remaining = MAX_ARCHIVE_BYTES
                for info, parts in entries:
                    dest = (theme_dir / Path(*parts)).resolve()
                    dest.relative_to(theme_dir.resolve())
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    with zf.open(info, "r") as zin, dest.open("wb") as zout:
                        remaining -= _copy_limited(zin, zout, remaining)
            manifest: dict[str, Any] = {}
            for mname in ("manifest.json", "theme.json"):
                mp = theme_dir / mname
                if mp.is_file():
                    try:
                        parsed = json.loads(mp.read_text(encoding="utf-8"))
                    except (OSError, ValueError) as exc:
                        raise ValueError(f"Invalid {mname} in theme archive.") from exc
                    if not isinstance(parsed, dict):
                        raise ValueError(f"Invalid {mname} structure (expected JSON object).")
                    manifest = parsed
                    break
            if not manifest:
                lively_info = theme_dir / "LivelyInfo.json"
                if lively_info.is_file():
                    try:
                        li = json.loads(lively_info.read_text(encoding="utf-8"))
                        if isinstance(li, dict):
                            manifest = {
                                "name": li.get("Title"),
                                "desc": li.get("Desc"),
                                "entry": li.get("FileName"),
                                "thumb": li.get("Thumbnail") or li.get("Preview"),
                            }
                    except (OSError, ValueError):
                        pass
            lively_props_raw: Any = None
            lively_props = theme_dir / "LivelyProperties.json"
            if lively_props.is_file():
                try:
                    lively_props_raw = json.loads(lively_props.read_text(encoding="utf-8"))
                except (OSError, ValueError):
                    lively_props_raw = None
            thumb_spec = manifest.get("thumb") or manifest.get("thumbnail") or manifest.get("preview")
            groups = (
                _sanitize_groups(manifest.get("groups"))
                or _groups_from_settings(manifest.get("settings"))
                or _groups_from_settings(lively_props_raw)
            )

            if chosen_engine == "opengl-glsl":
                preferred_shader = manifest.get("shader") or manifest.get("fragment") or manifest.get("entry")
                entry = _find_entry_glsl(theme_dir, preferred_shader)
                vert_spec = manifest.get("vert") or manifest.get("vertex")
                vert_rel = _safe_rel_file(theme_dir, vert_spec, {".vert", ".glsl"}) if vert_spec else None
                textures_rel: list[str] = []
                raw_textures = manifest.get("textures")
                if isinstance(raw_textures, list):
                    for tpath in raw_textures[:4]:
                        if isinstance(tpath, str) and tpath.strip():
                            textures_rel.append(_safe_rel_file(theme_dir, tpath, IMAGE_EXTS))
                title = str(manifest.get("name") or manifest.get("title") or _pretty_title(src.stem))[:60]
                theme_obj = {
                    "id": theme_id,
                    "name": title,
                    "desc": str(manifest.get("desc") or manifest.get("description") or "Imported OpenGL 3.3 Core GLSL shader theme."),
                    "engine": "opengl-glsl",
                    "themeDir": str(theme_dir.resolve()),
                    "entry": entry,
                    "status": "ready",
                    "product": "free",
                    "custom": True,
                    "imported": True,
                    "adaptive": bool(manifest.get("adaptive", True)),
                    "thumb": _find_archive_thumb(theme_dir, theme_id, thumb_spec),
                }
                if vert_rel:
                    theme_obj["vert"] = vert_rel
                if textures_rel:
                    theme_obj["textures"] = textures_rel
                if groups:
                    theme_obj["groups"] = groups

            elif chosen_engine == "opengl-rust":
                preferred_bin = manifest.get("plugin") or manifest.get("binary")
                entry = _find_prebuilt_plugin(theme_dir, preferred_bin)
                if entry is None:
                    entry = _compile_rust_plugin(theme_dir)
                title = str(manifest.get("name") or manifest.get("title") or _pretty_title(src.stem))[:60]
                theme_obj = {
                    "id": theme_id,
                    "name": title,
                    "desc": str(manifest.get("desc") or manifest.get("description") or "Imported native Rust + OpenGL 3.3 plugin theme."),
                    "engine": "opengl-rust",
                    "themeDir": str(theme_dir.resolve()),
                    "entry": entry,
                    "status": "ready",
                    "product": "free",
                    "custom": True,
                    "imported": True,
                    "adaptive": bool(manifest.get("adaptive", True)),
                    "thumb": _find_archive_thumb(theme_dir, theme_id, thumb_spec),
                }
                if groups:
                    theme_obj["groups"] = groups

            else:
                preferred_video = manifest.get("entry") or manifest.get("video") or manifest.get("file")
                if preferred_video:
                    entry = _safe_rel_file(theme_dir, str(preferred_video), VIDEO_EXTS)
                else:
                    vids = sorted(
                        p.relative_to(theme_dir).as_posix()
                        for p in theme_dir.rglob("*")
                        if p.is_file() and p.suffix.lower() in VIDEO_EXTS
                    )
                    if not vids:
                        raise ValueError("No supported video file found in archive.")
                    entry = vids[0]
                title = str(manifest.get("name") or manifest.get("title") or _pretty_title(src.stem))[:60]
                theme_obj = {
                    "id": theme_id,
                    "name": title,
                    "desc": str(manifest.get("desc") or manifest.get("description") or "Imported native video wallpaper."),
                    "engine": "native-video",
                    "mediaType": "video",
                    "themeDir": str(theme_dir.resolve()),
                    "entry": entry,
                    "status": "ready",
                    "product": "free",
                    "custom": True,
                    "imported": True,
                    "adaptive": False,
                    "thumb": _find_archive_thumb(theme_dir, theme_id, thumb_spec),
                    "groups": groups or _media_params(True),
                }

        elif ext in SHADER_EXTS:
            raw_glsl = src.read_bytes()
            if not raw_glsl or b"\x00" in raw_glsl or len(raw_glsl) > 2 * 1024 * 1024:
                raise ValueError(f"Shader file is empty, too large, or corrupted: {src.name}")
            glsl_src = raw_glsl.decode("utf-8", errors="replace")
            title = _pretty_title(src.stem)
            (theme_dir / "main.frag").write_text(glsl_src, encoding="utf-8")
            theme_obj = {
                "id": theme_id,
                "name": title[:60],
                "desc": "Imported OpenGL 3.3 Core GLSL fragment shader.",
                "engine": "opengl-glsl",
                "themeDir": str(theme_dir.resolve()),
                "entry": "main.frag",
                "status": "ready",
                "product": "free",
                "custom": True,
                "imported": True,
                "adaptive": True,
                "thumb": (
                    "radial-gradient(circle at 28% 35%, rgba(168,95,255,0.52) 0%, transparent 50%), "
                    "radial-gradient(circle at 75% 68%, rgba(72,210,255,0.42) 0%, transparent 48%), "
                    "linear-gradient(150deg, #131126 0%, #1d2642 55%, #111829 100%)"
                ),
                "groups": [
                    {
                        "name": "Shader",
                        "params": [
                            {"key": "speed", "label": "Speed", "min": 0.1, "max": 3.0, "step": 0.05, "default": 1.0, "format": "times"},
                            {"key": "brightness", "label": "Brightness", "min": 0.4, "max": 1.4, "step": 0.01, "default": 1.0, "format": "percent"},
                        ],
                    }
                ],
            }

        elif ext in VIDEO_EXTS:
            media_name = f"media{ext}"
            with src.open("rb") as min_f, (theme_dir / media_name).open("wb") as mout_f:
                _copy_limited(min_f, mout_f, MAX_ARCHIVE_BYTES)
            title = _pretty_title(src.stem)
            theme_obj = {
                "id": theme_id,
                "name": title,
                "desc": "Imported native animated video wallpaper.",
                "engine": "native-video",
                "mediaType": "video",
                "themeDir": str(theme_dir.resolve()),
                "entry": media_name,
                "status": "ready",
                "product": "free",
                "custom": True,
                "imported": True,
                "adaptive": False,
                "thumb": (
                    "radial-gradient(circle at 32% 38%, rgba(255,170,95,0.45) 0%, transparent 48%), "
                    "linear-gradient(150deg, #1e2130 0%, #342f48 55%, #1b1d29 100%)"
                ),
                "groups": _media_params(True),
            }

        else:
            media_name = f"media{ext}"
            with src.open("rb") as min_f, (theme_dir / media_name).open("wb") as mout_f:
                _copy_limited(min_f, mout_f, MAX_ARCHIVE_BYTES)
            (theme_dir / "wallpaper.frag").write_text(_image_wallpaper_frag(), encoding="utf-8")
            title = _pretty_title(src.stem)
            theme_obj = {
                "id": theme_id,
                "name": title,
                "desc": "Imported native OpenGL image wallpaper.",
                "engine": "opengl-glsl",
                "mediaType": "image",
                "themeDir": str(theme_dir.resolve()),
                "entry": "wallpaper.frag",
                "textures": [media_name],
                "status": "ready",
                "product": "free",
                "custom": True,
                "imported": True,
                "adaptive": True,
                "thumb": str((theme_dir / media_name).resolve()),
                "groups": _media_params(False),
            }

        current.append(theme_obj)
        save_custom_themes(target_root, current)
        return theme_obj
    except Exception:
        shutil.rmtree(theme_dir, ignore_errors=True)
        raise


def remove_custom_theme(theme_id: str, custom_dir: Path | None = None) -> bool:
    """Remove an imported custom theme from registry and disk."""
    target_root = custom_dir or custom_themes_dir()
    current = load_custom_themes(target_root)
    kept = [t for t in current if t.get("id") != theme_id]
    if len(kept) == len(current):
        return False
    save_custom_themes(target_root, kept)
    theme_dir = (target_root / Path(theme_id).name).resolve()
    try:
        theme_dir.relative_to(target_root.resolve())
        if theme_dir.is_dir():
            shutil.rmtree(theme_dir, ignore_errors=True)
    except ValueError:
        pass
    return True
