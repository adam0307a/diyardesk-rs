import json
import zipfile
from pathlib import Path

import pytest

from deskland_linux.config import Log, ThemeRegistry
from deskland_linux.importer import (
    import_theme_file,
    inspect_theme_archive,
    load_custom_themes,
    remove_custom_theme,
)


def test_import_glsl_shader_and_remove(tmp_path: Path) -> None:
    custom_dir = tmp_path / "custom"
    src = tmp_path / "neon-grid.frag"
    src.write_text(
        "#version 330 core\nin vec2 v_uv; out vec4 fragColor;\nvoid main(){ fragColor = vec4(v_uv, 0.5, 1.0); }\n",
        encoding="utf-8",
    )

    theme = import_theme_file(src, custom_dir=custom_dir, reserved_ids={"meadow", "beach"})
    assert theme["id"] == "custom-neon-grid"
    assert theme["name"] == "neon grid"
    assert theme["engine"] == "opengl-glsl"
    assert theme["imported"] is True
    assert theme["status"] == "ready"
    assert theme["product"] == "free"
    assert theme["entry"] == "main.frag"
    assert (custom_dir / "custom-neon-grid" / "main.frag").is_file()
    assert not (custom_dir / "custom-neon-grid" / "index.html").exists()
    assert len(load_custom_themes(custom_dir)) == 1

    assert remove_custom_theme("custom-neon-grid", custom_dir=custom_dir) is True
    assert load_custom_themes(custom_dir) == []
    assert not (custom_dir / "custom-neon-grid").exists()


def test_import_zip_with_single_root_and_manifest(tmp_path: Path) -> None:
    custom_dir = tmp_path / "custom"
    pkg = tmp_path / "sunset-pack.deskland"
    with zipfile.ZipFile(pkg, "w") as zf:
        zf.writestr(
            "sunset/manifest.json",
            json.dumps({"name": "Sunset Sky", "engine": "opengl-glsl", "shader": "scene.frag", "adaptive": True}),
        )
        zf.writestr(
            "sunset/scene.frag",
            "#version 330 core\nin vec2 v_uv; out vec4 fragColor; void main(){ fragColor = vec4(1.0); }\n",
        )
        zf.writestr("sunset/thumb.png", b"\x89PNG\r\n\x1a\n")

    theme = import_theme_file(pkg, custom_dir=custom_dir, reserved_ids=set())
    assert theme["name"] == "Sunset Sky"
    assert theme["engine"] == "opengl-glsl"
    assert theme["adaptive"] is True
    assert theme["entry"] == "scene.frag"
    assert theme["thumb"].endswith("thumb.png")
    assert (custom_dir / theme["id"] / "scene.frag").is_file()


def test_import_zip_rejects_traversal(tmp_path: Path) -> None:
    custom_dir = tmp_path / "custom"
    bad = tmp_path / "evil.zip"
    with zipfile.ZipFile(bad, "w") as zf:
        zf.writestr("../escape.frag", "bad")

    with pytest.raises(ValueError, match="Unsafe"):
        import_theme_file(bad, custom_dir=custom_dir)


def test_import_image_generates_native_glsl_and_registry_merges(tmp_path: Path) -> None:
    res = tmp_path / "resources"
    res.mkdir()
    (res / "themes.json").write_text(
        json.dumps({"themes": [{"id": "beach", "name": "Beach", "status": "ready", "product": "free"}]}),
        encoding="utf-8",
    )

    custom_dir = tmp_path / "custom"
    img = tmp_path / "forest_photo.png"
    img.write_bytes(b"\x89PNG\r\n\x1a\nfake")

    theme = import_theme_file(img, custom_dir=custom_dir, reserved_ids={"beach"})
    assert theme["engine"] == "opengl-glsl"
    assert theme["mediaType"] == "image"
    assert theme["entry"] == "wallpaper.frag"
    assert theme["textures"] == ["media.png"]
    assert theme["adaptive"] is True
    assert len(theme["groups"][0]["params"]) == 3
    assert (custom_dir / theme["id"] / "media.png").is_file()
    frag_text = (custom_dir / theme["id"] / "wallpaper.frag").read_text(encoding="utf-8")
    assert "uniform sampler2D u_tex0;" in frag_text
    assert "uniform vec2 u_tex0_size;" in frag_text
    assert not (custom_dir / theme["id"] / "index.html").exists()

    reg = ThemeRegistry(res, Log(tmp_path / "test.log"), custom_dir=custom_dir)
    assert reg.allowed(theme["id"]) is True
    merged = json.loads(reg.merged_json_bytes().decode("utf-8"))
    assert [t["id"] for t in merged["themes"]] == ["beach", theme["id"]]


