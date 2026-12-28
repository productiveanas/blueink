<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-wordmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-wordmark-light.svg" />
    <img src="assets/logo-wordmark-dark.svg" alt="BlueInk" width="300" />
  </picture>
</p>

<p align="center">
  <strong>Send files, folders, and clipboard text across Windows, Mac, Linux, Android, and any browser.</strong><br />
  Encrypted, offline-ready, zero cloud fees — works over local Wi-Fi, hotspot, USB tethering, or encrypted relay.
</p>

<p align="center">
  <a href="https://github.com/productiveanas/blueink/releases/latest">
    <img src="https://img.shields.io/badge/Download_Latest-Windows_%C2%B7_macOS_%C2%B7_Linux_%C2%B7_Android-2563EB?style=for-the-badge" alt="Download Latest Release" />
  </a>
  &nbsp;
  <a href="https://github.com/productiveanas/blueink/releases/latest">
    <img src="https://img.shields.io/badge/Release-v2.2.0-0F172A?style=for-the-badge" alt="Release v2.2.0" />
  </a>
  &nbsp;
  <a href="https://blueink.redlineseal.com">
    <img src="https://img.shields.io/badge/Open_Web_App-blueink.redlineseal.com-10B981?style=for-the-badge" alt="Open Web App" />
  </a>
</p>

---

## Download & Install

