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
            └───────────────► Capability Gate ◄────────┘
                              (ThemeCapabilities)
                                     │
                                     ▼
                       OS Host (Windows / Linux / macOS / Android)
                       ├── Named Pipe IPC (Current-User SID ACL, 64 KB cap)
                       └── LAN Sync v3 (Active LAN bind, 128-bit secret + HMAC-SHA256)
```

---

## 2. Trust Boundaries

| Trust Level | Principals & Assets | Allowed Capabilities |
| --- | --- | --- |
| **Trusted** | DiyarDesk host binary, `diyardesk_gl` native library, current OS user, compiled built-in Rust GL themes | Full wallpaper rendering, settings persistence, media/icon/window bridges (scoped per theme, e.g., `moveIcons` limited to `solar-system` on primary/span screens) |
| **Semi-Trusted** | User-imported GLSL shaders, images, videos, and LAN-paired Android companion devices on RFC1918 Wi-Fi | Sandboxed shader/media rendering with `ThemeCapabilities.ForCustom()`; LAN Sync v3 authenticated theme/settings handoff after 128-bit secret challenge-response |
| **Untrusted** | Unverified theme archives from the web, other local OS user accounts / lower-privilege processes, unauthenticated or hostile LAN peers | Blocked at archive validation, capability gate, Named Pipe SID ACL, and LAN Sync v3 HMAC verification |

---

## 3. Attack Surfaces & Mitigations

### Surface A — Custom GLSL Shaders, Media & Rust `cdylib` Plugins
- **Risk:** A malicious imported shader attempts to read files outside its theme directory, or an imported archive attempts to invoke privileged host bridges (`mediaCmd`, `moveIcons`, `textFocus`, `uiRects`) or execute unapproved native binaries.
- **Controls:**
  1. **Directory Containment (`custom_glsl::resolve_inside_dir`):** All shader files and textures (`u_tex0..u_tex3`) are canonicalized and verified to reside strictly inside the imported theme's directory.
  2. **Capability-Gated Host Bridge (`ThemeCapabilities` in `host/WallpaperForm.cs`):** Custom themes receive `ThemeCapabilities.ForCustom()`, blocking `uiRect`/`uiRects`, `setAudioPlay`, `saveVirtualIcons`, `saveVirtualBarCollapsed`, `textFocus`, `mediaSubscribe`, `mediaCmd`, and `moveIcons` with `[THEME]` audit logging.
  3. **Explicit Trust Gate for Native Rust Plugins:** Desktop `.deskland`/`.zip` packages containing `Cargo.toml` or `.dll`/`.so`/`.dylib` plugins require an explicit user security confirmation before compiling or loading.

### Surface B — Custom Theme Archive Importer (`.zip` / `.deskland`)
- **Risk:** Path traversal (Zip Slip), symlink escape, decompression bombs, or executable/script payloads inside imported archives.
- **Controls (`host/Themes.cs`, `linux/deskland_linux/importer.py`, `macos/.../ThemeStore.swift`, `android/.../CustomThemeImporter.kt`):**
  - Rejects `..` segments, absolute paths, drive prefixes, and symbolic links/reparse points.
  - Enforces a strict extension allowlist (GLSL shaders, images, videos, audio, fonts, 3D assets, JSON manifests — HTML/JS and executables like `.exe`, `.bat`, `.ps1`, `.sh` are rejected).
  - Caps archive size at **150 MB** (`MaxArchiveBytes`) and **2,000 files** (`MaxArchiveFiles`) with byte-counted extraction.

### Surface C — Local Named Pipe IPC (`DiyarDesk_IPC`)
- **Risk:** Another local user account or sandboxed process sends oversized payloads or unauthorized `--ctl` commands to `DiyarDesk.exe`.
- **Controls (`host/IpcControl.cs`):**
  - Explicit **fail-closed** `PipeSecurity` ACL granting `PipeAccessRights.FullControl` solely to the current Windows user SID (`WindowsIdentity.GetCurrent().User`); if the SID/ACL cannot be constructed, the IPC server refuses to start.
  - Bounded overlapped read with a **5-second per-client timeout** and **4 concurrent client slots** prevents slow-client local DoS, while capping incoming requests at **64 KB** (`MaxRequestBytes`) and both server and client responses at **256 KB** (`MaxResponseBytes`).

### Surface D — Cloud-Free LAN Sync (Protocol v3)
- **Risk:** Unauthorized LAN peers brute-forcing pairing secrets offline/online, sniffing credentials in URLs/headers, replaying captured requests, or exploiting malformed HTTP framing.
- **Controls (`host/LanSync.cs`, `linux/deskland_linux/lan_sync.py`, `android/.../LanSyncClient.kt`):**
  - **Opt-in & Short-Lived:** Disabled by default; `10 min` (`600s`) TTL; per-IP `410 Gone` lockout after **5** failed authentication or signature attempts (with a **50**-attempt global ceiling).
  - **Scoped Interface Bind:** Binds to the detected active LAN IP (`DetectLanIp()`) with loopback fallback rather than `0.0.0.0` / `IPAddress.Any`.
  - **High-Entropy Challenge-Response + HMAC-SHA256 (v3):** Uses a **128-bit random pairing secret** (32 hex chars) and never transmits the secret on the wire. Clients request a single-use 32-hex server nonce (`GET /pair/challenge`, 60s TTL), submit `HMAC-SHA256("diyardesk-lan-v3:" + secret, nonce + ":" + clientNonce)` to `POST /pair/auth`, and both peers locally derive a 32-byte `sessionKey`.
  - **Per-Request Signature & Replay Protection:** `/pair/info`, `/pair/theme/<id>.deskland`, and `/pair/handoff` require `X-Diyar-Session`, `X-Diyar-Ts` (±120s clock skew window), unique `X-Diyar-ReqNonce`, and `X-Diyar-Sig`.
  - **Android Client Guardrails (`LanSyncClient.kt`):** Restricts connections strictly to RFC1918 private IPv4 ranges (`10/8`, `172.16/12`, `192.168/16`, `127.0.0.1`).

### Surface E — Native Render Thread & Diagnostics
- **Render-Thread State Ownership (`native/diyardesk-gl/src/lib.rs`):** `AppState` is owned exclusively by the render thread behind a bounded `SyncSender<EngineCommand>` (`512` capacity) and bounded outbox (`128` capacity), preventing cross-thread state mutex stalls.

---

## 4. Residual Risks & Non-Goals

1. **User-Approved Rust `cdylib` Plugins:** Native plugins run unsandboxed machine code once explicitly approved by the user. Only import third-party Rust plugin packages from trusted authors.
2. **LAN Transport Confidentiality:** LAN Sync v3 provides 128-bit pairing secret protection, request integrity, and replay protection over private Wi-Fi, but uses cleartext HTTP (not TLS) on the local RFC1918 LAN. Do not enable LAN pairing on untrusted public Wi-Fi networks.
3. **Unsigned Windows Binaries:** Public CI Windows installers/binaries do not currently carry a paid Authenticode certificate; always verify the published `.sha256` checksums.
