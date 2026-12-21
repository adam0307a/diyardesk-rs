# DiyarDesk Threat Model

This document defines DiyarDesk's trust boundaries, local attack surfaces, implemented mitigations, and residual risks across Windows, Linux, macOS, and Android Tablet hosts.

---

## 1. Architecture & Offline Scope

DiyarDesk operates **100% locally** with zero cloud accounts, zero telemetry, zero embedded browsers (zero WebView / Electron / HTML runtime), zero store/licensing endpoints, and zero auto-updater calls:

```text
  Built-in Themes (Trusted)         Imported Theme (.glsl / image / video / .deskland)
            │                                            │
            ▼                                            ▼
  Native Rust + OpenGL 3.3 / ES 3.0         CustomGlslRenderer / Native Video /
  (AppState owned by render thread)         Trust-Gated Rust cdylib Plugin
            │                                            │
            └───────────────► Native OS Host ◄───────────┘
                   (Windows pure Rust / Linux / macOS / Android)
                   ├── Named Pipe IPC (Current-User SID ACL, 5s overlapped deadline, 64 KB cap)
                   └── Opt-in LAN Sync (128-bit secret + HMAC-SHA256)
```

---

## 2. Trust Boundaries

| Trust Level | Principals & Assets | Allowed Capabilities |
| --- | --- | --- |
| **Trusted** | DiyarDesk host binary (`native/diyardesk-win` on Windows), `diyardesk_gl` native library, current OS user, compiled built-in Rust GL themes | Full wallpaper rendering, settings persistence, media/icon/window bridges (`moveIcons` scoped to `solar-system` on primary/span wallpaper) |
| **Semi-Trusted** | User-imported GLSL shaders, images, videos, and LAN-paired Android companion devices on RFC1918 Wi-Fi | Shader/media rendering confined to the theme directory; opt-in authenticated theme/settings handoff after 128-bit secret challenge-response |
| **Untrusted** | Unverified theme archives from the web, other local OS user accounts / lower-privilege processes, unauthenticated or hostile LAN peers | Blocked at archive validation, Named Pipe SID ACL, FFI dimension bounds, and LAN Sync authentication |

---

## 3. Attack Surfaces & Mitigations

### Surface A — Custom GLSL Shaders, Media & Rust `cdylib` Plugins
- **Risk:** A malicious imported shader attempts to read files outside its theme directory, or an imported archive attempts to execute unapproved native binaries or abuse host outbox events.
- **Controls:**
  1. **Directory Containment (`custom_glsl::resolve_inside_dir`):** All shader files and textures (`u_tex0..u_tex3`) are canonicalized and verified to reside strictly inside the imported theme's directory.
  2. **Windows Host Event Scoping (`native/diyardesk-win/src/daemon.rs`):** A per-theme `ThemeCapabilities` policy (`classify_outbox_event`) allows privileged outbox events (`mediaCmd`, `textFocus`/`uiTextFocus`, `audioPlay`, `virtualIcons`, `virtualBarCollapsed`) only for built-in Rust GL themes (`is_builtin_gl_theme`), denies all of them fail-closed (with throttled `[THEME]` audit logging) for custom/imported and unknown themes, restricts `moveIcons` and `hostCaps.moveIcons` strictly to `solar-system` on the primary/span wallpaper (`wi == 0`), restores icons if any restricted theme emits `moveIcons`, and resets text focus on theme switches.
  3. **Explicit Trust Gate & Windows `PluginHost` Isolation:** Desktop `.deskland`/`.zip` packages containing `Cargo.toml` or `.dll`/`.so`/`.dylib` plugins require an explicit user security confirmation before compiling or loading. On Windows (`native/diyardesk-win/src/plugin_host.rs`, `native/diyardesk-gl/src/custom_plugin/mod.rs`), in-process `LoadLibraryW` is disabled by default; plugins execute inside a separate `DiyarDesk.exe --plugin-host` process constrained by a Windows Job Object (`KILL_ON_JOB_CLOSE`, `ActiveProcessLimit = 1`, `512 MiB` memory limit, `25%` CPU hard cap, `DIE_ON_UNHANDLED_EXCEPTION`, UI restrictions) and stream RGBA8 frames via a current-user-SID-protected double-buffered shared memory mapping. Only scene/data messages (`settings`, `icons`, `lowMode`, `pause`, `environment`, `audioLevel`, `audio`) are forwarded — `hostCaps`/`hwnd` are filtered out.

### Surface B — Custom Theme Archive Importer (`.zip` / `.deskland`)
- **Risk:** Path traversal (Zip Slip), symlink escape, decompression bombs, or executable/script payloads inside imported archives.
- **Controls (`native/diyardesk-win/src/themes.rs`, `linux/deskland_linux/importer.py`, `macos/.../ThemeStore.swift`, `android/.../CustomThemeImporter.kt`):**
  - Rejects `..` segments (`Component::ParentDir`), absolute paths, drive prefixes, and symbolic links (`entry.is_symlink()` / Unix symlink mode bits).
  - Enforces an extension allowlist (GLSL shaders, images, videos, audio, fonts, JSON manifests, plus Rust plugin files gated by explicit trust prompt on desktop; HTML/JS and script/executable formats such as `.exe`, `.bat`, `.ps1`, `.sh` are rejected).
  - Caps archive size at **150 MB** (`MAX_ARCHIVE_BYTES`) and **2,000 files** (`MAX_ARCHIVE_FILES`) with byte-counted extraction.

