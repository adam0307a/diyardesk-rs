# DiyarDesk Theme SDK & Custom Theme Guide

DiyarDesk supports importing native custom wallpapers directly from **Settings → `+ Import theme…`** across **Windows**, **Linux**, **macOS**, and **Android Tablets**. All themes run natively on **Rust + OpenGL 3.3 Core / ES 3.0** (`native/diyardesk-gl`) or platform hardware video decoders — with zero HTML, zero JavaScript, and zero WebView.

---

## 1. Supported Import Formats

| Format | Extensions | Engine | Notes |
| --- | --- | --- | --- |
| **Native Theme Package** | `.zip`, `.deskland` | `opengl-glsl`, `opengl-rust`, or `native-video` | Archive containing `manifest.json` (or `theme.json`), shaders/textures, a Rust `cdylib` plugin (desktop, trust-prompted), or a video file. Limits: **150 MB** uncompressed, **2,000 files** max. |
| **GLSL Fragment Shader** | `.glsl`, `.frag` | `opengl-glsl` | OpenGL 3.3 Core fragment shader (auto-translated to `#version 300 es` on Android GLES 3.0). |
| **Image Wallpaper** | `.png`, `.jpg`, `.jpeg`, `.webp`, `.gif`, `.bmp` | `opengl-glsl` | Rendered natively via a generated GLSL 330 shader (`wallpaper.frag`) with aspect-ratio cover scaling, ambient drift, brightness, and `dimIcons` icon halos. |
| **Video Wallpaper** | `.mp4`, `.webm`, `.mkv`, `.mov` | `native-video` | Hardware-decoded looping playback (WPF `MediaElement`/`mpv`, `libmpv`/`GStreamer`, `AVQueuePlayer`, Android `MediaPlayer`). |

> **Security Rules:** Packages are validated for Zip Slip (`..`) traversal, symlinks, and disallowed file extensions (HTML and unapproved binaries are rejected). Desktop Rust `cdylib` plugins require explicit user approval before loading or building.

---

## 2. GLSL Shader Package Layout & `manifest.json`

```text
my-shader-theme.deskland
├── manifest.json       # metadata, engine, textures, and UI controls
├── main.frag           # fragment shader (or custom entry filename)
├── preview.png         # optional thumbnail
└── textures/
    └── noise.png       # optional RGBA8 texture bound to u_tex0..u_tex3
```

### Example `manifest.json`
```json
{
  "name": "Starlight Reef",
  "desc": "Bioluminescent coral clusters that glow around desktop icons.",
  "engine": "opengl-glsl",
  "entry": "main.frag",
  "textures": ["textures/noise.png"],
  "adaptive": true,
  "groups": [
    {
      "name": "Atmosphere",
      "params": [
        {
          "key": "glow",
          "label": "Glow Intensity",
          "min": 0.0,
          "max": 1.0,
          "step": 0.01,
          "default": 0.65,
          "format": "percent"
        },
        {
          "key": "tint",
          "label": "Coral Tint",
          "type": "color",
          "default": "#40e0d0"
        }
      ]
    }
  ]
}
```

---

## 3. Standard GLSL Uniforms (`CustomGlslRenderer`)

If your `.frag`/`.glsl` file omits `#version`, DiyarDesk prepends `#version 330 core` (or `#version 300 es` on Android) along with all standard uniforms:

- `in vec2 v_uv;` (`0..1`, bottom-left origin) and `out vec4 fragColor;`
- `uniform vec2 u_res;` (logical CSS px) and `uniform vec2 u_res_px;` (physical px)
- `uniform float u_time;`, `uniform float u_dt;`, `uniform float u_seed;`, `uniform float u_solar;`
- `uniform vec4 u_mouse;` (`x, y, active, down`) and `uniform vec2 u_pointer;`
- `uniform int u_adaptive;`, `uniform int u_icon_count;`, `uniform vec4 u_icons[64];` (`x, y, w, h` in CSS px, top-left origin)
- `uniform float u_param_f[16];`, `uniform vec4 u_param_c[8];`, plus automatic named uniforms `uniform float u_<key>;` / `uniform vec4 u_<colorKey>;`
- `uniform sampler2D u_tex0..u_tex3;` and `uniform vec2 u_tex0_size..u_tex3_size;`

---

## 4. Native Rust + OpenGL 3.3 Built-In Themes

Built-in themes live in `native/diyardesk-gl/src/` and are registered in `theme_registry.rs` and `resources/themes.json`. See `AGENTS.md` and existing modules (e.g., `liquidglass/`, `studio_glass/`, `meadow/`, `lily/`) for the full integration checklist.
