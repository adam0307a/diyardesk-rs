# DiyarDesk Windows Host (100% Pure Rust)

DiyarDesk's Windows host is implemented **100% natively in Rust** (`native/diyardesk-win` statically linking `native/diyardesk-gl`) using **Win32 + OpenGL 3.3 Core + `egui`/`glow`** — with zero `.NET Framework`, zero C#, and zero WebView2 dependencies.

## Build & Run

```powershell
powershell -ExecutionPolicy Bypass -File host\build.ps1
host\bin\DiyarDesk.exe
```

`host/build.ps1` compiles `native/diyardesk-win` in release mode and outputs a single self-contained `host/bin/DiyarDesk.exe` (with `host/app.manifest` and `host/DesklandPreview.ico` embedded). `host/bin/` is gitignored.

## CLI Arguments

| Flag | Behavior |
| --- | --- |
| *(none)* | Launches live wallpaper and opens the `egui` + live OpenGL 3.3 Settings window (focuses Settings if already running) |
| `--autostart` | Launches silently in the system tray without opening Settings |
| `--settings` | Opens Settings |
| `--menu` | Pops up the localized tray menu at cursor |
| `--ctl <cmd> [--json]` | Controls the running instance via current-user-ACL Named Pipe IPC (`status`, `themes`, `set-theme`, `next`, `prev`, `pause`, `resume`, `reload`, `quit`) |
| `/s` / `--screensaver` | Runs fullscreen topmost screensaver mode across all monitors |
| `--exit` | Exits cleanly and restores desktop state |
| `--exit-installed` | Used by NSIS installer: signals exit and waits for mutex release |
