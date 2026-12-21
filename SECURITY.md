# Security Policy

## Supported Versions

DiyarDesk is maintained as a community fork of Deskland Preview (GPL-3.0). Security fixes are applied to the latest active minor release series:

| Version | Supported |
| --- | --- |
| `0.7.x` | Yes |
| `< 0.7.0` | No |

## Reporting a Vulnerability

If you discover a security vulnerability in DiyarDesk (such as an archive extraction bug, custom GLSL/plugin loading bug, or privilege/IPC flaw), **please do not open a public GitHub issue** with exploit details.

Instead, report it privately via one of the following channels:

1. **GitHub Security Advisories (preferred):** Open a private vulnerability report on the repository's **Security -> Advisories -> Report a vulnerability** page (`https://github.com/adam0307a/DiyarDesk/security/advisories/new`).
2. **Maintainer contact:** If GitHub Private Vulnerability Reporting is unavailable, contact the repository maintainer directly through their GitHub profile before disclosing details publicly.

Please include:
- Affected platform(s) (`Windows`, `Linux`, `macOS`, `Android`, `native/diyardesk-gl`, or `resources/`) and DiyarDesk version
- Clear reproduction steps or a minimal proof-of-concept archive/file
- Expected vs. actual behavior and potential impact

We aim to acknowledge reports within **72 hours** and coordinate a fix and release advisory before public disclosure.

## Security Model & Guarantees

DiyarDesk is designed to run **100% locally** with zero accounts, zero telemetry, and zero background network calls:

- **Zero Browser / WebView Attack Surface:** DiyarDesk renders 100% natively via Rust + OpenGL 3.3 Core / ES 3.0 (`native/diyardesk-gl`) and native platform UIs (`native/diyardesk-win`, Linux GTK3, macOS AppKit, Android Views) with no embedded browser, HTML parser, JavaScript runtime, or loopback asset HTTP server.
- **Bounded Native FFI Surface (`native/diyardesk-gl/src/lib.rs`):** All FFI `create`, `resize`, `read_rgba`, `render_png`, and headless framebuffer paths enforce `validate_dimensions` (`<= 16,384 px` per side, `<= 64,000,000` total pixels), checked RGBA buffer math (`<= i32::MAX` bytes), and finite clamped DPI scale (`0.5..=8.0`).
- **Host Event Controls (`native/diyardesk-win/src/daemon.rs`):** A per-theme `ThemeCapabilities` gate permits privileged outbox events (`mediaCmd`, `textFocus`/`uiTextFocus`, `audioPlay`, `virtualIcons`, `virtualBarCollapsed`) only for built-in Rust GL themes (`is_builtin_gl_theme`), denies all of them (fail-closed with throttled `[THEME]` logging) for custom/imported and unknown themes, and restricts `moveIcons` + `hostCaps.moveIcons` solely to `solar-system` on the primary/span wallpaper (`wi == 0`). Switching themes also resets text focus.
- **Hardened Local IPC (`native/diyardesk-win/src/ipc.rs`):** Windows Named Pipe IPC (`DiyarDesk_IPC`) enforces a fail-closed current-user SID protected DACL (`D:P(A;;GA;;;SID)`), `PIPE_REJECT_REMOTE_CLIENTS`, overlapped I/O with a real **5-second total per-client deadline** (plus immediate `CancelIoEx` on shutdown), `4` concurrent pipe slots, `64 KB` request cap, and `256 KB` response cap.
- **LAN Sync v4 (`native/diyardesk-win/src/lan_sync.rs`, `linux/deskland_linux/lan_sync.py`, `android/.../LanSyncClient.kt`):** Opt-in, active LAN IPv4 bind, 10-minute pairing TTL, 128-bit pairing secret, `diyardesk-lan-v4:` challenge-response deriving domain-separated `mac_key` and `enc_key`, per-request `X-Diyar-*` signing over method/path/timestamp/nonce/SHA-256(wire body), **AES-256-GCM** encrypted payloads (`X-Diyar-Enc: aes256gcm-v4`, 12B IV + CT + 16B tag, direction/method/path/session/ts/nonce-bound AAD) for `/pair/auth` responses (`sessionId` never sent in cleartext), `/pair/info`, `/pair/handoff`, and `.deskland` downloads, TTL-evicted replay cache (never cleared wholesale), per-IP (`5`) and global (`50`) `410` lockout, concurrent connection cap with total deadline, and canonicalized/bounded `.deskland` re-zipping. See [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) for residual risks.
- **Custom Theme Archive Hardening (`native/diyardesk-win/src/themes.rs`, `linux/deskland_linux/importer.py`, `macos/.../ThemeStore.swift`, `android/.../CustomThemeImporter.kt`):** Importing `.zip` / `.deskland` packages enforces Zip Slip path-traversal checks (`Component::ParentDir`), symlink rejection, an allowlist of safe shader/media/font/asset extensions (HTML and shell/Windows executables rejected; native Rust `cdylib` plugins require explicit user trust approval on desktop), and uncompressed size (`150 MB`) and file count (`2,000` files) limits.
- **Privacy-Safe Snapshots:** Engine snapshots render directly from the OpenGL framebuffer so real desktop windows and filenames are never captured.

For full trust boundaries, attack surfaces, and residual risks, see [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md).

## Scope Notes

- User-imported Rust `cdylib` plugins require an explicit security prompt. On Windows, they are isolated in a separate `DiyarDesk.exe --plugin-host` child process spawned `CREATE_SUSPENDED` under a restricted Low-integrity token (`CreateRestrictedToken` with `DISABLE_MAX_PRIVILEGE`, `Administrators`/`Power Users` SIDs disabled, Low Mandatory Level `S-1-16-4096`, CWD pinned to `C:\Windows\System32`), attached to a Job Object before thread resume (512 MiB memory cap, 25% CPU hard cap, `ActiveProcessLimit = 1`, `KILL_ON_JOB_CLOSE`, UI restrictions, double-buffered RGBA8 shared memory with current-user DACL + Low `NW` label), and in-process `LoadLibraryW` is disabled by default. On Linux, `NativeGlArea` disables in-process `dlopen` (`ddgl_set_in_process_plugins_allowed(0)`) and spawns `python3 -m deskland_linux.plugin_host` (`PR_SET_NO_NEW_PRIVS`, `RLIMIT_CORE=0`, `RLIMIT_NOFILE<=256`, `cwd=/`, `0700` `AF_UNIX` dir, `0600` double-buffered SHM) using the headless EGL `ddgl_plugin_session_*` API. Low integrity and `NO_NEW_PRIVS` are not full filesystem/network sandboxes (and macOS still loads approved plugins in-process pending a CGL helper), so only import third-party plugins from sources you trust.
- Windows release binaries are currently built in public CI without a paid Authenticode certificate; always verify release SHA-256 checksums published alongside each GitHub Release.
