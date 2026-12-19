# Privacy Policy & Local-First Architecture

**DiyarDesk** is built to run **100% locally on your device**. There are no user accounts, no cloud sync servers, no analytics, no crash-upload telemetry, no advertising SDKs, and no background auto-updater phone-home requests.

---

## 1. Zero Data Collection

DiyarDesk does **not** collect, transmit, store remotely, or share any of the following:
- Personal identifiers, account credentials, or hardware fingerprints
- Desktop filenames, icon labels, folder structures, or window titles
- Usage statistics, active theme choices, or session telemetry
- Screenshots, recordings, or audio streams

---

## 2. How Desktop Data Is Processed Locally

To make wallpapers react to your desktop in real time, DiyarDesk reads certain OS state **strictly in memory**:

| Local Signal | Purpose | Leaves Your Device? |
| --- | --- | --- |
| **Desktop icon bounding rectangles** | Adapts scenery, clouds, ripples, sand dunes, or glass refraction around icon positions | **Never** |
| **Foreground / visible window bounds** | Auto-pauses rendering when fullscreen or tiled windows cover the desktop, and supports Window-Aware snow/effects | **Never** |
| **Power / battery / RDP / lock state** | Automatically pauses rendering on battery saver, remote desktop, or locked screens | **Never** |
| **Optional local clock / solar angle** | Drives local day/night transitions (Solar Sync) using local time/coordinates | **Never** |
| **Optional audio loopback / system metrics** | Drives local audio visualizer or system-bridge widgets when explicitly enabled by the user | **Never** |

---

## 3. Local Files Stored on Disk

Settings, imported themes, and logs stay strictly inside your local user profile:

- **Windows:** `%LOCALAPPDATA%\DesklandPreview\` (settings, imported themes, crash sentinel, logs) and `HKCU\Software\DesklandPreview` (autostart/preferences)
- **Linux:** `~/.config/deskland/` (settings, imported themes, static render cache, logs) and `~/Pictures/DiyarDesk/` (user-triggered snapshots/recordings)
- **macOS:** Application Support & Preferences directories in your local user account
- **Android Tablets:** App-private storage (`Context.filesDir`) and SAF-imported theme copies

Removing DiyarDesk and deleting its local config folder completely erases all stored state.

---

## 4. Privacy-Safe Snapshots

When you explicitly capture a snapshot, DiyarDesk renders the OpenGL scene directly from the engine without capturing private desktop windows or filenames.

---

## 5. Network Isolation & Optional Local LAN Sync

- **Pure Native Rust + OpenGL 3.3 / ES 3.0 Engine (`native/diyardesk-gl`):** Renders directly through local OpenGL without any embedded browser, WebView, or HTTP server.
- **Optional LAN Sync (Disabled by Default):** If you manually enable LAN Sync to mirror wallpaper state between your desktop and Android tablet, communication occurs directly over your own local Wi-Fi/LAN subnet and never touches an external server.
- **External Links:** Links such as opening the project repository or support page only launch your default browser when you explicitly click them.

---

## 6. Verification & Security Reporting

DiyarDesk is licensed under **GPL-3.0** — anyone can inspect the source code, build from source, or verify release SHA-256 checksums on GitHub Releases. If you discover a privacy or network-isolation bug, please report it privately following [SECURITY.md](SECURITY.md).
