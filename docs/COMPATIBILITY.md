# Platform & GPU Compatibility Matrix

This matrix summarizes supported operating systems, native renderer backends, desktop integrations, and known platform constraints across DiyarDesk. All platforms run 100% natively with zero WebView, Electron, or HTML runtimes.

---

## 1. Platform Feature Matrix

| Platform / Desktop | Native Renderer | Native Settings UI | Live Icon Tracking | Window-Aware Physics | Multi-Monitor | Virtual Desktops | LAN Sync v3 | Custom Themes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Windows 11 (23H2 / 24H2)** | Rust + OpenGL 3.3 (`WGL`) + WPF/`mpv` video | WinForms (`NativeSettingsForm`) | Yes (`Shell ListView`) | Yes | Yes (Primary / Independent / Span / Duplicate) | Yes (`O(1)` single engine + COM switcher) | Yes (Server) | GLSL, Rust `cdylib`, Image, Video |
| **Windows 10 (x64)** | Rust + OpenGL 3.3 (`WGL`) + WPF/`mpv` video | WinForms (`NativeSettingsForm`) | Yes (`Shell ListView`) | Yes | Yes | Yes | Yes (Server) | GLSL, Rust `cdylib`, Image, Video |
| **Linux — KDE Plasma 6** | Rust + OpenGL 3.3 (`NativeGlLayer.qml` / `Gtk.GLArea`) | GTK3 (`NativeSettingsWindow`) | Yes (`kde-iconspy` + Plasma config) | Limited (`X11`/compositor) | Yes | Yes | Yes (Server) | GLSL, Rust `cdylib`, Image, Video |
| **Linux — GNOME (Wayland / X11)** | Rust + OpenGL 3.3 (`Gtk.GLArea` / headless EGL `--static`) | GTK3 (`NativeSettingsWindow`) | Yes (`GVfs` / GNOME ext.) | Limited | Yes | Yes | Yes (Server) | GLSL, Rust `cdylib`, Image, Video |
| **Linux — wlroots (Sway / Hyprland / river)** | Rust + OpenGL 3.3 (`gtk3-layer-shell` + `Gtk.GLArea`) | GTK3 (`NativeSettingsWindow`) | Virtual Icons / Grid | Yes (`swaymsg` / Hyprland IPC) | Yes | Yes | Yes (Server) | GLSL, Rust `cdylib`, Image, Video |
| **Linux — X11 (XFCE / Cinnamon / i3)** | Rust + OpenGL 3.3 (`X11 DESKTOP` + `Gtk.GLArea`) | GTK3 (`NativeSettingsWindow`) | Yes (`Xfce RC` / `GVfs`) | Yes (`xdotool` / `xprop`) | Yes | Yes | Yes (Server) | GLSL, Rust `cdylib`, Image, Video |
| **macOS (Apple Silicon / Intel)** | Rust + OpenGL 3.3 (`NSOpenGLView`) + `AVQueuePlayer` | Pure AppKit (`SettingsWindowController`) | macOS Desktop adapter | Limited | Yes | Yes | — | GLSL, Image, Video |
| **Android Tablets (`sw600dp+`, API 29+)** | Rust + OpenGL ES 3.0 (`EGL 1.4`) + `MediaPlayer` | Pure Android Views (`NativeSettingsController`) | Yes (Interactive Icon/Widget Editor) | — | Single tablet screen | — | Yes (Client) | GLSL, Image, Video |

---

## 2. Graphics API & Runtime Requirements

- **Desktop Native Renderer (`native/diyardesk-gl`):** Requires **OpenGL 3.3 Core** compatible drivers (Intel HD/UHD/Iris, AMD Radeon, NVIDIA GeForce/RTX, Apple OpenGL 3.3/4.1 Core).
- **Android Tablet Native Renderer:** Requires **OpenGL ES 3.0** (`minSdk = 29`, `requiresSmallestWidthDp = "600"`).
- **Headless CI Environment:** Unit tests run with `DDGL_NO_GPU=1` when no WGL/EGL windowing driver is present; local developer runs without `DDGL_NO_GPU` execute the full GPU shader compilation and PNG render tests.

---

## 3. Frame Pacing & Power Modes

Native Rust OpenGL loop (`native/diyardesk-gl/src/lib.rs`) uses deadline-based frame pacing:

| State / Profile | Target Frame Interval | Approx. FPS | Trigger |
| --- | --- | --- | --- |
| **Transition Burst** | `16 ms` | `~60 FPS` | During `swww`-style shader theme transitions |
| **Balanced (Default)** | `33 ms` | `~30 FPS` | Normal active desktop rendering |
| **Eco / Low Mode** | `66 ms` | `~15 FPS` | Tray **Low Mode**, Battery Saver, or `--ctl lowmode on` |
| **Paused / Idle** | `120 ms` (no render/swap) | `0 FPS` draw | Maximized/fullscreen window, game, meeting, lock screen, RDP, or manual pause |

---

## 4. Known Issues & Platform Notes

- **Windows 11 24H2 Raised Desktop (`WorkerW`):** Windows 11 24H2 changed the `Progman`/`WorkerW` window hierarchy (`Is24H2NoRedirectionBitmap` handling in `host/WallpaperForm.cs`). Always report your exact Windows build when filing rendering issues.
- **Windows SmartScreen Warning:** Public CI release binaries currently do not carry a paid Authenticode signature. Verify the `.sha256` file published with each GitHub Release.
- **GNOME / KDE Plasma on Wayland:** Standard `wlr-layer-shell` background surfaces are covered by the compositor shell on GNOME/Plasma; use the native Plasma 6 GL plugin (`linux/plasma-wallpaper/org.deskland.preview/`) or headless EGL `--static` mode.
- **Android Phones:** Phones (`smallestWidthDp < 600`) are intentionally excluded by the Android manifest (`requiresSmallestWidthDp="600"`).