Grab the latest build directly from **[BlueInk Releases](https://github.com/productiveanas/blueink/releases/latest)**:

| Platform | Download | Notes |
| :--- | :--- | :--- |
| **Windows 10 / 11 (x64)** | `BlueInk_2.2.0_x64-setup.exe` or `.msi` | Explorer right-click **Send with BlueInk**, Offline Outbox & first-time pickup links, 24h encrypted hold (`BIH1`), per-exe Windows Firewall cleanup, native drag-and-drop, Blind Drop Box links, Instant Handoff, Burn-After-Read, `BLAKE3` Auto-Sync Folders, Automation Hooks, signed auto-updates, tray mode, and clipboard auto-sync. |
| **macOS 14+ (Apple Silicon)** | `BlueInk_2.2.0_aarch64.dmg` | Drag **BlueInk** into **Applications**. Includes Offline Outbox & pickup links, 24h encrypted hold, Auto-Sync Folders, Automation Hooks, Blind Drop Box, Instant Handoff, Burn-After-Read, real UDP sender discovery, and signed auto-updates. |
| **Linux (x64)** | `BlueInk_2.2.0_amd64.AppImage` or `.deb` | Run directly or install via `.deb`. Headless CLI (`blueink`) stays free of desktop dependencies. |
| **Android 7+ (arm64)** | `BlueInk_2.2.0_android-arm64.apk` | Dedicated mobile-first 4-tab UI, adaptive droplet icon, Outbox & pickup link creation with persistable SAF staging and native tap-to-open alerts, zero-OOM streaming saves straight to `Downloads/BlueInk`, bidirectional WebRTC P2P + automatic LAN → Encrypted Relay fallback, SHA-256 self-updater, foreground transfer service, Share Sheet (`ACTION_SEND`), and **BLE Proximity (~40 cm)** handoff. |
| **Phone / Tablet / Any Browser** | No install required | Open **[blueink.redlineseal.com](https://blueink.redlineseal.com)** (unified Light/Dark theme + write-only **`/drop/<code>`** Blind Drop Boxes). *Note: browser tabs cannot scan raw BLE/mDNS; use QR, 6-digit code, or Near-Field Sound.* |

*Already running an older `v1.x` build? Open **Settings → Check → Update & Restart** to upgrade inside the app.*

---

## Three Ways to Share

1. **Desktop App ↔ Phone or Browser** — Install BlueInk on your PC or Mac, click **Pair Device**, and scan the QR code (or enter the 6-digit code at **[blueink.redlineseal.com](https://blueink.redlineseal.com)**).
   - **Any Network (Default):** Works over mobile data, office Wi-Fi, or different cities with end-to-end encryption.
   - **Same Wi-Fi / Offline Hotspot / USB Tether:** When internet is unavailable, BlueInk automatically falls back to direct offline Wi-Fi QR pairing and recognizes network/hotspot IP switches live within seconds — including Android RNDIS and iPhone USB tethering.
2. **Zero-Install Browser ↔ Browser** — Open **[blueink.redlineseal.com](https://blueink.redlineseal.com)** on **both** devices (PC ↔ PC, Phone ↔ Phone, or PC ↔ Phone). One device chooses **Share from Browser** to get a 6-digit code and QR code; the other enters the code, both tap **Accept**, and you share files and clipboard text with zero installs.
3. **Installable Mobile Web App** — On Android Chrome, tap **Install** to get a full-screen app icon and **Share → BlueInk** directly from your Gallery or Files app. On iPhone/iPad Safari, tap **Share → Add to Home Screen**.

---

## What It Does

- **Direct Peer-to-Peer Fast Lane:** Connected devices automatically negotiate encrypted WebRTC DataChannels (`64 KB` framed chunks) for LAN-speed transfers — and silently fall back to the encrypted zero-disk blind relay within 3 seconds if blocked or minimized to the System Tray.
- **Streaming & Resumable Multi-GB Transfers:** Large downloads stream straight to disk (File System Access API on desktop Chrome/Edge, dedicated OPFS Web Worker on mobile Chrome and iOS Safari 17+ with automatic temp-file cleanup), and interrupted uploads resume cleanly from exact `.blueink.part` byte offsets with `BLAKE3` verification.
- **Zero-Code Same-Wi-Fi Browser Discovery:** Devices on the same Wi-Fi appear automatically under **Nearby on this Wi-Fi** (keyed strictly by HMAC-SHA256 IP hash with a 25-second TTL — raw IPs are never stored, and you can toggle visibility off anytime).
- **Opt-In Auto-Sync PC Clipboard:** Desktop users can enable **Auto-sync PC clipboard** to sync copied text and screenshots automatically while skipping password-manager concealed entries and preventing echo loops.
- **1-Click Private Drop Links & Snap Photo:** Create scoped folder share links with optional PIN and expiry directly from **Shared Folders**, or snap a photo on your phone straight into your computer's Clipboard and Transfers.
- **Windows Explorer Right-Click Send:** Right-click any file(s) or folder in Windows Explorer and choose **Send with BlueInk** to pick a device and queue the transfer in one click.
- **Silent Startup & System Tray:** Enable **Start on login** to launch quietly in the System Tray; closing the window keeps background transfers running.
- **Live Hotspot & USB-Tether Recovery:** Background adapter watcher detects Wi-Fi, mobile hotspot, and USB tethering IP changes in under 4 seconds with zero restart. Offline plain-HTTP phone views gracefully handle clipboard and permission restrictions without errors.
- **Bidirectional Nearby Sound Pairing:** Either device (PC or phone) can **Broadcast This Code by Sound** (including 1-click **Create Code & Broadcast Sound** in the browser) or **Listen for Nearby Code** using a 1-second CRC-checked near-silent tone or **Soft Chime**.
- **Text & Screenshot Clipboard Sync:** Paste (`Ctrl+V`) screenshots up to 10 MB straight into the **Clipboard** tab; images transfer in encrypted 128 KB chunks with inline previews, Copy Image, and Save.
- **Sleek Encryption Verification:** Every encrypted connection shows a quiet monochrome **Encrypted** lock pill. Tap it to verify the matching monospace `XXXX · XXXX` session code and active transport (`Direct P2P` / `Encrypted Relay`).
- **Nearby on this Wi-Fi (PC ↔ PC):** Other computers running BlueInk on the same Wi-Fi appear automatically — click **Connect**, then **Accept**.
- **NFC Sticker Tap Link (Optional):** Turn on **NFC Sticker / Tap Link** in **Settings**, write the link to an NTAG213 sticker, and tap any phone to connect and ask for approval.
- **Private by default:** Zero personal folders are exposed when you pair. Incoming files save neatly to `~/BlueInk Received`.

---

## How BlueInk Compares

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/comparison-matrix-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/comparison-matrix-light.svg" />
    <img src="assets/comparison-matrix-dark.svg" alt="BlueInk v2.2.0 Capability Comparison Matrix" width="100%" />
  </picture>
</p>

*Verified December 2026 from public product documentation and BlueInk `v2.2.0` release assets. Legend: ✅ Full · 🟡 Partial / Platform-limited · — Not supported.*

| Capability | **BlueInk `v2.2.0`** | Apple AirDrop | LocalSend | PairDrop | Blip |
| :--- | :---: | :---: | :---: | :---: | :---: |
| Windows, macOS, Linux & Android | ✅ | — *(Apple only)* | ✅ | 🟡 *(Web/PWA)* | ✅ |
| Zero-install browser peer | ✅ | — | 🟡 *(Web send)* | ✅ | — |
| Zero account / sign-in required | ✅ | 🟡 *(Apple ID)* | ✅ | ✅ | — *(Account)* |
| Offline Wi-Fi, hotspot & USB tether | ✅ | ✅ | ✅ | 🟡 *(Signaling)* | 🟡 *(Signaling)* |
| Cross-network / mobile data E2EE | ✅ | 🟡 *(Post-tap)* | — *(LAN only)* | ✅ | ✅ |
| Auto LAN → Encrypted Relay fallback | ✅ | 🟡 *(Apple only)* | — | 🟡 *(ICE)* | ✅ |
| Nested folder transfers | ✅ | ✅ | ✅ | 🟡 *(Browser zip)* | ✅ |
| Text & screenshot clipboard sync | ✅ | 🟡 *(Apple only)* | 🟡 *(Text only)* | 🟡 *(Text only)* | — |
| Write-only Blind Drop Box link | ✅ | — | — | — | — |
| Offline outbox & pickup links (24h E2EE) | ✅ | — | — | — | 🟡 |
| Burn-After-Read one-time secrets | ✅ | — | — | — | — |
| Instant URL handoff (“Open on PC”) | ✅ | 🟡 *(Apple only)* | — | — | — |
| Open source & self-hostable relay | ✅ *(MIT)* | — | 🟡 *(MIT, LAN)* | ✅ *(GPL-3)* | — |
| CLI, Auto-Sync Folders & hooks | ✅ | — | — | — | — |
| App Store / Play Store listing | 🟡 *(Signed `.apk`)* | ✅ *(Built-in)* | ✅ | — *(PWA)* | ✅ |

### What You Can Do With BlueInk
- **Share with anyone — even if they don't have the app:** Send files or full folders from your computer to a friend’s phone or laptop by having them open **[blueink.redlineseal.com](https://blueink.redlineseal.com)** and enter a 6-digit code — no signup, no install.
- **Keep working across home Wi-Fi, hotspots, and mobile data:** Transfer completely offline over local Wi-Fi, mobile hotspot, or USB tethering — and stay connected automatically over an encrypted relay when devices are on different networks.
- **Collect files privately with a Drop Box link:** Share a write-only `/drop/<code>` link so clients, classmates, or teammates can upload files straight into a folder on your PC without ever seeing what is already inside.
- **Move links, screenshots, and one-time secrets in seconds:** Sync copied text and screenshots between phone and PC, tap **Open on PC** to open a link straight in your desktop browser, or send passwords with **Burn After Read** so they disappear right after being viewed once.

---

## How to Use (By Role)

### Everyday Users
1. **PC + Phone:** Open BlueInk on your computer → click **Pair Device** → scan the QR code (or open **[blueink.redlineseal.com](https://blueink.redlineseal.com)** and enter the 6-digit code) → verify the matching `XXXX · XXXX` code → click **Accept**.
2. **Android Close-Range BLE (~40 cm):** On Android, tap **Enable Close-Range BLE (~40 cm)** on the **Connect** tab (Bluetooth must be on). Bring two BlueInk phones close together to see an instant **Connect** card.
3. **Live Auto-Sync Folders:** Open **Shared Folders → Live Auto-Sync Folders** to mirror a local folder over LAN using `BLAKE3` delta checks and non-destructive conflict copies (`*.conflict-<device>-<ts>.*`).
4. **Offline Hotspot / USB Tether:** Turn off mobile data or connect via phone hotspot or USB tether — BlueInk switches automatically and recovers in under 4 seconds.
5. **Quick Send & Clipboard:** Right-click any file/folder in Windows Explorer → **Send with BlueInk**, share from Android via **Share → BlueInk**, or paste `Ctrl+V` screenshots straight into **Clipboard**.

### CLI & Developers
Use the single `blueink` binary for scripted transfers, one-time drops, and diagnostics (auto-detects your running desktop app on `:80` / `:4310` or pass `--port` / `BLUEINK_API_BASE`):
```bash
blueink status                                       # Daemon URL, active transfers, devices, sync rules
blueink devices                                      # List paired devices & online status
blueink send ./report.pdf --to "Pixel" --burn        # Queue one-time Burn-After-Read send
blueink send ./photos --to http://192.168.1.40:4310  # Direct 4-stream LAN Turbo push (no pairing needed)
blueink drop ./secret.env --burn --expires 5m        # One-time link + BLAKE3 hash (410 Gone after read)
blueink drop ./inbox --receive-only --pin 4821       # Write-only Blind Drop Box link
```

- **Local API routes:** `/api/hooks` (SSRF-safe webhooks & zero-shell commands passing `BLUEINK_*` env vars), `/api/sync/rules`, `/api/sync/run/:id`, `/api/sync/manifest`, `/api/ble/status`, `/api/ble/toggle`, `/api/ble/report`, and `/api/ble/nearby`.
- **Direct LAN Turbo speed (measured `v2.0.1` loopback CI):** `135.97 MB/s` (`0.735s` for 100 MB) on Windows, `2,809.81 MB/s` (`0.036s`) on Ubuntu; Smart-ZIP `50 MB` mixed media: `0.019s` Ubuntu / `0.480s` Windows; idle CLI RAM: `9.61 MiB`.

### DevOps & Self-Hosters (Docker Relay & Package Managers)
Run your own zero-disk end-to-end encrypted blind relay in one command:
```bash
docker compose up -d
curl -fsS http://127.0.0.1:4320/healthz
# {"ok":true,"service":"blueink-blind-relay","version":"2.2.0","mode":"zero-disk-memory-only","activeRooms":0}
# Optional: enable self-hosted 24h encrypted hold storage (zero AWS needed):
blueink relay --port 4320 --hold-dir /var/lib/blueink-holds --hold-max-mb 500
```
Environment variables: `BLUEINK_RELAY_PORT` (default `4320`), `BLUEINK_RELAY_URL`, `BLUEINK_WEB_URL`, `BLUEINK_PORT`, `BLUEINK_API_BASE`, `BLUEINK_NO_BROWSER=1`.

Package manager manifests live under [`manifests/`](manifests/) (stamped with real `SHA256SUMS.txt` hashes on every release):
- **WinGet:** `manifests/winget/ProductiveAnas.BlueInk.*.yaml`
- **Scoop:** `manifests/scoop/blueink.json`
- **Homebrew (CLI & macOS Cask):** `manifests/homebrew/blueink.rb` and `manifests/homebrew/Casks/blueink.rb`

### Reviewers (60-Second Verification)
```bash
node scripts/validate_manifests.mjs
cd apps/web && npm install && npm run build && cd ../..
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release --example bench_v201_speed
```

### Works Today vs. Platform Limits
- **Works Today:** Windows/macOS/Linux Desktop apps, signed Android `.apk` (with BLE Proximity, adaptive icon, Scoped Storage folder sends, foreground service, and SHA-256 self-updater), Web Companion (`blueink.redlineseal.com`), CLI power commands, Docker blind relay, SSRF-safe Automation Hooks, and `BLAKE3` Auto-Sync Folders.
- **Honest Limits:** Browser tabs cannot run raw BLE advertising or mDNS UDP scans (use QR, 6-digit code, or Near-Field Sound). Single-tab headless Chrome WebRTC loopback caps around `0.50–0.59 MB/s` across `16–256 KB` chunk sizes due to Chromium's `dcsctp` pacing; Direct LAN Turbo avoids WebRTC entirely on local networks.

## License

MIT — see [LICENSE](LICENSE).