def test_import_video_creates_native_video_theme(tmp_path: Path) -> None:
    custom_dir = tmp_path / "custom"
    vid = tmp_path / "ocean_waves.mp4"
    vid.write_bytes(b"\x00\x00\x00\x18ftypmp42fake")

    theme = import_theme_file(vid, custom_dir=custom_dir)
    assert theme["engine"] == "native-video"
    assert theme["mediaType"] == "video"
    assert theme["entry"] == "media.mp4"
    assert (custom_dir / theme["id"] / "media.mp4").is_file()
    assert not (custom_dir / theme["id"] / "index.html").exists()


def test_import_rejects_html_corrupt_and_invalid_inputs(tmp_path: Path) -> None:
    custom_dir = tmp_path / "custom"

    # 0. Standalone HTML is rejected
    html_file = tmp_path / "legacy.html"
    html_file.write_text("<html><body>legacy</body></html>", encoding="utf-8")
    with pytest.raises(ValueError, match="Unsupported file type"):
        import_theme_file(html_file, custom_dir=custom_dir)

    # 1. Corrupt ZIP bytes
    corrupt = tmp_path / "broken.zip"
    corrupt.write_bytes(b"not a zip archive")
    with pytest.raises(ValueError, match="(?i)corrupted|zip"):
        import_theme_file(corrupt, custom_dir=custom_dir)

    # 2. ZIP without any shader, Rust plugin, or video
    no_native = tmp_path / "empty_content.zip"
    with zipfile.ZipFile(no_native, "w") as zf:
        zf.writestr("readme.txt", "hello")
    with pytest.raises(ValueError, match="GLSL|Rust|video"):
        import_theme_file(no_native, custom_dir=custom_dir)

    # 3. Invalid JSON manifest
    bad_manifest = tmp_path / "badmanifest.zip"
    with zipfile.ZipFile(bad_manifest, "w") as zf:
        zf.writestr("manifest.json", "{broken json")
        zf.writestr("main.frag", "#version 330 core\nout vec4 c; void main(){c=vec4(1.0);}")
    with pytest.raises(ValueError, match="manifest.json"):
        import_theme_file(bad_manifest, custom_dir=custom_dir)

    # 4. Configured shader entry missing from ZIP
    missing_entry = tmp_path / "missingentry.zip"
    with zipfile.ZipFile(missing_entry, "w") as zf:
        zf.writestr("manifest.json", json.dumps({"engine": "opengl-glsl", "shader": "does_not_exist.frag"}))
        zf.writestr("main.frag", "#version 330 core\nout vec4 c; void main(){c=vec4(1.0);}")
    with pytest.raises(ValueError, match="not found"):
        import_theme_file(missing_entry, custom_dir=custom_dir)

    # 5. Empty 0-byte file
    empty = tmp_path / "empty.png"
    empty.write_bytes(b"")
    with pytest.raises(ValueError, match="(?i)empty"):
        import_theme_file(empty, custom_dir=custom_dir)

    # Nothing left behind on disk or registry after failed imports
    assert load_custom_themes(custom_dir) == []
    dirs = [p for p in custom_dir.iterdir() if p.is_dir()] if custom_dir.exists() else []
    assert dirs == []


def test_import_zip_with_settings_object_and_description(tmp_path: Path) -> None:
    res = tmp_path / "resources"
    res.mkdir()
    (res / "themes.json").write_text(json.dumps({"themes": []}), encoding="utf-8")
    custom_dir = tmp_path / "custom"

    pkg = tmp_path / "solar-system.zip"
    manifest = {
        "id": "interactive-solar-system",
        "name": "Interactive Solar System & Black Hole",
        "description": "Adaptive space shader with black hole core.",
        "engine": "opengl-glsl",
        "shader": "main.frag",
        "preview": "preview.png",
        "adaptive": True,
        "settings": {
            "centerBodyType": {
                "key": "centerBodyType",
                "group": "Black Hole & Core",
                "label": "Central body type",
                "type": "select",
                "options": [
                    {"label": "Supermassive Black Hole", "value": "BlackHole"},
                    {"label": "Central Grand Sun", "value": "Sun"},
                    {"label": "None", "value": "None"},
                ],
                "default": "BlackHole",
            },
            "planetCount": {
                "key": "planetCount",
                "group": "Solar System",
                "label": "Planet count",
                "type": "range",
                "min": 1,
                "max": 6,
                "step": 1,
                "default": 3,
            },
            "shootingStars": {
                "key": "shootingStars",
                "group": "Space",
                "label": "Shooting stars",
                "type": "checkbox",
                "default": True,
            },
        },
    }
    with zipfile.ZipFile(pkg, "w") as zf:
        zf.writestr("manifest.json", json.dumps(manifest))
        zf.writestr("main.frag", "#version 330 core\nout vec4 c; void main(){c=vec4(1.0);}")
        zf.writestr("preview.png", b"\x89PNG\r\n\x1a\n")

    theme = import_theme_file(pkg, custom_dir=custom_dir, reserved_ids=set())
    assert theme["name"] == "Interactive Solar System & Black Hole"
    assert theme["desc"] == "Adaptive space shader with black hole core."
    assert theme["adaptive"] is True
    assert theme["thumb"].endswith("preview.png")
    assert len(theme["groups"]) == 3
    assert theme["groups"][0]["name"] == "Black Hole & Core"
    cb = theme["groups"][0]["params"][0]
    assert cb["options"] == ["Supermassive Black Hole", "Central Grand Sun", "None"]
    assert cb["values"] == ["BlackHole", "Sun", "None"]
    assert cb["default"] == "BlackHole"
    ss = theme["groups"][2]["params"][0]
    assert ss["options"] == ["Off", "On"]
    assert ss["values"] == [False, True]
    assert ss["default"] is True

    reg = ThemeRegistry(res, Log(tmp_path / "test.log"), custom_dir=custom_dir)
    defs = reg.defaults(theme["id"])
    assert defs["centerBodyType"] == "BlackHole"
    assert defs["planetCount"] == 3.0
    assert defs["shootingStars"] is True


