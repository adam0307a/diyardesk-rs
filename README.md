# DiyarDesk

**Adaptive desktop wallpaper engine that makes your desktop icons part of the scenery — 100% native Rust + OpenGL 3.3 Core / ES 3.0 with zero WebView, zero Electron, and zero HTML.**

[![Latest Release](https://img.shields.io/github/v/release/adam0307a/DiyarDesk?label=Release&color=1fa59a)](https://github.com/adam0307a/DiyarDesk/releases/latest)
[![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue.svg)](LICENSE)
[![Engine: Pure Rust + OpenGL 3.3](https://img.shields.io/badge/Engine-Pure%20Rust%20%2B%20OpenGL%203.3-orange.svg)](#native-rust--opengl-33-engine-zero-webview)
[![Themes: 40 Free](https://img.shields.io/badge/Built--in%20Themes-40%20Free-2ea44f.svg)](#included-themes-40-built-in)
[![Platforms](https://img.shields.io/badge/Platforms-Win%20%C2%B7%20Linux%20%C2%B7%20macOS%20%C2%B7%20Tablet-6e56cf.svg)](#quick-install--download)
[![Privacy: Zero Telemetry](https://img.shields.io/badge/Telemetry-Zero%20%C2%B7%20100%25%20Offline-1f6feb.svg)](#features)

**English** · [Türkçe](#türkçe) · [Download (v0.6.1)](https://github.com/adam0307a/DiyarDesk/releases/latest) · [Why DiyarDesk?](#why-diyardesk-comparison) · [Rust OpenGL Engine](#native-rust--opengl-33-engine-zero-webview) · [Benchmarks](docs/BENCHMARKS.md) · [Compatibility](docs/COMPATIBILITY.md) · [Threat Model](docs/THREAT_MODEL.md) · [40 Themes](#included-themes-40-built-in) · [Linux](#linux-setup) · [Windows](#windows-build) · [macOS](#macos-build) · [Android Tablets](#android-tablets-sw600dp)

<img width="2688" height="1518" alt="Gemini_Generated_Image" src="https://github.com/user-attachments/assets/4992ccb4-69ae-4f1b-867c-1c2ec46f611a" />


DiyarDesk turns the space around your desktop icons into a living interactive landscape on **Windows**, **Linux** (KDE Plasma 6, GNOME, COSMIC, X11, wlroots Wayland), **macOS**, and **Android Tablets (`sw600dp+`)**. Move, add, or remove an icon and paper-cut arches, snowdrifts, dunes, clouds, aurora glow, AI mascots, or ocean waves reshape smoothly around it — locally in real time, without cloud accounts, paywalls, or telemetry.

> **Upstream attribution:** DiyarDesk is an independent community fork based on [Deskland](https://deskland.app) (`GPL-3.0`), using its own product name (**DiyarDesk**) and original icon, with no official affiliation or endorsement from upstream Deskland. See [NOTICE](NOTICE) and [TRADEMARKS.md](TRADEMARKS.md).

## Quick Install & Download

Download prebuilt installers from **[GitHub Releases (v0.6.1)](https://github.com/adam0307a/DiyarDesk/releases/latest)**:

- **Windows (x64):** `DiyarDesk-*-win-x64-Setup.exe` *(NSIS installer; `winget` package `DiyarDesk.DiyarDesk` submitted at [`microsoft/winget-pkgs#488642`](https://github.com/microsoft/winget-pkgs/pull/488642))*, or the standalone `DiyarDesk.exe`: themes, translations and thumbnails are built in, so the single file runs from anywhere (unpacked to `%LOCALAPPDATA%\DesklandPreview\resources` on first start when no `resources/` folder sits beside it)
- **Linux:** `.deb` (Debian/Ubuntu), `.pkg.tar.zst` (Arch), or portable `.tar.gz`
- **macOS (Apple Silicon):** `.dmg` desktop app bundle
- **Android Tablets (`sw600dp+`):** `.apk` live wallpaper companion

## Why DiyarDesk? (Comparison)

| Feature | DiyarDesk (Rust OpenGL 3.3) | Wallpaper Engine | Lively Wallpaper |
| --- | --- | --- | --- |
| **Price & License** | **100% Free · GPL-3.0 Open Source** | Paid (Steam) | Free · GPL-3.0 Open Source |
| **Rendering Engine** | **100% Native Rust + OpenGL 3.3 / ES 3.0 (`0 WebView`)** | Proprietary + CEF web | WebView2 / Chromium + `mpv` |
| **Typical RAM (built-in themes)** | **~40 MB working set · ~320–390 MB private** on a 1080p Radeon iGPU, Eco Mode (`0` browser processes) ([methodology](docs/BENCHMARKS.md)) | Moderate–High (varies by scene/web) | Higher on WebView2 scenes |
| **Desktop Icon & Window Reaction** | **Yes — real-time Icon Islands & window physics** | No | No |
| **Custom Theme Import** | **Yes** (`.zip`, `.deskland`, `.glsl`/`.frag` shaders, Rust `cdylib` plugins, GLSL images, native video) | Yes (Editor / Workshop) | Yes |
| **Virtual Desktops Memory Scaling** | **Constant `O(1)`** (single engine instance) | Varies | Varies |
| **Platforms** | **Windows, Linux (KDE/GNOME/Wayland/X11), macOS, Android Tablet** | Windows, Android | Windows |
| **Account / Store / Telemetry** | **None — 100% offline** | Requires Steam | None |

## Live Demo & Gallery

![DiyarDesk Live Adaptive Demo](docs/images/demo.webp)

> **Launch Film (v0.5.3):** [Watch / Download 1080p English MP4](https://github.com/adam0307a/DiyarDesk/releases/download/v0.5.3/DiyarDesk-v0.5.3-Launch.mp4) · [Türkçe Tanıtım Videosu (1080p MP4)](https://github.com/adam0307a/DiyarDesk/releases/download/v0.5.3/DiyarDesk-v0.5.3-Launch-TR.mp4)

| Waving Turkish Flag · Cloth Physics (Rust GL) | Shore Cat · Window Gaze (Rust GL) |
| --- | --- |
| ![Waving Turkish Flag](resources/thumbs/turkish-flag.webp) | ![Shore Cat](resources/thumbs/cat-shore.webp) |

| ASCII Cat Knight · Shader (Rust GL) | Cosmic ASCII Eye · OpenGL (Rust GL) |
| --- | --- |
| ![ASCII Cat Knight](resources/thumbs/ascii-cat-knight.webp) | ![Cosmic ASCII Eye](resources/thumbs/cosmic-eye.webp) |

| DiyarDesk Impulse · Widgets (Rust GL) | Quiet Snow · Window & Icon Physics |
| --- | --- |
| ![DiyarDesk Impulse](resources/thumbs/material-impulse.webp) | ![Quiet Snow](resources/thumbs/quietsnow.webp) |

<details>
<summary><strong>More demo clips, settings UI & theme gallery</strong></summary>

<br>

[![DiyarDesk v0.5.3 Launch Video](docs/images/launch-video-tr.webp)](https://github.com/adam0307a/DiyarDesk/releases/download/v0.5.3/DiyarDesk-v0.5.3-Launch-TR.mp4)

https://github.com/user-attachments/assets/692ecb8c-af4a-4183-8e3e-d79dc563a832

https://github.com/user-attachments/assets/0be337c1-53e9-4989-a391-da87cc2528e3

https://github.com/user-attachments/assets/1b5ced02-b424-4204-97c8-ed7ba797de0c

https://github.com/user-attachments/assets/36224867-04a2-4d6a-b534-13024cdc575b

![DiyarDesk Settings & Theme Browser](docs/images/settings.webp)

| AI Mascot Lab (Rust OpenGL) | Studio Glass 3D |
| --- | --- |
| ![AI Mascot Lab](resources/thumbs/ai-mascots.webp) | ![Studio Glass](resources/thumbs/studio-glass.webp) |

| Paper Garden (Katı' Diorama) | Istanbul — Bosphorus Sunset |
| --- | --- |
| ![Paper Garden](resources/thumbs/papercut.webp) | ![Istanbul](resources/thumbs/istanbul.webp) |

| Sahara Desert | Polar Night |
| --- | --- |
| ![Sahara theme](docs/images/desert.webp) | ![Polar Night theme](docs/images/polarnight.webp) |

| Aurora Lake | Meadow & Beach |
| --- | --- |
| ![Aurora theme](docs/images/aurora.webp) | ![Meadow theme](docs/images/meadow.webp) |

![Beach theme](docs/images/beach.webp)

</details>

## Native Rust + OpenGL 3.3 Engine (Zero WebView)

DiyarDesk runs **100% natively** across every platform with zero embedded browsers (`0 WebView2`, `0 WebKitGTK`, `0 QtWebEngine`, `0 WKWebView`, `0 Android WebView`, `0 HTML/JS` runtime). All rendering is powered by **`native/diyardesk-gl`** (OpenGL 3.3 Core on desktop, OpenGL ES 3.0 on Android) paired with native platform Settings UIs:

- **Ultra-low RAM (`0` browser processes):** Eliminates Chromium/WebKit subprocess overhead completely (saving ~1.5 GB RAM on Windows compared to browser-based wallpapers). On Windows the wallpaper settles at **~40 MB working set** (Task Manager *Memory*): load-time pages are trimmed once a theme has settled and when the wallpaper pauses, and desktop shells free their thumbnail/app-icon textures a few seconds after their panels close. Most of the remaining private memory is the GPU driver's own allocation for the single OpenGL context ([details](docs/BENCHMARKS.md)).
- **Pure Native Platform UIs:** Dark/light-aware pure Rust `egui` + `glow` Settings window on Windows, native GTK3 (`NativeSettingsWindow`) on Linux, pure AppKit (`SettingsWindowController`) on macOS, and native Android Views (`NativeSettingsController`) on Android tablets — all with 8-language localization and `.webp` theme thumbnails.
- **Constant `O(1)` Virtual Desktop scaling:** A single engine instance persists across all Windows Virtual Desktops without duplicating memory or GPU textures per desktop.
- **Native Custom Themes:** Import `.glsl`/`.frag` shaders, `.zip`/`.deskland` shader or Rust `cdylib` plugin packages, image wallpapers (rendered natively in GLSL with ambient drift and icon halos), and hardware-decoded videos (`MediaPlayer` / `libmpv` / `AVQueuePlayer` / WPF `MediaElement`).

## Included Themes (40 Built-in)

All **40 built-in themes** are free, unlocked, localized in 8 languages, equipped with `.webp` thumbnails, and rendered natively in **Rust OpenGL 3.3 / ES 3.0**:

- **Interactive & Artistic Rust GL:**
  - **Waving Turkish Flag (`turkish-flag`)** — Verlet cloth simulation with golden finial, 4 sky moods (Daylight, Sunset, Starry Night, Auto), and live pointer interaction (hover wake, click ripple + gust, left-click grab & drag)
  - **Shore Cat (`cat-shore`)** — lakeside cat with window-aware gaze and gentle water ripples around icons
  - **Persephone · Silver Engraving (`persephone`)** — engraved silver-on-obsidian atmospheric scene
  - **The Eye Within Words (`eye-within-words`)** — typographic field parting smoothly around a reactive cyan eye
  - **Cosmic ASCII Eye (`cosmic-eye`)** — glowing cosmic iris rendered in layered ASCII typography
- **ASCII Shader Suite (Rust GL):**
  - **ASCII Cat Knight (`ascii-cat-knight`)**, **Clownfish & Anemone (`ascii-clownfish`)**, **Jellyfish Heart (`ascii-jellyfish`)**, **Shark Intercept (`ascii-shark`)**, **Lotus After Rain (`ascii-lotus`)**
- **Widgets & Interactive Labs:**
  - **Lull Liquid Focus · (Rust) (`lull-focus`)** — native Soft-UI focus workspace with liquid-morphing porcelain cards, timer, 3D coral metaball media player, 4·7·8 breathing dot, and icon avoidance
  - **DiyarDesk Impulse · OpenGL (Rust)** & **DiyarDesk Impulse · Widgets** — Material You frosted glass desktop widgets: 12-petal Cookie hybrid clock, wavy SMTC music player, offline `.ics` calendar, interactive tasks, `/todo` bar & notes
  - **AI Mascot Lab · OpenGL (Rust)** — futuristic night campus with 8 original autonomous AI mascots moving between labs and glowing desktop-icon workstations
  - **Studio Glass** — 3D designer workspace with 5 lighting/weather presets and draggable studio props
- **Atmospheric & Physics:**
  - **Paper Garden (`papercut`)** — default layered paper-cut diorama with Bosphorus skyline, tulips, cypresses, and paper-cut icon niches
  - **Quiet Snow (`quietsnow`)** — snow, rain droplets, autumn leaves, and sakura petals that pile on desktop icons and open window edges
  - **Istanbul — Bosphorus Sunset (`istanbul`)** — animated Bosphorus strait, silhouettes, ferries, and icon piers
  - **Solar System (`solar-system`)** — interactive black hole / star system with orbital icon physics
  - **Liquid Glass (`liquidglass`)**, **Thinking Orbs (`thinking-orbs`)**
- **3D & Design Aesthetics:**
  - **Software World (`software-world`)**, **VoxelCraft (`voxelcraft`)**, **Neumorph (`neumorph`)**, **Claymorph (`claymorph`)**, **Neobrutalism (`neobrutalism`)**
- **Nature & Classic Worlds:**
  - **Sahara (`desert`)**, **Polar Night (`polarnight`)**, **Aurora (`aurora`)**, **Winter (`winter`)**, **Zen Archipelago (`zen-archipelago`)**, **Meadow (`meadow`)**, **Beach (`flat`)**, **Glade (`glade`)**, **Rosebrook (`rosebrook`)**, **Rift (`rift`)**, **Strike (`strike`)**, **Pocket (`pocket`)**, **Roach (`roach`)**

## Features

- **Adaptive icon & window reaction:** tracks live desktop icon positions (Windows Shell, KDE Plasma `IconSpy`, GVfs/Xfce) and open window bounds in real time, with **Smart Icon Islands** clustering and icon layout snapshot save/restore on Windows.
- **100% native Rust + OpenGL 3.3 / ES 3.0 engine:** GPU rendering for all 40 built-in themes + native platform Settings UIs with zero WebView/browser dependencies across Windows, Linux, macOS, and Android.
- **Caelestia Shell for Windows (`native/diyardesk-win/src/shells/caelestia.rs`):** optional Linux-inspired Material 3 desktop shell (inspired by **Caelestia Dots / Hyprland Quickshell**) with 8 palettes + wallpaper accent sync, direct COM virtual desktop switching (`Alt+1..5` + configurable hotkeys) with 2-plane GPU workspace transitions (`Slide`, `Vertical`, `Zoom`, `Fade`), live open-apps dock (`Min`/`Max`/`Close`), solo `Win`-key App Launcher (`Apps`/`>wall`/`>scheme`/`>cmd`/math), Dashboard, **Hyprland Mode** (configurable outer/inner window gaps & master-stack Auto-Tile), Utilities drawer with crash-safe Windows Taskbar hiding, a wallpaper pause button, and Session overlay.
- **ML4W Shell for Windows (`native/diyardesk-win/src/shells/ml4w.rs`):** optional floating glass desktop shell inspired by Stephan Raabe's [`mylinuxforwork/dotfiles`](https://github.com/mylinuxforwork/dotfiles), featuring a smart-sizing floating top bar & smart auto-hiding bottom dock, left wallpaper sidebar, right Control Center with audio/brightness/blue-light/theme controls, Walker-style launcher, **Hyprland Mode** (configurable outer/inner gaps & master-stack Auto-Tile), 2-plane GPU workspace transitions, and crash-safe Windows Taskbar hiding.
- **Ambxst Shell for Windows (`native/diyardesk-win/src/shells/ambxst.rs`):** optional notch-style top bar with color presets, OLED black / light mode, app launcher (`Alt` / `Alt+Space` / `Ctrl+Alt+Space`), workspace hotkeys with transitions, Hyprland-style window gaps & auto-tile, blue light filter, game mode, and crash-safe Windows Taskbar hiding.
- **`swww`-style GPU Transitions & Floating Glass Theme Switcher:** 8 OpenGL shader transitions (`Grow`, `Wipe`, `Wave`, `Outer`, `Center`, `Fade`, `Random`, `None`) with zero idle VRAM overhead, 5-card glass coverflow (`Ctrl+Alt+T`), and Quick-Step OSD (`Ctrl+Alt+Left/Right`).
- **Multi-monitor & Virtual Desktops:** Primary, Independent, Span, and Duplicate modes, plus persistent `O(1)` memory across Windows Virtual Desktops.
- **Smart power & Eco Mode:** 15 FPS Eco Mode, automatic pause on maximized/fullscreen windows, games, meetings, lock screen, RDP, and Battery Saver (with optional *Disable auto-pause*), plus a manual **Pause / Resume** button in Settings and the global **`Ctrl+Alt+P`** hotkey (with on-screen confirmation).
- **Offline atmosphere & automation:** **Solar Sync** (dawn/day/dusk/night cycle), **Seasonal Atmosphere** auto-mode, **Window-Aware** mode, **Universal Audio Beat** reactivity, **Local Playlist** rotation, and optional **mpv** hardware video backend.
- **Custom theme importer:** drag & drop `.zip` / `.deskland` packs, standalone `.glsl` / `.frag` shaders, Rust `cdylib` plugins, images (GLSL-rendered), or looping hardware-decoded videos directly into Settings (`+ Import theme…`).
- **Cloudless LAN Sync:** pair desktop and Android tablets over local Wi-Fi using a 128-bit pairing secret + HMAC-SHA256 challenge-response (v3) to sync active theme and parameters bidirectionally with zero cloud servers.
- **Local CLI / IPC automation:** control DiyarDesk via `DiyarDesk.exe --ctl <status|setwp|setprop|lowmode|pause|play|toggle|random|solar|playlist|reload|exit>`.
- **8 UI languages:** English (`en`), Türkçe (`tr`), 简体中文 (`zh-CN`), 繁體中文 (`zh-TW`), Deutsch (`de`), Français (`fr`), 日本語 (`ja`), and 한국어 (`ko`).
- **100% offline & private:** no accounts, telemetry, store APIs, or auto-updater endpoints; privacy-safe snapshot/video sharing replaces real desktop icons with sample placeholders.

## Architecture, Security & Benchmarks

- **[Threat Model (`docs/THREAT_MODEL.md`)](docs/THREAT_MODEL.md):** trust boundaries, capability-gated host bridges, archive validation, fail-closed Named Pipe SID ACLs, and LAN Sync v3 HMAC-SHA256 authentication.
- **[Benchmarks & Profiling (`docs/BENCHMARKS.md`)](docs/BENCHMARKS.md):** reproducible Windows measurement script ([`tools/benchmark-windows.ps1`](tools/benchmark-windows.ps1)), process-tree methodology, and 4K/multi-monitor memory notes.
- **[Compatibility Matrix (`docs/COMPATIBILITY.md`)](docs/COMPATIBILITY.md):** OS/desktop support, OpenGL 3.3 / GLES 3.0 requirements, frame pacing profiles, and known platform notes.

## Linux Setup

Prebuilt packages (`.deb`, Arch `.pkg.tar.zst`, `.rpm`, portable `.tar.gz`) are published on [GitHub Releases](https://github.com/adam0307a/DiyarDesk/releases/latest).

### Requirements (from source)

- Rust toolchain (`cargo`) for building `native/diyardesk-gl` (`libdiyardesk_gl.so`), plus `libglvnd` / OpenGL 3.3 drivers.
- Python `>= 3.10`, `python3-gi`, `python3-gi-cairo`, GTK 3 (`gir1.2-gtk-3.0`), AppIndicator3 (`gir1.2-ayatanaappindicator3-0.1`).
- Optional: `gir1.2-gtklayershell-0.1` (Sway/Hyprland), `xdotool` (X11 fullscreen detection), `mpv` / `gstreamer` (native video wallpapers), KDE Plasma 6 native OpenGL / IconSpy plugins (`linux/plasma-wallpaper/`, `linux/kde-iconspy/`).

### Run & test from source

```bash
# Build native Rust + OpenGL 3.3 engine
./linux/build-native.sh

# Launch DiyarDesk
./linux/run.sh

# Run Python unit tests
PYTHONPATH=linux uv run --with pytest pytest -v linux/tests
```

User settings, imported themes, custom audio files, and logs are stored in `~/.config/deskland/`.

## Windows Build

Prebuilt x64 NSIS installers (`DiyarDesk-*-win-x64-Setup.exe`) are published on [GitHub Releases](https://github.com/adam0307a/DiyarDesk/releases/latest). To build both the C# host and Rust OpenGL engine locally in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File host\build.ps1
host\bin\DiyarDesk.exe
```

To build the NSIS installer (`dist/`):

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1
```

To run the Rust OpenGL GPU/unit test suite:

```powershell
cargo test --manifest-path native\diyardesk-gl\Cargo.toml --lib
```

## macOS Build

Prebuilt Apple Silicon `.dmg` packages are published on [GitHub Releases](https://github.com/adam0307a/DiyarDesk/releases/latest). To test and package locally on macOS:

```bash
bash macos/build-app.sh
```

## Android Tablets (`sw600dp+`)

DiyarDesk includes a native **Android Tablet** live wallpaper companion (`android/`, targeting `requiresSmallestWidthDp="600"` and Android 10+ / API 29+):

- **Designed for tablets only:** declares `<supports-screens android:requiresSmallestWidthDp="600" ... />` and `<uses-feature android:glEsVersion="0x00030000" android:required="true" />` so tablet widescreens match DiyarDesk's desktop proportions and pause OpenGL ES 3.0 rendering automatically whenever the home screen is not visible.
- **Interactive Icon & Widget Layout Editor:** position where your launcher icons and widgets sit (`4×5`, `5×6 Tablet`, drag-and-drop icons & widgets) so every adaptive scene wraps cleanly around your launcher grid.
- **Native Android Settings & custom theme import:** pure Android Views UI (`NativeSettingsController`) with zero WebView, Document Picker import (`.zip`, `.deskland`, `.glsl`/`.frag`, images, hardware-decoded videos), and `.deskland-preset` export/import.
- **Build & test from source:** `gradle --project-dir android testDebugUnitTest assembleDebug` (also built automatically in GitHub Actions `.github/workflows/build-android.yml`).

## Project Layout

| Path | Contents |
| --- | --- |
| `native/diyardesk-gl/` | Primary native Rust + OpenGL 3.3 Core / ES 3.0 wallpaper engine (`diyardesk_gl.dll` / `libdiyardesk_gl.so` / `.dylib`) for all 40 built-in themes + custom GLSL & Rust `cdylib` plugins |
| `native/diyardesk-win/` | Pure Rust Windows host (`DiyarDesk.exe`): Win32 wallpaper, icons & tray, Named Pipe IPC, LAN Sync v3, SMTC/WASAPI bridges, video, `egui` Settings & Theme Switcher, and the Ambxst / ML4W / Caelestia desktop shells (`src/shells/`) |
| `host/` | Windows build script (`build.ps1`), app icon and manifest; `host/bin/DiyarDesk.exe` is the build output |
| `linux/deskland_linux/` | Modular Python + GTK3 Linux host, native settings UI, tray, fullscreen pause, icon readers, custom theme importer |
| `linux/plasma-wallpaper/` | KDE Plasma 6 native Rust OpenGL wallpaper plugin |
| `linux/kde-iconspy/` | KDE Plasma companion helper for live desktop icon coordinates |
| `linux/packaging/` | Desktop entry, original DiyarDesk SVG icon, `.deb`, RPM, Flatpak, and Arch `PKGBUILD` scripts |
| `macos/` | Pure AppKit + OpenGL 3.3 Swift macOS desktop wallpaper host & `.dmg` packaging script |
| `android/` | Native Android Tablet (`sw600dp+`) Kotlin `WallpaperService` (OpenGL ES 3.0 + MediaPlayer), icon/widget layout editor & native Settings UI |
| `resources/` | Theme metadata (`themes.json`, `tokens.json`), 8-language `i18n/` JSONs, `.webp` thumbnails & sprite/audio assets |
| `tools/` | Version metadata (`version.json`) and Windows NSIS installer scripts |

## Contributors

Thank you to everyone who has helped build and improve DiyarDesk:

- **[@adam0307a](https://github.com/adam0307a)** — Creator & maintainer of DiyarDesk (Windows, Linux, macOS, Android Tablet, Rust OpenGL engine & original themes)
- **[@EvernightFedora](https://github.com/EvernightFedora)** — Multilingual localization (`zh-TW`, `de`, `fr`, `ja`, `ko`), GNOME/KDE desktop translations, and Fedora/RHEL RPM packaging ([#3](https://github.com/adam0307a/DiyarDesk/pull/3), [#4](https://github.com/adam0307a/DiyarDesk/pull/4))
- **[@BLEZZ0102](https://github.com/BLEZZ0102)** & **[@qwen-intl](https://github.com/qwen-intl)** — Upstream Deskland foundation contributors
- **Antigravity** *(Google DeepMind AI coding assistant)* — Collaborative engine & theme development (**Rust OpenGL 3.3 Core** theme ports, zero-WebView2 native Settings UI, **Studio Glass** 3D Three.js + WebGL2, shaders, localization & release engineering)

## Credits and License

- **Native Rust + OpenGL 3.3 Core Porting & Verification:** Theme ports in `native/diyardesk-gl/` follow the ground-truth recording, FNV-1a source fingerprinting, and differential verification workflow inspired by **[@erkamyaman](https://github.com/erkamyaman)**'s [rust-anything](https://github.com/erkamyaman/rust-anything).
- **Desktop Shell Design Inspirations:** DiyarDesk's Windows desktop shell overlays take visual and workflow inspiration from **Caelestia Shell / Caelestia Dots** (Hyprland + Quickshell) for the Caelestia shell and **ML4W** ([`mylinuxforwork/dotfiles`](https://github.com/mylinuxforwork/dotfiles) by Stephan Raabe) for the ML4W shell (`native/diyardesk-win/src/shells/`). Both are independent original pure Rust GPL-3.0 implementations with no official affiliation or endorsement (see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).

Source code and included theme assets are licensed under [GPL-3.0](LICENSE). Third-party dependencies retain their own licenses; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), [NOTICE](NOTICE), and [TRADEMARKS.md](TRADEMARKS.md).

## Support

If you enjoy DiyarDesk, starring the repository helps more people discover it — and if you'd like to support its development further:

<a href="https://www.buymeacoffee.com/adam0307a" target="_blank"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" height="45"></a>

---

## Türkçe

[English](#diyardesk) · **Türkçe** · [Sürümleri İndir (v0.6.1)](https://github.com/adam0307a/DiyarDesk/releases/latest)

**Masaüstü simgelerinizi manzaranın bir parçasına dönüştüren uyarlanabilir duvar kağıdı — WebView, Electron ve HTML olmadan %100 yerel Rust + OpenGL 3.3 Core / ES 3.0 motoruyla.**

**DiyarDesk**; **Windows**, **Linux** (KDE Plasma 6, GNOME, COSMIC, X11, wlroots Wayland), **macOS** ve **Android Tabletler (`sw600dp+`)** üzerinde masaüstü simgelerinize ve açık pencerelerinize gerçek zamanlı tepki veren canlı duvar kağıtları sunar. Bir simgeyi taşıdığınızda, eklediğinizde veya sildiğinizde katı' kağıt kemerler, kar yığınları, kum tepeleri, bulutlar, aurora yansımaları, yapay zekâ maskotları ya da sahil dalgaları simgelerin etrafında pürüzsüzce şekillenir. Tamamen ücretsizdir (GPL-3.0) ve yerel çalışır; bulut hesabı, mağaza veya telemetri içermez.

> **1080p Tanıtım Videosu (v0.5.3):** [Türkçe Tanıtım Videosunu İzle / İndir (MP4)](https://github.com/adam0307a/DiyarDesk/releases/download/v0.5.3/DiyarDesk-v0.5.3-Launch-TR.mp4) · [English Launch Video (MP4)](https://github.com/adam0307a/DiyarDesk/releases/download/v0.5.3/DiyarDesk-v0.5.3-Launch.mp4)

> **Yukarı akış atfı:** DiyarDesk, [Deskland](https://deskland.app) (`GPL-3.0`) temel alınarak geliştirilen bağımsız bir topluluk çatalıdır; kendi adını (**DiyarDesk**) ve özgün logosunu kullanır, resmi Deskland sürümü veya onaylı ürünü değildir. Ayrıntılar için [NOTICE](NOTICE) ve [TRADEMARKS.md](TRADEMARKS.md) dosyalarına bakın.

### Neden DiyarDesk? (Karşılaştırma)

| Özellik | DiyarDesk (Rust OpenGL 3.3) | Wallpaper Engine | Lively Wallpaper |
| --- | --- | --- | --- |
| **Fiyat ve Lisans** | **%100 Ücretsiz · GPL-3.0 Açık Kaynak** | Ücretli (Steam) | Ücretsiz · GPL-3.0 Açık Kaynak |
| **Çizim Motoru** | **%100 Yerel Rust + OpenGL 3.3 / ES 3.0 (`0 WebView`)** | Kapalı kaynak + CEF web | WebView2 / Chromium + `mpv` |
| **Tipik RAM (yerleşik temalar)** | **~40 MB çalışma kümesi · ~320–390 MB özel bellek**; 1080p Radeon tümleşik GPU, Eco Mod (`0` tarayıcı süreci) ([metodoloji](docs/BENCHMARKS.md)) | Orta–Yüksek (sahneye göre) | WebView2 sahnelerinde daha yüksek |
| **Canlı Masaüstü İkon ve Pencere Tepkisi** | **Evet — gerçek zamanlı İkon Adaları ve pencere fiziği** | Yok | Yok |
| **Özel Tema İçe Aktarma** | **Evet** (`.zip`, `.deskland`, `.glsl`/`.frag` shader, Rust `cdylib` eklenti, GLSL görsel, yerel video) | Evet (Düzenleyici / Atölye) | Evet |
| **Sanal Masaüstlerinde Bellek Ölçeklemesi** | **Sabit `O(1)`** (tek motor örneği) | Değişken | Değişken |
| **Platformlar** | **Windows, Linux (KDE/GNOME/Wayland/X11), macOS, Android Tablet** | Windows, Android | Windows |
| **Hesap / Mağaza / Telemetri** | **Yok — %100 çevrimdışı** | Steam gerekli | Yok |

### %100 Yerel Rust + OpenGL 3.3 Motoru (0 WebView)

DiyarDesk, tüm platformlarda gömülü tarayıcı (WebView2 / WebKitGTK / QtWebEngine / WKWebView / Android WebView) ve HTML/JS olmadan tamamen yerel **Rust + OpenGL 3.3 Core / ES 3.0** (`native/diyardesk-gl`) motoruyla çalışır:

- **Sıfır tarayıcı süreci, ultra düşük RAM:** Gömülü tarayıcı süreçleri tamamen kaldırılmıştır; Windows'ta WebView2 tabanlı duvar kağıtlarına kıyasla ~1,5 GB'a kadar daha az bellek tüketir. Windows'ta duvar kağıdı **~40 MB çalışma kümesinde** (Görev Yöneticisi *Bellek* sütunu) sabitlenir: tema yerleşince ve duvar kağıdı duraklayınca açılış sayfaları kırpılır, masaüstü kabukları da paneller kapandıktan birkaç saniye sonra küçük resim ve uygulama ikonu dokularını boşaltır. Kalan özel belleğin çoğu, tek OpenGL bağlamı için GPU sürücüsünün ayırdığı bellektir ([ayrıntılar](docs/BENCHMARKS.md)).
- **Tamamen Yerel Platform Arayüzleri:** Windows'ta saf Rust `egui` + `glow` Ayarlar penceresi, Linux'ta yerel GTK3, macOS'ta saf AppKit ve Android'de yerel Android Views; 8 dil desteği ve `.webp` küçük resim kartlarıyla.
- **Sanal Masaüstlerinde sabit `O(1)` RAM:** Windows Sanal Masaüstleri arasında tek motor örneği korunur; masaüstü sayısı arttıkça RAM tüketimi artmaz.
- **Yerel Özel Tema Desteği:** `.glsl`/`.frag` shader'lar, `.zip`/`.deskland` shader veya Rust `cdylib` eklenti paketleri, GLSL ile işlenen görsel duvar kağıtları ve donanım hızlandırmalı videolar.

### 40 Dahili Tema ve Öne Çıkan Özellikler

- **Windows için Caelestia Shell (`native/diyardesk-win/src/shells/caelestia.rs`) ve `swww` GPU Geçişleri:** **Caelestia Dots / Hyprland Quickshell**'den esinlenen Material 3 sol çubuk, 8 renk paleti, doğrudan COM sanal masaüstü geçişi (`Alt+1..5`) ile 2 düzlemli GPU workspace animasyonları (`Slide`, `Vertical`, `Zoom`, `Fade`), canlı açık uygulamalar rıhtımı (`Min`/`Max`/`Kapat`), `Win` tuşlu Uygulama Başlatıcısı, Pano/Araçlar çekmecesi (çökme korumalı Windows Görev Çubuğu gizleme ve **Hyprland Mode** dış/iç pencere boşluğu + Auto-Tile), duvar kağıdı duraklatma düğmesi, Oturum menüsü, `swww` tarzı 8 GPU duvar kağıdı geçişi ve **Kayan Cam Tema Değiştirici (`Ctrl+Alt+T` / `Ctrl+Alt+Sol/Sağ`)**.
- **Windows için ML4W Shell (`native/diyardesk-win/src/shells/ml4w.rs`):** Stephan Raabe'nin [`mylinuxforwork/dotfiles`](https://github.com/mylinuxforwork/dotfiles) tasarımından esinlenen kayan cam üst bar, akıllı gizlenen alt dock, sol duvar kağıdı kenar çubuğu, sağ Kontrol Merkezi (ses, parlaklık, mavi ışık filtresi, tema seçici), Walker tarzı başlatıcı, **Hyprland Mode** (ayarlanabilir dış/iç boşluk + otomatik Master-Stack döşeme), GPU workspace geçişleri ve çökme korumalı görev çubuğu gizleme.
- **Windows için Ambxst Shell (`native/diyardesk-win/src/shells/ambxst.rs`):** renk ön ayarlı çentik tarzı üst bar, OLED siyah / açık mod, uygulama başlatıcı (`Alt` / `Alt+Space` / `Ctrl+Alt+Space`), geçiş animasyonlu çalışma alanı kısayolları, Hyprland tarzı pencere boşlukları ve otomatik döşeme, mavi ışık filtresi, oyun modu ve çökme korumalı görev çubuğu gizleme.
- **39 eksiksiz dahili tema (tamamı ücretsiz, 8 dilde, `.webp` küçük resimli ve Rust OpenGL 3.3 destekli):**
  - **Yeni Etkileşimli ve Sanatsal Rust GL Temaları:** **Lull Sıvı Odak (`lull-focus`)** (porselen damladan bölünen Soft-UI odak çalışma alanı), **Dalgalanan Türk Bayrağı (`turkish-flag`)** (Verlet kumaş fiziği + fare sürükleme/tıklama/rüzgâr etkileşimi + 4 gökyüzü modu), **Kıyı Kedisi (`cat-shore`)** (pencere farkındalıklı bakış), **Persephone · Gümüş Gravür (`persephone`)**, **Kelimelerin İçindeki Göz (`eye-within-words`)**, **Kozmik ASCII Göz (`cosmic-eye`)**
  - **ASCII Shader Serisi (Rust GL):** **Şövalye Kedi (`ascii-cat-knight`)**, **Palyaço Balığı ve Anemon (`ascii-clownfish`)**, **Denizanası Kalbi (`ascii-jellyfish`)**, **Köpekbalığı Takibi (`ascii-shark`)**, **Yağmur Sonrası Nilüfer (`ascii-lotus`)**
  - **Widget'lar, Fizik ve Klasik Dünyalar:** **DiyarDesk Impulse (OpenGL & Widget'lar)** (Material You saat, dalgalı SMTC müzik oynatıcı, çevrimdışı `.ics` takvim, görevler, notlar), **AI Mascot Lab (OpenGL)**, **Studio Glass 3B**, **Kâğıt Bahçe (`papercut`)**, **Sessiz Kar (`quietsnow`)**, **İstanbul — Boğaz Gün Batımı**, **Güneş Sistemi (`solar-system`)**, **Liquid Glass**, **Thinking Orbs**, **Software World**, **VoxelCraft**, **Neumorph**, **Claymorph**, **Neobrutalism**, **Sahra**, **Kutup Gecesi**, **Aurora**, **Kış**, **Zen Takımadası**, **Çayır**, **Sahil**, **Orman Açıklığı**, **Gül Deresi**, **Yarık**, **Yıldırım**, **Cep Dünyası** ve **Böcek**.
- **Çoklu monitör ve güç yönetimi:** Ana ekran / Bağımsız / Genişletilmiş / Aynala kipleri; **Eco Mod (15 FPS)**; tam ekran, oyun, toplantı, ekran kilidi ve pil tasarrufunda otomatik duraklatma (isteğe bağlı kapatılabilir); ayrıca Ayarlar'da elle **Duraklat / Devam** düğmesi ve ekranda onay gösteren genel **`Ctrl+Alt+P`** kısayolu.
- **Çevrimdışı otomasyon:** **Güneş Döngüsü (Solar Sync)**, **Mevsimsel Atmosfer**, **Pencere Duyarlı** fizik, **Evrensel Ses Ritmi**, **Otomatik Tema Döngüsü (Playlist)**, **mpv** donanım hızlandırmalı video desteği, 128-bit eşleştirme gizli anahtarı + HMAC-SHA256 challenge-response (v3) ile bulutsuz çift yönlü **Yerel Wi-Fi (LAN) Eşleştirme** ve yerel **CLI/IPC** kontrolü (`DiyarDesk.exe --ctl ...`).
- **Özel tema içe aktarma:** `.zip` / `.deskland` paketleri, `.glsl` / `.frag` shader, Rust `cdylib` eklentileri, GLSL görsel ve donanım video duvar kağıtları.
- **8 arayüz dili:** Türkçe, İngilizce, Basitleştirilmiş Çince, Geleneksel Çince, Almanca, Fransızca, Japonca ve Korece.
- **Mimari, Güvenlik ve Ölçüm Belgeleri:** [Tehdit Modeli](docs/THREAT_MODEL.md) · [Benchmark Metodolojisi](docs/BENCHMARKS.md) · [Uyumluluk Matrisi](docs/COMPATIBILITY.md)

### İndirme ve Kaynaktan Kurulum

Hazır paketleri (Windows `.exe` kurucusu, Linux `.deb` / Arch `.pkg.tar.zst` / `.rpm` / `.tar.gz`, macOS `.dmg` ve Android Tablet `.apk`) [Releases](https://github.com/adam0307a/DiyarDesk/releases/latest) sayfasından indirebilirsiniz *(Windows `winget` paketi `DiyarDesk.DiyarDesk` için [`microsoft/winget-pkgs#488642`](https://github.com/microsoft/winget-pkgs/pull/488642) başvurusu yapılmıştır)*. Windows'ta tek başına `DiyarDesk.exe` de çalışır: temalar, çeviriler ve küçük resimler exe'nin içindedir; yanında `resources/` klasörü yoksa ilk açılışta `%LOCALAPPDATA%\DesklandPreview\resources` altına açılır.

```bash
# Yerel Rust OpenGL motorunu derle ve Linux uygulamasını başlat
./linux/build-native.sh
./linux/run.sh

# Python birim testlerini çalıştır
PYTHONPATH=linux uv run --with pytest pytest -v linux/tests
```

Kullanıcı ayarları, içe aktarılan temalar, özel ses dosyaları ve günlükler Linux'ta `~/.config/deskland/` dizininde saklanır.

### Windows Derleme (PowerShell)

```powershell
powershell -ExecutionPolicy Bypass -File host\build.ps1
host\bin\DiyarDesk.exe
```

NSIS kurulum paketi üretmek için:

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1
```

### Android Tablet Desteği (`sw600dp+`)

- Yalnızca **tablet ekranları (`requiresSmallestWidthDp="600"`, Android 10+ / API 29+)** için tasarlanmıştır; ana ekran görünür olmadığında çizim otomatik olarak duraklatılarak pil korunur.
- **İkon / Widget Düzenleyici:** Android başlatıcınızdaki simge ve widget konumlarını sürükleyip yerleştirerek tüm uyarlanabilir sahnelerin ikonlarınızın etrafında şekillenmesini sağlayabilirsiniz.
- **Yerel Android Ayarları ve Tema İçe Aktarma:** Saf Android Views ayar ekranı (`NativeSettingsController`), `.zip`/`.deskland`/`.glsl`/`.frag`/görsel/video içe aktarma ve `.deskland-preset` paylaşımı tabletlerde WebView olmadan doğrudan çalışır.

### Katkıda Bulunanlar

DiyarDesk'in geliştirilmesine ve çevirilerine katkı sunan herkese teşekkürler:

- **[@adam0307a](https://github.com/adam0307a)** — DiyarDesk kurucusu ve ana geliştiricisi (Windows, Linux, macOS, Android Tablet, Rust OpenGL motoru ve özgün temalar)
- **[@EvernightFedora](https://github.com/EvernightFedora)** — Çoklu dil desteği (`zh-TW`, `de`, `fr`, `ja`, `ko`), GNOME/KDE masaüstü çevirileri ve Fedora/RHEL RPM paketlemesi ([#3](https://github.com/adam0307a/DiyarDesk/pull/3), [#4](https://github.com/adam0307a/DiyarDesk/pull/4))
- **[@BLEZZ0102](https://github.com/BLEZZ0102)** & **[@qwen-intl](https://github.com/qwen-intl)** — Yukarı akış Deskland temel katkıda bulunanları
- **Antigravity** *(Google DeepMind yapay zeka kodlama asistanı)* — Ortak motor ve tema geliştirme (**Rust OpenGL 3.3 Core** portları, WebView2'siz yerel ayar arayüzü, **Studio Glass** 3B Three.js + WebGL2, shader, yerelleştirme ve sürüm desteği)

### Lisans ve Atıflar

- **Yerel Rust + OpenGL 3.3 Core Geçişi ve Doğrulama:** `native/diyardesk-gl/` altındaki 1:1 Rust + OpenGL 3.3 Core duvar kâğıdı motoru portları; **[@erkamyaman](https://github.com/erkamyaman)** tarafından geliştirilen [rust-anything](https://github.com/erkamyaman/rust-anything) projesinin temel referans kaydı (`cases.jsonl`), FNV-1a kaynak parmak izi ve diferansiyel doğrulama yaklaşımından esinlenilerek doğrulanmaktadır.
- **Masaüstü Kabuğu Tasarım Esinlenmeleri:** DiyarDesk'in Windows masaüstü kabuğu katmanları (`native/diyardesk-win/src/shells/`) Caelestia kabuğu için **Caelestia Shell / Caelestia Dots** (Hyprland + Quickshell), ML4W kabuğu için **ML4W** (Stephan Raabe — [`mylinuxforwork/dotfiles`](https://github.com/mylinuxforwork/dotfiles)) tasarım ve iş akışlarından esinlenmiştir. Her ikisi de resmi bir bağlılık veya onay olmaksızın DiyarDesk için sıfırdan yazılmış bağımsız saf Rust GPL-3.0 uygulamalarıdır (ayrıntılar: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).

Kaynak kodu ve dahil edilen tema varlıkları [GPL-3.0](LICENSE) lisansı altındadır. Üçüncü taraf bileşenler için [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), marka kullanımı için [TRADEMARKS.md](TRADEMARKS.md) dosyalarına bakın.

### Destek

DiyarDesk'i beğendiyseniz repoya yıldız vererek daha fazla kişiye ulaşmasına yardımcı olabilir ve geliştirilmesine destek olabilirsiniz:

<a href="https://www.buymeacoffee.com/adam0307a" target="_blank"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" height="45"></a>
