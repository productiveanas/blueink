# Changelog

All notable changes to BlueInk follow [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [2.2.1] - 2026-12-28
### Fixed
- **Browser & WebView CORS Preflight for 24h Share Links (`redlineseal` API + Web/Desktop/Android):** Added `X-Delete-Token` and `PUT` to the early `/relay/*` CORS handler so creating, finalizing, and canceling 24h private links never fails with `Failed to fetch` on Web, Desktop, or Android; checked `/complete` HTTP status explicitly.
- **Always-Accessible Send Offline / Share Link Navigation (`MobileApp.tsx`, `BlueInkConnectView.jsx`, `App.tsx`, `DevicesView.tsx`):** Made **Send Offline / Share Link** reachable both while disconnected and while actively connected on Android (Home + embedded **Waiting & Share Links** panel in Activity tab), Web (Connected Workspace header + persisted **Active Links** manager with QR & Cancel), and Desktop (Devices header + narrow-window bottom nav).
- **Unified Modern UI & Plain Function-First Wording (`OutboxView.tsx`, `SendLaterModal.tsx`, `ApprovalSheet.tsx`, `BlueInkWebHoldModal.jsx`, `BlueInkPickupView.jsx`):** Fixed non-existent CSS class mismatches across all 3 platforms, added drag-and-drop file chips, QR code preview, and clear everyday copy (*"Waiting"*, *"Send Offline"*, *"24h private link"*, *"Send when online"*, *"One-time download"*, *"Cancel Link"*).
- **Android Native Local Staging (`SendLaterModal.tsx`):** Wired `BlueInkAndroid.pickFilesForOutbox()` / `pickFolderForOutbox()` (`blueink-outbox-staged` event) so Android *"Send when online"* transfers preserve real disk paths across app restarts.
- **Multi-File One-Time Downloads (`BlueInkPickupView.jsx`):** Claims all blob URLs once per pickup visit and fires `/ack` only after every file in the package is saved, so multi-file one-time links never burn after file #1.

## [2.2.0] - 2026-12-28
### Added
- **Offline Outbox & Selective Release (`outbox.rs`, `OutboxView.tsx`, `ApprovalSheet.tsx`):** Sending to an offline paired device now queues items locally instead of failing (zero cloud copy, unlimited size, `BLAKE3` change/missing detection). When the device reconnects over Wi-Fi, hotspot, or encrypted relay, BlueInk fires a native OS notification and opens a checklist so you choose exactly which items to send (or opt into per-device auto-delivery).
- **First-Time Pickup Links (`/pickup/<code>`, `BlueInkPickupView.jsx`):** Share a private pickup link with someone who has never connected before. Zero filenames or previews are exposed before you approve and check which items drop; optionally remember them as a paired device for future transfers.
- **24-Hour Encrypted Hold (`BIH1` Chunked Streaming AEAD):** Opt-in *"Ready while I'm offline · 24h encrypted hold"* encrypts each file client-side in `1 MiB` `ChaCha20-Poly1305` chunks with per-file isolated keys (`hold_crypto.rs`, `blueinkHoldCrypto.ts`, `blueinkHoldCrypto.js` — byte-for-byte Rust ↔ JS parity). Supports both sender-approved key release and hands-off `#k=` fragment pickup links (scrubbed immediately from the URL bar with `Referrer-Policy: no-referrer`), Burn-After-Read (`maxDownloads=1`), instant `deleteToken` revoke, and strict billing caps (`50 MiB/package`, `2 GiB/UTC day` global, `24h` S3 lifecycle auto-expiry).
- **Self-Hosted Encrypted Hold Parity (`blueink relay --hold-dir`):** Self-hosters can run the exact same `/relay/hold/*` API locally with zero cloud storage required.
- **Android Outbox Persistence & Native Alerts (`MainActivity.kt`, `src-tauri/src/lib.rs`):** Enabled the `tauri-plugin-notification` watcher on Android, added persistable SAF folder & multi-file staging (`outbox_stage/<packageId>/`) so queued items survive app restarts, and added tap-to-open native notifications.

## [2.1.3] - 2026-12-27
### Fixed
- **Real UDP Sender IP Discovery (`discovery.rs`):** Captures `(n, src_addr)` from `recv_from` and prefers the real private IPv4 sender address as primary `lan_url` (keeping advertised `beacon.lan_url` as `fallback_lan_url`) so stale/virtual adapters never cause Direct Wi-Fi timeouts.
- **Windows Firewall Per-Exe Block Rule Cleanup (`network.rs`):** Clears all existing firewall rules (including Windows' auto-created `Block` rules) for the active executable path (`delete rule name=all program="<exe>"`) before adding `profile=any` allow rules; `check_windows_firewall` now verifies both port and exact-executable allow rules.
- **Zero-OOM Streaming Android Downloads (`MainActivity.kt`, `MobileApp.tsx`):** Replaced full-file `arrayBuffer()` + Base64 RAM buffering with native Kotlin `downloadLanUrlToDownloads` (`~256 KB` constant RAM straight to `MediaStore` `Downloads/BlueInk` with live progress) and chunked disk stream APIs (`beginDownloadStream` / `writeDownloadChunkB64` / `finishDownloadStream` / `abortDownloadStream`).
- **Release `SHA256SUMS.txt` Automation (`release.yml`):** Added `--repo "${{ github.repository }}"` to `gh release download` in `publish-cli` so CI hashes desktop installers alongside CLI binaries and Android APK automatically.

### Added
- **Seamless Direct Wi-Fi → Encrypted Relay Fallback:** Added backward-compatible `#[serde(default)] relay_code` to `LanBeacon`; when Direct Wi-Fi TCP times out (`2.5s` timeout), Android automatically falls back to Encrypted Relay in-app (keeping Accept/Decline consent and `XXXX · XXXX` verification intact), or shows an actionable firewall hint when offline.
- **Bidirectional Multi-Channel WebRTC P2P on Android (`blueinkMobileRtc.ts`, `blueinkRelayClient.ts`):** Off-LAN Android transfers now upgrade to 4 parallel DataChannels (`256 KB` negotiated chunks, `'BINK'` 16-byte header, double-buffered uploads, streaming `ChunkSink` downloads) with silent fallback to 4-chunk pipelined encrypted HTTP relay.

## [2.1.2] - 2026-12-27
### Fixed
- **Relay 6-Digit Code Timeout (`blueinkRelayClient.ts`):** Fixed `connect()` polling the real `/relay/room/<phrase>/poll?sessionId=<reqId>&from=host&since=0` route (eliminating guaranteed `404` 90s timeouts; verified `424 ms` connect with matching `XXXX · XXXX`).
- **Bidirectional In-App LAN Pairing (`lib.rs`, `App.tsx`, `MobileApp.tsx`):** Added `callerLanUrl` on `PendingConsentRequest`, incoming consent polling (`1800ms`) + native **Connection Request** bottom sheet on Android, session-token capture + `paired_devices` upsert on PC `/api/peers/poll`, and removed `window.open` browser tab redirects.
- **Modern Notifications & Calmer Mobile/Desktop UI (`ToastHost.tsx`, `DevicesView.tsx`, `MobileApp.tsx`):** Frosted stacked toast notifications (bottom-right desktop, above bottom nav mobile), 2-row `.device-actions`, and reworked 4-tab Android navigation (**Home**, **Folders**, **Clipboard**, **Activity**) with inline `000 000` code bar, **More ways to connect** sheet, drag handles, and Light/Dark theme toggle.

## [2.1.1] - 2026-12-27
### Fixed
- **Zero-Copy Android LAN Push & Responsive Card Layout:** Eliminated `.turbo_stage` full pre-copy staging on `/api/mobile/push-lan`, kept Android pairing strictly in-app (removed external Chrome redirect), added full PC Shared Folders browsing on Android, fixed `.device-hero-card` right-border clipping across Desktop and Mobile breakpoints, and stabilized `macos-15` release builds.

## [2.1.0] - 2026-12-27
### Added
- **CLI Power Commands (`cli_commands.rs`):** Added `blueink status`, `blueink devices`, `blueink send <path> [--to <device|lan-url>] [--burn]`, `blueink drop <path> [--burn] [--receive-only] [--pin] [--expires]`, `blueink --help`, and `blueink --version`.
- **1-Command Self-Hosted Blind Relay Docker (`Dockerfile`, `docker-compose.yml`):** Multi-stage non-root container (`read_only: true`, `cap_drop: [ALL]`, `no-new-privileges`, `128m` memory cap) with `GET /healthz` and `GET /relay/health` returning JSON status & version.
- **Secure Automation Hooks (`hooks.rs`):** Trigger webhooks (with strict SSRF validator blocking non-HTTP(S), link-local/cloud metadata IPs, and private/loopback ranges unless opted in, plus `BLAKE3` keyed signatures) or direct zero-shell local commands passing `BLUEINK_*` environment variables on `on_receive`, `on_pair`, and `on_drop`. Added **Automation Hooks** panel in Desktop Settings.
- **`BLAKE3` Live Auto-Sync Folders (`autosync.rs`):** Recursive folder manifest hashing (skipping `.git`, `node_modules`, `.blueink.part`), delta LAN Turbo pushes, non-destructive conflict copies (`<stem>.conflict-<peer>-<ts><ext>`), background worker, and **Live Auto-Sync Folders** panel inside **Shared Folders**.
- **BLE Proximity Discovery (~30–50 cm RSSI Handoff):** Canonical `0000b1e1-0000-1000-8000-00805f9b34fb` beacon codec + `/api/ble/*` daemon endpoints (`ble_proximity.rs`), native Android `BleProximityManager.kt` with Android 12+ runtime permissions (`neverForLocation`), and live **Close-Range BLE (~40 cm)** toggle + nearby card in `MobileApp.tsx`.
- **Package Manager Manifests (`manifests/`):** Added Scoop (`blueink.json`), Homebrew CLI formula & macOS desktop cask (`blueink.rb`), WinGet 1.6 multi-file YAML manifests, `scripts/validate_manifests.mjs` (run in CI), and `scripts/stamp_manifests.mjs` for real release SHA-256 stamping.

### Changed
- Kept macOS CI and release runners on `macos-15` (with `fail-fast: false` and release-tag concurrency protection) after GitHub retired `macos-14`, and expanded `release.yml` `SHA256SUMS.txt` to hash desktop installers, Android APK, and CLIs.

## [2.0.1] - 2026-12-26
### Added
- **Dedicated Mobile-First Android App UI (`MobileApp.tsx`):** Replaced the desktop sidebar layout on Android with a clean edge-to-edge 4-tab mobile experience (**Connect**, **Send**, **Folders**, **Clipboard**) with safe-area insets, `overscroll-behavior-y: contain`, real prettified phone model name, nearby Wi-Fi PC auto-discovery (connecting cleanly via local Rust proxy so Android 15 never blocks cleartext LAN traffic), **Scan QR Code** camera sheet (`BarcodeDetector` + `jsQR` pure-JS fallback), 6-digit code entry, Near-Field Sound listen, secondary **Receive on This Phone (Host Mode)** sheet, and public **`Downloads/BlueInk`** saving (`MediaStore`) with 1-tap **Open**.
- **True BlueInk Adaptive Droplet Icon:** Replaced all generated Tauri placeholder mipmap icons with BlueInk's `#2563EB → #4F46E5` gradient droplet adaptive icon (plus monochrome Android 13+ themed icon and all `mdpi`–`xxxhdpi` PNGs).
- **In-App Android Self-Updater (SHA-256 Verified):** Checks GitHub Releases `latest` + `SHA256SUMS.txt` on launch and in Settings, downloads `.apk` to `cacheDir/updates/`, strictly verifies SHA-256 before launching Android's native 1-tap `FileProvider` in-place installer (preserving paired devices via our persistent release keystore).
- **WebView Camera/Mic Permissions & Native Back Gesture:** Delegating `WebChromeClient` grants `CAMERA` / `RECORD_AUDIO` without breaking `<input type="file">`, and `OnBackPressedCallback` closes sheets/dialogs or returns to **Connect** tab before minimizing.
- **Hyper-Speed Transport Upgrades:**
  - `1 MiB` streaming buffers + `TCP_NODELAY` + 4-stream parallel **Direct LAN / USB-Tether Turbo** (`POST /api/turbo/chunk`), prioritizing USB-tether interfaces (`rndis`/`usb0`/`ncm`).
  - **Bidirectional Multi-Channel WebRTC P2P:** Up to 4 parallel DataChannels, negotiated `256 KB` SCTP chunks (fallback `64 KB`), double-buffered read-ahead, and PC → Phone/Web pulls (`rtc_pull_offer` / `rtc_pull_file` / `rtc_pull_clip_image`).
  - **Zero-CPU Smart Folder ZIP:** Automatically uses `CompressionMethod::Stored` for pre-compressed media/archives (`.mp4`, `.mov`, `.jpg`, `.png`, `.webp`, `.heic`, `.mp3`, `.zip`, `.pdf`, `.apk`, `.dmg`) and fast deflate (level 1) only for compressible files.
  - **Persistent HTTP/1.1 Keep-Alive TLS Relay Pool:** Reuses cached `rustls` config + pooled Keep-Alive connections, eliminates the `150 ms` sleep during active transfers, and pipelines 4 chunks in flight on the relay fallback path.
- **Live Incoming & Outgoing Progress Everywhere + Refresh-Safe OPFS Transfers:** Live `active_transfers` map in `/api/status` (`600 ms` active polling), live transfer cards (`%`, `MB/s`, ETA, transport pill) in `TransferView` and sidebar/mobile live strip, Browser-Host OPFS streaming (zero RAM array OOMs) with live progress, `beforeunload` + `overscroll-behavior-y: contain` guards, and `sessionStorage` + OPFS `.part` refresh-resume banner.

### Fixed
- **0-Byte Android Folder Sends:** Fixed `stream_io.rs` to decode `Transfer-Encoding: chunked` cleanly and updated `MainActivity.kt` to use `setFixedLengthStreamingMode(fileLen)` with exact `Content-Length` and nested `relPath`.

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
