# DiyarDesk — Repository & Development Guide (`AGENTS.md`)

> Canonical architectural reference and contributor/agent guide for the **DiyarDesk** repository (independent GPL-3.0 fork based on Deskland Preview).
> Communicate with the repository owner in **Turkish** when working interactively on this fork.

> [!IMPORTANT]
> **%100 Yerel Rust + OpenGL 3.3 Core / ES 3.0 Mimarisi (Zorunlu Ajan Kuralı):**
> DiyarDesk tüm platformlarda gömülü tarayıcı (WebView2 / WebKitGTK / QtWebEngine / WKWebView / Android WebView) ve HTML/JS olmadan tamamen yerel **Rust + OpenGL 3.3 Core / ES 3.0 (`native/diyardesk-gl`)** motoru ve yerel platform arayüzleriyle çalışır.
>
> **Yeni bir tema eklerken izlenecek kontrol listesi:**
> - Modüler klasör yapısı oluştur: `native/diyardesk-gl/src/<tema_id>/` (`mod.rs`, `shaders.rs`, gerekirse `field.rs`, `atlas.rs`, vb.).
> - Motor bağlantıları: `native/diyardesk-gl/src/theme_registry.rs`, `lib.rs`, `state.rs`, `renderer.rs` (mevcut diğer temalara dokunmadan).
> - Platform tema kimlik listeleri: `native/diyardesk-gl/src/theme_registry.rs` (Windows `native/diyardesk-win` doğrudan bunu kullanır), `linux/deskland_linux/native_gl.py`, `macos/Sources/DiyarDeskCore/ThemeStore.swift`, `android/app/src/main/java/com/diyardesk/tablet/NativeGlBridge.kt`.
> - Ayarlar & yerelleştirme: `resources/themes.json`, `resources/i18n/*.json` (8 dilde tam anahtar eşliği) ve `resources/thumbs/<tema_id>.webp`.
> - OpenGL görsel temizlik kuralları:
>   - Hedef alfa kanalını korumak için `(gl.BlendFuncSeparate)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, GL_ZERO, GL_ONE)` kullan.
>   - Radyal glow sprite dokularını RGBA8 üret; dış 1 px kenarlık kesinlikle `alpha = 0` (`GL_CLAMP_TO_EDGE`).
>   - Önbellekleri `(w, h, icon_count)` yerine monotonik `rev: u64` sayacıyla geçersiz kıl; `resize(w, h)` yalnızca `> 0.5 px` değişimde `dirty = true` yapsın.
> - Doğrulama: `cargo test --lib` (`native/diyardesk-gl` ve `native/diyardesk-win`) + `host\build.ps1` → tek parça `host/bin/DiyarDesk.exe`.

---

## 1. Project Overview

**DiyarDesk** renders adaptive desktop wallpapers powered 100% natively by **Rust + OpenGL 3.3 Core / ES 3.0 (`native/diyardesk-gl`)** with zero WebView, zero Electron, and zero HTML/JS runtime, reacting in real time to desktop icon positions (`icons` messages with icon bounding rectangles) without cloud accounts, telemetry, purchase flows, or auto-updater endpoints.

