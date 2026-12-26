# Changelog

All notable changes to BlueInk follow [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [2.0.0] - 2026-12-26
### Added
- **Native Signed Android App (`BlueInk_2.0.0_android-arm64.apk`):** Tauri v2 Mobile build with clean desktop/mobile Rust gating, pure-Rust `rustls` (`ring` + `webpki-roots`), `network_security_config.xml` enforcing HTTPS for internet traffic while permitting cleartext HTTP for `127.0.0.1` / `localhost` / `*.local`, `ACTION_OPEN_DOCUMENT_TREE` native folder picker preserving nested subfolders via `ContentResolver.openInputStream`, `BlueInkTransferService` (`FOREGROUND_SERVICE_DATA_SYNC` + `PARTIAL_WAKE_LOCK` + progress notifications), `ACTION_SEND` / `ACTION_SEND_MULTIPLE` Share Sheet intake, and `WifiManager.MulticastLock` LAN auto-discovery.
- **Cross-Internet Blind Drop Box (`/drop/<code>`):** Create strictly write-only Drop Box links from **Shared Folders** (optional PIN, expiry, max upload cap). Senders open `https://blueink.redlineseal.com/drop/<code>` in any browser (zero app, zero account), drop files or folders E2EE straight to your PC folder, and cannot list or read existing contents (`403 Forbidden`).
- **Cross-OS Instant Handoff ("Open Link on Device"):** 1-click safe link handoff strictly restricted to `http://` / `https://` URLs with per-device opt-in **Auto-open links** (defaults to safe 1-click prompt).
- **Burn-After-Read Secrets & One-Time Drops:** Volatile in-memory 5-minute secrets (`POST /api/burn/:id/read` + E2EE `burn_read`) never written to `state.enc` and returning `410 Gone` after first view; one-time `burnAfterRead` option on Share Links and Quick Send offers.

### Fixed
- **Windows Explorer "Send with BlueInk":** Enabled `"withGlobalTauri": true` in `tauri.conf.json` so `blueink://send-files` and `blueink://drag-drop` listeners actually fire, fixed `installer-hooks.nsh` to target `blueink-desktop.exe`, added zero-UAC `HKCU` startup self-healing for `.msi` auto-updates, added `window.focus` drain fallback, used `FilePath::into_path()`, and returned `400` instead of silent empty `200` when no valid offers are staged.

## [1.6.0] - 2026-12-26
### Added
- **Bulletproof 3-Tier Adaptive Desktop Shell:** Eliminated the `768px`–`820px` CSS Grid collision permanently by moving overlays outside `.app-shell` and adding dedicated Wide (`>= 960px`, `232px` rail), Compact Desktop (`640px–959px`, `68px` icon-only mini rail with tooltips), and Mobile (`<= 639px`, bottom tab bar + fixed drawer) tiers; lowered `minWidth` to `560px` for crisp half-screen snapping.
- **Native OS Drag-and-Drop & Full Folder Sending:** Wired Tauri v2 `WindowEvent::DragDrop` (`blueink://drag-drop`) delivering real file and folder paths straight to the Rust daemon + HTML5 `webkitGetAsEntry()` recursive folder drops on browsers. Added **Send Folder** button on device cards and streaming disk-backed `.zip` packing inside `POST /api/devices/:id/send`.
- **Complete 2-Way Folder Sharing:** Added `prepare_folder_zip` encrypted relay RPC (strictly enforcing `view_only` vs `read_download`/`drop_two_way`), enabling **Download Folder (.zip)** and **Upload Here** on both mobile and desktop web companions; added 1-step **Share with paired devices** chip selector (+ **Select all**) inside the **Share a Folder** dialog.
- **2026 Visual Craft, Live Transfer Metrics & `Ctrl+K` Palette:** Refined translucent borders/surfaces, inline device rename pencil button, live **MB/s speed, ETA, file count, and Pause/Cancel** controls on active transfers, and searchable `Ctrl+K` / `Cmd+K` quick-actions command palette.

## [1.5.0] - 2026-12-26
### Added
- **Direct WebRTC P2P DataChannels** (encrypted `X25519 + ChaCha20-Poly1305` SDP/ICE signaling, `64 KB` `'BINK'`-framed chunks, backpressure, and automatic 3-second silent fallback to the unthrottled Rust blind relay whenever blocked or hidden in the System Tray).
- **Streaming & Resumable Multi-GB Transfers:** `.blueink.part` staging with `upload_status` byte-offset resume, streaming `BLAKE3` verification, atomic rename, startup orphan pruning (`> 24h`), and 3-tier browser receive sink (File System Access API, OPFS Web Worker `createSyncAccessHandle()` with post-handoff delete + 15-minute boot pruning, and legacy Blob fallback).
- **Zero-Code Same-Wi-Fi Discovery (`/relay/nearby`):** Opt-out **Visible to nearby devices on this Wi-Fi** toggle (`nearbyVisible`), periodic `POST /relay/nearby/ping` every 15s, immediate `DELETE` on disable/disconnect.
- **Opt-In Native Auto-Sync PC Clipboard** (kept strictly in `apps/desktop/src-tauri` via `arboard`, zero desktop dependencies in headless `blueink-cli`): polls every 600 ms only when enabled and unpaused, skips password-manager concealed clipboard entries (Windows/macOS/Linux), and enforces a `BLAKE3` echo-loop guard.
- **1-Click Private Drop Links UI** in **Shared Folders** wired to `/api/share-links` (optional PIN, `1h`/`24h`/`7d`/never expiry, Copy, Revoke).
- **Quiet Transport Status** (`Direct P2P` / `Encrypted Relay` / `Local Wi-Fi`) inside the monochrome **Encrypted** lock popover.

### Fixed
- **Acoustic Broadcast Reliability:** Made `startAcousticBroadcast` async awaiting `ctx.resume()` and asserting `ctx.state === 'running'` to fix silent playback on strict browsers.

## [1.4.0] - 2026-12-26
- Dedicated `https://blueink.redlineseal.com` canonical web companion, monochrome `XXXX · XXXX` session verification code, chunked screenshot clipboard sync (`<= 10 MB`), live 2.5s Wi-Fi/USB-tether watcher, plain-HTTP safe browser helpers, bidirectional PC acoustic listening, Windows Explorer right-click **Send with BlueInk**, and silent `--minimized` login autostart.

## [0.4.0] - 2026-12-20
### Added
- **Pure-Rust TLS 1.3 (`BLUEINK_TLS=1` / `--tls`)** via `rustls` + `rustls-pure` (`X25519MLKEM768`, zero C/OpenSSL) and self-signed Ed25519 X.509 certificate (`rcgen`) with BLAKE3 fingerprint badge in UI and `/api/status`.
- **ChaCha20-Poly1305 encrypted state at rest (`state.enc`)** with fresh random 96-bit nonce, `master.key` (`0o600` on Unix) or `BLUEINK_KEY_PASSPHRASE` KDF, and automatic migration from legacy `state.json`.
- **Multi-GB streaming HTTP uploads & downloads** (`stream_io.rs`) in 64 KiB chunks with live BLAKE3 hashing, atomic temp-file rename, configurable `BLUEINK_MAX_UPLOAD_MB` (`4 GiB` default), and **HTTP `Range: bytes` (`206 Partial Content` / `416`)**.
- **BLAKE3 delta-chunk sync API:** `GET /api/manifest` and `GET /api/chunk` wired to `blueink-core::FileManifest`.
- **Read/Write WebDAV drive:** added `HEAD`, streaming `PUT`, `MKCOL`, and safe jailed `DELETE` alongside metadata-only XML-escaped `PROPFIND` and `Range`-capable `GET`.
- **Live Ed25519-signed UDP LAN peer discovery** (`discovery.rs`) with 60s replay protection and 20s stale-peer pruning.
- **Live `PredictiveCacheManager` & `SmartSwitchRouter` wiring** surfaced in `/api/status` and `desktop.html` (**Discovered Wi-Fi Peers** & **Hot Files** cards).
- **`.cargo/config.toml`** setting `getrandom_backend="windows_legacy"` for out-of-the-box `windows-gnu` builds.

### Fixed
- **Cross-OS CI:** Gated `std::process::Command` with `#[cfg(target_os = "windows")]` so `ubuntu-latest` and `macos-latest` pass `cargo clippy --workspace --all-targets -- -D warnings`.
- Expanded test suite from `15` → **`20`** passing tests across all 3 crates (incl. real TLS 1.3 handshake, AEAD tamper rejection, HTTP `Range`, R/W WebDAV, delta chunks, and signed discovery beacons).

## [0.3.0-beta] - 2026-12-20
- Eliminated DOM XSS (`.innerHTML`) and external Google Fonts CDNs; replaced `/guest` mock with real volatile-RAM viewer; added PIN 5-try/60s `429` lockout, constant-time `ct_eq`, hashed session persistence, revoke/rotate/logout, socket timeouts, metadata-only `PROPFIND`, `LICENSE-APACHE`, OSS templates, and `release.yml`.

## [0.2.0-beta] - 2026-12-20
- Release-mode Rust core benchmark (`bench_blueink`), WebDAV XML escaping, daemon security tests, zero-warning `clippy`, and role-based `README.md`.

## [0.1.0] - 2026-12-19
- Initial Rust core workspace (`blueink-core`, `blueink-daemon`, `blueink-wasm`).