### Surface C — Local Named Pipe IPC (`DiyarDesk_IPC`)
- **Risk:** Another local user account sends unauthorized commands, or a same-user slow client stalls all pipe slots with an incomplete request.
- **Controls (`native/diyardesk-win/src/ipc.rs`):**
  - Explicit **fail-closed** protected DACL (`D:P(A;;GA;;;SID)`) granting access solely to the current Windows user SID; if the SID/DACL cannot be constructed, the IPC server refuses to start.
  - `PIPE_REJECT_REMOTE_CLIENTS` blocks remote SMB clients.
  - **Overlapped I/O (`FILE_FLAG_OVERLAPPED`)** with a **5-second total per-client deadline** across request read, daemon reply wait, and response write (`CancelIoEx` + `GetOverlappedResult(..., true)` on timeout or shutdown).
  - `4` concurrent pipe slots (`MAX_INSTANCES`), **64 KB** request cap (`MAX_REQ_BYTES`), and **256 KB** response cap (`MAX_RESP_BYTES`).

### Surface D — Cloud-Free LAN Sync (Protocol v3)
- **Risk:** Unauthorized LAN peers brute-forcing pairing secrets, replaying captured requests, tampering with payloads, escaping theme paths, or stalling the server.
- **Controls (`native/diyardesk-win/src/lan_sync.rs`, `linux/deskland_linux/lan_sync.py`, `android/.../LanSyncClient.kt`):**
  - **Opt-in & Scoped Bind:** Disabled by default; `10 min` (`600s`) TTL; binds to the detected active LAN IPv4 address (with `127.0.0.1` fallback) instead of `0.0.0.0`; `410 Gone` lockout after **5** failed attempts per IP (**50** global ceiling, `64` tracked IPs).
  - **Challenge-Response + Body-Bound `HMAC-SHA256` (v3):** Uses a **128-bit random pairing secret** (32 hex chars), single-use `GET /pair/challenge` nonces (60s TTL), `POST /pair/auth` with `clientNonce` and `diyardesk-lan-v3:` HMAC proof, and locally derived 32-byte session keys.
  - **Signed Requests & TTL Replay Cache:** `/pair/info`, `/pair/theme/<id>.deskland`, and `/pair/handoff` reject query strings and require `X-Diyar-Session`, `X-Diyar-Ts` (±120s), `X-Diyar-ReqNonce`, and `X-Diyar-Sig` covering `method\npath\nts\nreqNonce\nsha256(body)`. Replay nonces expire by TTL and evict only the earliest-expiring entry at cap (`512`) instead of clearing the full set.
  - **Bounded Concurrency & Export Containment:** Windows enforces `MAX_CONCURRENT_CONNS = 16`, a **10-second total connection deadline** (updated per `read()`), rejects `Transfer-Encoding: chunked`, strips `audioFile` / non-scalar handoff params, and `build_theme_deskland_bytes` enforces `custom-` prefix, canonical containment, symlink skipping, `150 MB`, and `2,000`-file caps.
  - **Android Client Guardrails (`LanSyncClient.kt`):** Restricts connections strictly to RFC1918 private IPv4 ranges (`10/8`, `172.16/12`, `192.168/16`, `127.0.0.1`).

### Surface E — Native FFI & Render Thread (`native/diyardesk-gl/src/lib.rs`)
- **Dimension & Allocation Bounds:** `validate_dimensions`, `checked_rgba_len`, and `sanitize_dpi_scale` enforce `1..=16,384` px per axis, `<= 64,000,000` total pixels (`<= 256 MB` RGBA8, safely below `i32::MAX`), checked overflow-free byte arithmetic, and finite clamped DPI (`0.5..=8.0`) across `ddgl_create`, `ddgl_resize`, `ddgl_embedded_*`, `ddgl_headless_*`, and `AppState::new`.
- **Render-Thread State Ownership:** `AppState` is owned by the render thread behind coalescing queues (`ENGINE_CMD_QUEUE_CAP = 512`, `ENGINE_OUTBOX_CAP = 128`).

---

## 4. Residual Risks & Non-Goals

1. **User-Approved Rust `cdylib` Plugins:** On Windows, plugins are crash- and resource-isolated in `--plugin-host` under a Job Object (no in-process `LoadLibraryW`), but still execute native machine code without an AppContainer/restricted-token filesystem or network sandbox; Linux/macOS still load approved plugins in-process via `dlopen`. Only import third-party Rust plugin packages from trusted authors.
2. **LAN Transport Confidentiality:** LAN Sync uses cleartext HTTP (not TLS) on the local LAN. Do not enable LAN pairing on untrusted public Wi-Fi networks.
3. **Unsigned Windows Binaries:** Public CI Windows installers/binaries do not currently carry a paid Authenticode certificate; always verify the published `.sha256` checksums.