This fork (**DiyarDesk**) builds on upstream Deskland Preview (`GPL-3.0`) using its own product identity and original icon, and includes:
1. **Shared Native Resources (`resources/`)** — Theme parameter definitions (`themes.json`, `tokens.json`), 8-language UI & theme translations (`i18n/*.json`), `.webp` thumbnails (`thumbs/*.webp`), and sprite/audio assets (`assets/*`).
2. **Native Rust OpenGL Engine (`native/diyardesk-gl/`)** — All 40 built-in themes plus custom GLSL shader (`opengl-glsl`) and Rust `cdylib` plugin (`opengl-rust`) runners, with C FFI (`diyardesk_gl.dll` / `.so` / `.dylib`) and Android JNI bindings.
3. **Linux Desktop Host (`linux/`)** — Python 3 + GTK3 host (`NativeSettingsWindow`, `NativeGlArea`, `LibMpvGlArea` / `GstVideoWidget`) with X11/Wayland layer-shell wallpaper support, KDE Plasma 6 native GL plugin + IconSpy integration, system tray, fullscreen auto-pause, native theme importer, and `.deb`/RPM/Flatpak/Arch packaging.
4. **Windows Desktop Host (`native/diyardesk-win/` & `host/` & `tools/`)** — 100% pure Rust Win32 + OpenGL 3.3 Core + `egui`/`glow` host (`daemon.rs`, `wallpaper.rs`, `icons.rs`, `tray.rs`, `ipc.rs`, `lan_sync.rs`, `bridges.rs`, `video.rs`, `ui_settings.rs`, `ui_switcher.rs`, plus pure Rust desktop shells `shells/{ambxst,ml4w,caelestia,palettes,sys}.rs`, statically linking `native/diyardesk-gl` into a single `DiyarDesk.exe` with zero `.NET Framework` and zero C#), PowerShell build script (`host/build.ps1`), and NSIS installer (`tools/build-installer.ps1`, `tools/installer.nsi`).
5. **macOS Desktop Host (`macos/`)** — Pure AppKit + OpenGL 3.3 Core (`SettingsWindowController.swift`, `NativeGlView.swift`, `NativeVideoView.swift`) Swift host & `.dmg` packager.
6. **Android Tablet Live Wallpaper (`android/`)** — Native Kotlin `WallpaperService` (`DiyarWallpaperService`, `minSdk = 29`, `requiresSmallestWidthDp = "600"`), OpenGL ES 3.0 renderer + hardware `MediaPlayer`, pure Android Views settings UI (`NativeSettingsController`), SAF theme importer, and interactive tablet icon/widget layout editor.

---

## 2. Repository Layout

| Path | Purpose |
| --- | --- |
| `native/diyardesk-gl/` | Core Rust + OpenGL 3.3 Core / ES 3.0 wallpaper engine (40 built-in themes + custom GLSL/Rust runners + JNI/C-FFI) |
| `resources/` | Shared runtime data (`themes.json`, `tokens.json`, `i18n/*.json`, `thumbs/*.webp`, `assets/*`) |
| `linux/deskland_linux/` | Modular Python + GTK3 Linux host (`app.py`, `native_settings.py`, `native_gl.py`, `wallpaper.py`, `importer.py`, `icons.py`, `pause.py`, `tray.py`, `mpv_player.py`) |
| `linux/plasma-wallpaper/org.deskland.preview/` | Native KDE Plasma 6 Rust OpenGL wallpaper plugin (`main.qml`, `NativeGlLayer.qml`) |
| `linux/kde-iconspy/org.deskland.iconspy/` | KDE Plasma companion helper for live desktop icon coordinates |
| `linux/packaging/` | Desktop file, SVG icon, `build-deb.sh`, RPM spec, Flatpak manifest, and Arch `PKGBUILD` |
| `linux/tests/` | Pytest unit test suite |
| `native/diyardesk-win/` | 100% pure Rust Windows host (`DiyarDesk.exe`): Win32 wallpaper/icons/tray, Named Pipe IPC, LAN Sync v3, SMTC/WASAPI bridges, Media Foundation/mpv video, `egui` Settings & Theme Switcher, and pure Rust desktop shells (Ambxst, ML4W + HyprGaps/BlueLight, Caelestia + BongoCat) |
| `host/` | Windows build script (`build.ps1`), app icon (`DesklandPreview.ico`), and manifest (`app.manifest`) |
| `macos/` | Pure AppKit + OpenGL 3.3 Swift macOS host & `build-app.sh` |
| `android/` | Native Android Tablet (`sw600dp+`) OpenGL ES 3.0 `WallpaperService`, `NativeSettingsController`, layout editor & JUnit tests |
| `tools/` | `version.json`, Windows NSIS installer scripts, benchmark script, WinGet manifests |

---

## 3. Themes & Resource Rules

### Built-in Themes (`resources/themes.json`)
All **40 built-in themes** listed in `resources/themes.json` have `status: "ready"` and full native Rust + OpenGL 3.3 / ES 3.0 implementations in `native/diyardesk-gl/src/`.

### Localization & Consistency
- **Supported UI languages**: **Simplified Chinese (`zh-CN`), Traditional Chinese (`zh-TW`), English (`en`), Turkish (`tr`), German (`de`), French (`fr`), Japanese (`ja`), and Korean (`ko`)**.
- Keep defaults in `resources/themes.json` synchronized with Rust theme defaults and translations across all 8 `resources/i18n/*.json` files (strict `ui` key parity is enforced by tests).
- **Thumbnails**: `resources/thumbs/` are hand-crafted `.webp` assets; never regenerate or overwrite existing thumbnails unless explicitly requested.

### Rendering & Performance Targets
- Wallpapers run continuously in the background and target **30 fps on integrated GPUs** (`15 fps` in Eco/Low mode, `0 fps` when paused).
- After editing any theme, verify: `cargo test --lib`, **icon movement response**, **settings live/static preview**, and **fullscreen/window pause & resume**.

---

## 4. Host ↔ Engine JSON Protocol

All platform hosts send uniform JSON messages to `native/diyardesk-gl` (`ddgl_post_json` / `ddgl_embedded_post_json` / `nativePostJson`):

- `{ t: 'theme', id: '<theme_id>' }` — select active built-in or custom theme
- `{ t: 'customGl', engine: 'opengl-glsl'|'opengl-rust', dir, entry, vert?, textures?, paramOrder?, colorOrder? }` — attach a custom imported shader or Rust plugin
- `{ t: 'settings', theme, params }` — apply active theme settings
- `{ t: 'reset' }` — restore defaults
- `{ t: 'icons', vis, r: [[left, top, right, bottom], ...] }` — icon bounding rects in **physical pixels**
- `{ t: 'pause', v: boolean }` / `{ t: 'lowMode', v: boolean }` — pause or eco mode

---

## 5. Custom Theme Importer

Settings UI exposes `+ Import theme…` on all platforms (HTML/Web themes are not supported):

- **Storage**: Imported themes live in `$XDG_CONFIG_HOME/deskland/themes/` on Linux (`%LOCALAPPDATA%\DesklandPreview\themes\` on Windows, `Application Support/DiyarDesk/themes` on macOS, `filesDir/custom_themes` on Android), indexed in `registry.json`.
- **Supported Formats**:
  1. **Native Theme Packages (`.zip`, `.deskland`)**: Up to **150 MB** and **2,000 files**. Validates ZIP integrity, rejects symlinks, absolute paths, and zip-slip `..` traversal. Supports OpenGL GLSL shader packages (`engine: "opengl-glsl"` + `.frag`/`.glsl`), security-approved Rust `cdylib` plugins (`engine: "opengl-rust"` on desktop), and native video archives (`engine: "native-video"`).
  2. **Fragment Shaders (`.glsl`, `.frag`)**: Run directly inside `CustomGlslRenderer` (`engine: "opengl-glsl"`).
  3. **Image Wallpapers (`.png`, `.jpg`, `.jpeg`, `.webp`, `.gif`, `.bmp`)**: Rendered natively in Rust OpenGL via a generated `wallpaper.frag` shader (`u_tex0` + `u_tex0_size`) with ambient drift, brightness, and `dimIcons` halo controls.
  4. **Video Wallpapers (`.mp4`, `.webm`, `.mkv`, `.mov`)**: Hardware-decoded native playback (`MediaPlayer` / `libmpv` / `GStreamer` / `AVQueuePlayer` / WPF `MediaElement`).

---

## 6. Linux Architecture & KDE Plasma Notes

- **Wallpaper Surface Strategy (`wallpaper.py`, `static_wallpaper.py`)**:
  - **X11**: Uses a `Gdk.WindowTypeHint.DESKTOP` GTK window hosting `NativeGlArea` (`Gtk.GLArea`) with empty input region, kept below desktop icon windows.
  - **wlroots Wayland (Sway, Hyprland, river)**: Attaches to `wlr-layer-shell` `background` layer via `gtk3-layer-shell`.
  - **KDE Plasma / GNOME Wayland**: Uses the native Plasma 6 Rust OpenGL wallpaper plugin (`org.deskland.preview` + `NativeGlLayer.qml` + `org.deskland.iconspy`), or `--static` headless EGL PNG snapshots (`NativeGlHeadless`) applied via `qdbus` / `gsettings`.
- **Installed Runtime Paths**:
  - Code & resources: `/usr/lib/deskland/linux/deskland_linux/`, `/usr/lib/deskland/resources/`, and `/usr/lib/deskland/libdiyardesk_gl.so`
  - User config, logs, audio copies, custom themes, rendered static frames: `~/.config/deskland/`

---

## 7. Build, Test & Verification Commands

### Native Rust OpenGL Engine
```bash
cargo test --manifest-path native/diyardesk-gl/Cargo.toml --lib
cargo build --release --manifest-path native/diyardesk-gl/Cargo.toml
```

### Linux Host Run & Unit Tests
```bash
./linux/build-native.sh
./linux/run.sh
PYTHONPATH=linux uv run --with pytest pytest -v linux/tests
```

### Android Tablet Build & Unit Tests
```bash
bash android/build-native-gl.sh
gradle --project-dir android testDebugUnitTest assembleDebug
```

### Windows Host & Installer (on Windows)
```powershell
cargo test --lib --manifest-path native\diyardesk-win\Cargo.toml
powershell -ExecutionPolicy Bypass -File host\build.ps1          # builds standalone Rust DiyarDesk.exe
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1  # NSIS installer -> dist/
```

---

## 8. Product Identity, Security & Licensing Guardrails

- **Product identity**: Display name is **`DiyarDesk`** (independent fork based on Deskland Preview GPL-3.0, with original logo in `linux/packaging/deskland.svg`). Internal runtime/compatibility IDs (`~/.config/deskland`, `/usr/lib/deskland`, `org.deskland.preview`, `org.deskland.iconspy`, `Software\DesklandPreview`, `host/bin/DiyarDesk.exe`) are preserved so user configs, Plasma plugins, and installed binaries remain compatible without data loss.
- **Never commit** build/binary caches or secrets: `host/bin/`, `host/lib/`, `__pycache__/`, `.pytest_cache/`, personal config/credentials, or hardcoded user-local paths in runtime code.
- **Security & Legal**: Preserve `LICENSE`, `NOTICE`, `THIRD_PARTY_NOTICES.md`, and `TRADEMARKS.md`. Obtain explicit confirmation from the project owner before modifying trademark/branding assets or publishing releases. Do not add external auth/telemetry/store/update endpoints.