def test_import_zip_rejects_disallowed_extensions_and_allows_safe_assets(tmp_path: Path) -> None:
    custom_dir = tmp_path / "custom"

    for bad_name in ("payload.exe", "run.sh", "install.bat", "index.html", "evil_binary"):
        pkg = tmp_path / f"bad_{bad_name.replace('.', '_')}.zip"
        with zipfile.ZipFile(pkg, "w") as zf:
            zf.writestr("main.frag", "#version 330 core\nout vec4 c; void main(){c=vec4(1.0);}")
            zf.writestr(bad_name, b"MZfake")
        with pytest.raises(ValueError, match="Unsupported file type in theme archive"):
            import_theme_file(pkg, custom_dir=custom_dir)

    good = tmp_path / "shader-pack.deskland"
    with zipfile.ZipFile(good, "w") as zf:
        zf.writestr("shaders/wave.glsl", "void main(){}")
        zf.writestr("LICENSE", "GPL-3.0")
    theme = import_theme_file(good, custom_dir=custom_dir)
    assert (custom_dir / theme["id"] / "shaders" / "wave.glsl").is_file()
    assert (custom_dir / theme["id"] / "LICENSE").is_file()


def test_inspect_and_import_opengl_glsl_zip(tmp_path: Path) -> None:
    glsl_zip = tmp_path / "neon-glsl.zip"
    with zipfile.ZipFile(glsl_zip, "w") as zf:
        zf.writestr(
            "manifest.json",
            json.dumps(
                {
                    "name": "Neon GLSL",
                    "engine": "opengl-glsl",
                    "shader": "main.frag",
                    "adaptive": True,
                    "groups": [
                        {
                            "name": "Shader",
                            "params": [
                                {"key": "speed", "label": "Speed", "min": 0.2, "max": 3.0, "step": 0.1, "default": 1.0},
                                {"key": "accent", "label": "Accent", "type": "color", "default": "#32c5b8"},
                            ],
                        }
                    ],
                }
            ),
        )
        zf.writestr(
            "main.frag",
            "#version 330 core\nin vec2 v_uv; out vec4 fragColor;\nvoid main(){ fragColor = vec4(v_uv, 0.5, 1.0); }\n",
        )

    scan = inspect_theme_archive(glsl_zip)
    assert scan["kind"] == "opengl-glsl"
    assert scan["engines"] == ["opengl-glsl"]
    assert scan["requires_native_trust"] is False

    custom_dir = tmp_path / "custom"
    theme = import_theme_file(glsl_zip, custom_dir=custom_dir)
    assert theme["engine"] == "opengl-glsl"
    assert theme["entry"] == "main.frag"
    assert theme["custom"] is True
    assert (Path(theme["themeDir"]) / "main.frag").is_file()
    assert not (Path(theme["themeDir"]) / "index.html").exists()


def test_inspect_rust_plugin_requires_security_approval(tmp_path: Path) -> None:
    rust_zip = tmp_path / "rust-plugin.zip"
    with zipfile.ZipFile(rust_zip, "w") as zf:
        zf.writestr("manifest.json", json.dumps({"name": "Rust Plug", "engine": "opengl-rust"}))
        zf.writestr("Cargo.toml", "[package]\nname='p'\nversion='0.1.0'\nedition='2021'\n[lib]\ncrate-type=['cdylib']\n")
        zf.writestr("src/lib.rs", "pub extern \"C\" fn ddgl_plugin_abi_version() -> u32 { 1 }\n")

    scan = inspect_theme_archive(rust_zip)
    assert scan["kind"] == "opengl-rust"
    assert scan["requires_native_trust"] is True
    assert scan["has_rust_source"] is True

    with pytest.raises(PermissionError):
        import_theme_file(rust_zip, custom_dir=tmp_path / "custom", allow_native_code=False)
