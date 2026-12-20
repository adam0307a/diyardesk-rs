# DiyarDesk Benchmarks & Profiling Methodology

This document defines a reproducible methodology for measuring DiyarDesk memory footprint and CPU overhead on the **100% Native Rust + OpenGL 3.3 Core** engine.

---

## 1. Documented Baseline (Windows x64)

### Current measurement (v0.6.1, December 2026)

Measured on **AMD Ryzen 5 8645HS** with the **Radeon 760M iGPU** (the wallpaper runs on the integrated GPU; the RTX 4050 Laptop dGPU stays idle), **1920 × 1080 at 125% DPI**, Windows 11 build 26300, **Eco Mode on**, release build:

| Process | State | Working Set (Task Manager *Memory*) | Private Bytes | GPU memory in system RAM |
| --- | --- | ---: | ---: | ---: |
| Wallpaper (`DiyarDesk.exe`) | `software-world`, before trimming | `398 MB` | `394 MB` | `137 MB` |
| Wallpaper (`DiyarDesk.exe`) | `desert`, before trimming | `358 MB` | `346 MB` | `133 MB` |
| Wallpaper (`DiyarDesk.exe`) | built-in theme, **after trimming** | **`~41 MB`** | `~318 MB` | — |
| Ambxst shell (`--ui-shell ambxst`) | after using the launcher, before cache release | `158 MB` | `123 MB` | `41 MB` |
| Ambxst shell (`--ui-shell ambxst`) | panels closed, **after cache release + trim** | **`~37 MB`** | **`~100 MB`** | — |

How to read these figures:

- **Working Set** is what Task Manager shows as *Memory*: the pages currently held in RAM. DiyarDesk trims load-time pages (driver init, shader compilation, image decoding) **12 s after start-up, 6 s after a theme switch and 2 s after pausing** (`native/diyardesk-win/src/memory.rs`). The value then stays flat at ~40 MB, which is what the render loop actually touches every frame. Without trimming, Windows does the same on its own after a few minutes.
- **Private Bytes** is the commit charge and is barely changed by trimming. On an integrated GPU, textures and framebuffers live in system RAM, and most of the wallpaper's private memory is the GPU driver's own allocation for its single OpenGL context, not DiyarDesk's buffers (the scene, blur and transition framebuffers add up to ~20–30 MB at 1080p in Eco Mode).
- **Desktop shells** free their theme-thumbnail and launcher app-icon textures 8 s after the last panel closes (`IdleReclaim`), so their memory no longer grows with use. That is a real ~20 MB saving in Private Bytes.
- The theme matters less than the driver: `software-world` costs ~50 MB more than `desert`.

When comparing with other wallpaper engines, compare **Private Bytes with Private Bytes**: a low Working Set alone usually just means the process was trimmed.

### Historical: native engine vs. retired WebView2 host

| Architecture | Host Process WS | Browser Subprocesses WS | Total Working Set | Notes |
| --- | --- | --- | --- | --- |
| **Native Rust + OpenGL 3.3** *(v0.6.0, before trimming)* | `~605 MB` | `0 MB` (`0` processes) | **`~605 MB`** | Zero WebView/Chromium processes; constant `O(1)` scaling across Windows Virtual Desktops |
| **Legacy WebView2** *(Removed)* | `~647 MB` | `~1,485 MB` | `~2,132 MB` | Retired in favor of pure native Rust + OpenGL 3.3 Core |
| **Savings** | `-42 MB` | `-1,485 MB` | **`~1,527 MB saved (~72%)`** | Eliminates browser renderer, GPU, and utility subprocesses |

---

## 2. Why Display Resolution & Buffer Count Matter (4K / Multi-Monitor)

A single fullscreen `RGBA8` offscreen framebuffer (`FboTex` / blur / transition pass) consumes:

- **1920 × 1080:** `1920 × 1080 × 4 ≈ 7.9 MB` per buffer
- **2560 × 1440:** `2560 × 1440 × 4 ≈ 14.1 MB` per buffer
- **3840 × 2160 (4K):** `3840 × 2160 × 4 ≈ 31.6 MB` per buffer

DiyarDesk keeps memory bounded across theme switches via `Renderer::evict_inactive_renderers` (`native/diyardesk-gl/src/renderer.rs`) and `ThemeRegistry::evict_except` (`native/diyardesk-gl/src/theme_registry.rs`), destroying inactive theme FBOs/textures immediately and releasing `swww`-style transition textures once a transition completes.

---

## 3. Reproducible Windows Benchmark Script

Use [`tools/benchmark-windows.ps1`](../tools/benchmark-windows.ps1) while DiyarDesk is running on Windows:

```powershell
# Sample current active theme for 15 seconds:
powershell -ExecutionPolicy Bypass -File tools\benchmark-windows.ps1

# Switch to a specific theme via IPC and write a JSON report:
powershell -ExecutionPolicy Bypass -File tools\benchmark-windows.ps1 -Theme solar-system -DurationSeconds 20 -JsonOut bench-gl.json
```

### Measurement Rules
1. **Warm up for 2 seconds** after switching themes before sampling (handled automatically when `-Theme` is passed).
2. **Measure `DiyarDesk.exe` Working Set, Peak WS, and Private Bytes** over the sampling interval.
3. **Normalize CPU %** across logical cores (`delta TotalProcessorTime / (elapsed * logicalCores)`).
4. **Report GPU, driver, resolution, DPI scale, and power mode** (Balanced ~30 FPS vs Eco Mode ~15 FPS).

---

## 4. Target Hardware Benchmark Matrix (Community Submissions)

Submit verified runs using the **[Performance / Benchmark Report](../.github/ISSUE_TEMPLATE/performance_report.yml)** template to fill in verified numbers across GPU tiers:

| Hardware Profile | Display Setup | Engine | Theme | Total RAM | Avg CPU % |
| --- | --- | --- | --- | --- | --- |
| Intel UHD / Iris Xe (iGPU) | `1920x1080` (100% DPI) | Rust OpenGL 3.3 | `papercut` / `solar-system` | *Community run needed* | *—* |
| AMD Vega / Radeon iGPU | `2560x1440` (125% DPI) | Rust OpenGL 3.3 | `papercut` / `istanbul` | *Community run needed* | *—* |
| AMD Radeon 760M (iGPU), Ryzen 5 8645HS | `1920x1080` (125% DPI), Eco Mode | Rust OpenGL 3.3 | `desert` | `~41 MB` WS / `~318–346 MB` private | *—* |
| NVIDIA RTX 3050 / 4050 | `2560x1440` (100% DPI) | Rust OpenGL 3.3 | `lull-focus` / `liquidglass` | *Community run needed* | *—* |
| 4K Single / Dual Monitor | `3840x2160` + `1920x1080` | Rust OpenGL 3.3 | `solar-system` | *Community run needed* | *—* |
