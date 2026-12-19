# Contributing to DiyarDesk

Thank you for your interest in contributing to **DiyarDesk** (`GPL-3.0`)!  
DiyarDesk is an independent community fork based on Deskland Preview, built around a **100% native Rust + OpenGL 3.3 Core / ES 3.0** engine with native platform UIs (zero WebView, zero Electron, zero HTML) across **Windows**, **Linux**, **macOS**, and **Android Tablets (`sw600dp+`)**.

---

## Quick Ways to Contribute

- **Report bugs** with reproduction steps, OS/desktop environment details, GPU/driver version, and theme ID.
- **Create or improve themes** (see [docs/THEME_SDK.md](docs/THEME_SDK.md) for custom GLSL shaders and Rust `cdylib` plugins, or `native/diyardesk-gl/` for built-in Rust + OpenGL 3.3 themes).
- **Improve translations** in `resources/i18n/` (`en`, `tr`, `zh-CN`, `zh-TW`, `de`, `fr`, `ja`, `ko`) and `linux/gnome-extension/deskland@deskland.app/po/`.
- **Fix platform issues** across Windows (`host/`), Linux (`linux/`), macOS (`macos/`), and Android (`android/`).

---

## Repository Map

| Directory | Description |
| --- | --- |
| `native/diyardesk-gl/` | Primary native Rust + OpenGL 3.3 Core / ES 3.0 wallpaper & widget renderer (`diyardesk_gl.dll` / `.so` / `.dylib`) |
| `resources/` | Theme definitions (`themes.json`, `tokens.json`), 8-language `i18n/`, `.webp` thumbnails, sprite/audio assets |
| `host/` | Windows C# / WinForms + Native OpenGL desktop host (`DesktopHost.cs`, `NativeSettingsForm.cs`, `NativeGlHost.cs`, `build.ps1`) |
| `linux/` | Python 3 + GTK3 + Native OpenGL host, KDE Plasma 6 native GL plugin, GNOME Shell extension, packaging |
| `macos/` | Pure AppKit + OpenGL 3.3 Swift macOS host application |
| `android/` | Kotlin `WallpaperService` (OpenGL ES 3.0 + MediaPlayer) for Android Tablets (`sw600dp+`) & icon layout editor |
| `tools/` | Version metadata (`version.json`), NSIS installer scripts, WinGet manifests |

---

## Local Development & Verification

### 1. Native Rust + OpenGL 3.3 Engine (`native/diyardesk-gl`)
```bash
cd native/diyardesk-gl
cargo test --lib
cargo build --release
```

### 2. Windows Host (`host/`)
```powershell
powershell -ExecutionPolicy Bypass -File host\build.ps1
# Produces host\bin\DiyarDesk.exe and bundles host\bin\diyardesk_gl.dll
```

### 3. Linux Host & Unit Tests (`linux/`)
```bash
./linux/build-native.sh
./linux/run.sh
PYTHONPATH=linux pytest -v linux/tests
```

### 4. macOS Host & Tests (`macos/`)
```bash
bash macos/build-app.sh
```

### 5. Android Tablet Build & Tests (`android/`)
```bash
bash android/build-native-gl.sh
gradle --project-dir android testDebugUnitTest assembleDebug
```

---

## Engineering & Quality Guidelines

1. **Performance First (30 FPS Integrated GPU Target):**
   - Wallpapers run continuously in the background. Cache static terrain/layers offscreen and avoid uncached per-pixel loops over large object counts.
   - Verify **icon drag response**, **settings preview**, and **fullscreen/window pause & resume** after theme edits.
2. **Localization Consistency:**
   - Keep default parameter values in `resources/themes.json` synchronized with Rust theme defaults and `resources/i18n/*.json` (all 8 languages must keep identical `ui` keys).
   - Never embed raw HTML markup inside `i18n` JSON values.
3. **Zero Telemetry & Offline Guarantee:**
   - Do not add cloud accounts, analytics, remote CDNs, external update checks, or outbound network calls in built-in themes or hosts. See [PRIVACY.md](PRIVACY.md).
4. **Do Not Commit Build Artifacts or Secrets:**
   - Keep `host/bin/`, `target/`, `__pycache__/`, `.pytest_cache/`, and local machine paths out of commits.
5. **Licensing & Brand Hygiene:**
   - All contributions are licensed under **GPL-3.0** (`LICENSE`).
   - Preserve `LICENSE`, `NOTICE`, `THIRD_PARTY_NOTICES.md`, and `TRADEMARKS.md`. Credit any third-party algorithms or libraries in `THIRD_PARTY_NOTICES.md`.

---

## Pull Request Checklist

- [ ] Code builds cleanly and relevant tests pass (`cargo test --lib`, `pytest`, `host\build.ps1`, or `gradle testDebugUnitTest`).
- [ ] Changes stay focused and avoid unrelated formatting churn.
- [ ] New user-facing strings are added to `resources/i18n/en.json` and synced across all 8 language files.
- [ ] Existing hand-crafted thumbnails in `resources/thumbs/` are left untouched unless the PR intentionally updates that theme's visuals.
- [ ] For security-sensitive bugs, do **not** open a public PR/issue first — follow [SECURITY.md](SECURITY.md).
