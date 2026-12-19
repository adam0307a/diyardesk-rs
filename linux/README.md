# DiyarDesk — Linux Host

Native Python 3 + GTK3 Linux host paired with the **Rust + OpenGL 3.3 Core** rendering library (`native/diyardesk-gl` → `libdiyardesk_gl.so`) and native hardware video backends (`libmpv` / `GStreamer`). Zero WebKitGTK, zero QtWebEngine, zero loopback asset HTTP server.

## 1. Architecture

```text
linux/
├─ build-native.sh            builds native/diyardesk-gl -> linux/lib/libdiyardesk_gl.so
├─ run.sh                     source launcher
├─ deskland_linux/
│  ├─ __main__.py             python3 -m deskland_linux
│  ├─ app.py                  Gtk.Application, IPC, tray, settings & wallpaper lifecycle
│  ├─ config.py               XDG paths, settings.json, log, i18n, resources/ theme registry
│  ├─ native_gl.py            ctypes wrapper for libdiyardesk_gl.so, Gtk.GLArea, headless EGL
│  ├─ native_settings.py      Pure GTK3 Settings window (live GL / static preview, parameters)
│  ├─ mpv_player.py           Hardware-accelerated native video (libmpv Gtk.GLArea / GStreamer)
│  ├─ importer.py             Native theme importer (.zip/.deskland, .glsl/.frag, Rust cdylib, image, video)
│  ├─ icons.py                GVfs / Xfce / Plasma / virtual icon adapters
│  ├─ pause.py                Fullscreen / maximized / lock-screen detection
│  ├─ wallpaper.py            X11 DESKTOP, wlr-layer-shell, Plasma plugin, headless EGL --static
│  ├─ static_wallpaper.py     GNOME/KDE/Xfce/Cinnamon/MATE/feh wallpaper setter
│  ├─ tray.py                 AppIndicator / StatusIcon menu
│  └─ autostart.py            XDG autostart entry
├─ plasma-wallpaper/          KDE Plasma 6 native Rust OpenGL wallpaper plugin (NativeGlLayer.qml)
├─ kde-iconspy/               KDE Plasma companion helper for live desktop icon coordinates
├─ gnome-extension/           GNOME Shell window-lowering helper extension
├─ packaging/                 desktop entry, SVG icon, .deb, RPM, Flatpak, Arch PKGBUILD
└─ tests/                     pytest unit test suite
```

## 2. Dependencies & Running from Source

Debian/Ubuntu:

```sh
sudo apt install python3 python3-gi python3-gi-cairo \
  gir1.2-gtk-3.0 gir1.2-ayatanaappindicator3-0.1 libayatana-appindicator3-1 \
  gir1.2-gtklayershell-0.1 xdotool xdg-utils libgl1
```

Fedora / Arch equivalents: `python3-gobject`, `python3-cairo`, `gtk3`, `libglvnd`, `libayatana-appindicator-gtk3`, `gtk-layer-shell`, `xdotool`, `xdg-utils`, plus `cargo` to build `libdiyardesk_gl.so`.

Build the native Rust OpenGL library and run:

```sh
./linux/build-native.sh
./linux/run.sh                 # wallpaper + native GTK3 settings
./linux/run.sh --autostart     # background only
./linux/run.sh --settings      # open settings
./linux/run.sh --exit          # restore wallpaper and quit
./linux/run.sh --static        # headless EGL PNG static fallback
```

## 3. Environment Variables

| Variable | Purpose |
| --- | --- |
| `DESKLAND_PROFILE_DIR` | Isolated settings/log/profile; disables autostart writes |
| `DESKLAND_RESOURCES` | Override `resources/` directory path |
| `DESKLAND_DESKTOP_DIR` | Desktop directory override |
| `DESKLAND_DEBUG=1` | Mirror log lines to stderr |
| `DESKLAND_ICON_ADAPTER` | `gio`, `xfce`, `plasma`, `grid` |
| `DESKLAND_ICON_POS_PHYSICAL=1` | Skip scale multiplication for positions |
| `DESKLAND_PAUSE_HELPER` | Executable; exit 0 means "pause" (custom compositor) |

Settings: `~/.config/deskland/settings.json` · Logs: `~/.config/deskland/host.log`

## 4. Packaging & Testing

```sh
# Unit tests
PYTHONPATH=linux pytest -v linux/tests
python3 -m py_compile linux/deskland_linux/*.py

# Debian package
sh linux/packaging/build-deb.sh

# Arch Linux package
cd linux/packaging/arch && makepkg -si
```
