<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-wordmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-wordmark-light.svg" />
    <img src="assets/logo-wordmark-dark.svg" alt="BlueInk" width="300" />
  </picture>
</p>

<p align="center">
  <strong>Send files, screenshots, folders, and clipboard text across your devices.</strong><br />
  Works on Windows, macOS, Linux, iOS, and Android — online, over local Wi-Fi, or offline via mobile hotspot and USB tethering. Encrypted, private, and free.
</p>

<p align="center">
  <a href="https://github.com/productiveanas/blueink/releases/latest">
    <img src="https://img.shields.io/badge/Download_Latest-Windows_%C2%B7_macOS_%C2%B7_Linux_%C2%B7_Android-2563EB?style=for-the-badge" alt="Download Latest Release" />
  </a>
  &nbsp;
  <a href="https://github.com/productiveanas/blueink/releases/latest">
    <img src="https://img.shields.io/badge/Release-v2.0.0-0F172A?style=for-the-badge" alt="Release v2.0.0" />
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
| **Windows 10 / 11 (x64)** | `BlueInk_2.0.0_x64-setup.exe` or `.msi` | Fixed Explorer right-click **Send with BlueInk** (auto-healed on launch), native drag-and-drop, Blind Drop Box links, Instant Handoff, Burn-After-Read, adaptive 3-tier UI (`>= 560px`), signed auto-updates, tray mode, and clipboard auto-sync. |
| **macOS 14+ (Apple Silicon)** | `BlueInk_2.0.0_aarch64.dmg` | Drag **BlueInk** into **Applications**. Includes Blind Drop Box, Instant Handoff, Burn-After-Read, native drag-and-drop, and signed auto-updates. |
| **Linux (x64)** | `BlueInk_2.0.0_amd64.AppImage` or `.deb` | Run directly or install via `.deb`. Headless CLI (`blueink`) stays free of desktop dependencies. |
| **Android 7+ (arm64)** | `BlueInk_2.0.0_android-arm64.apk` | Native signed `.apk` with Scoped Storage folder picker (`ACTION_OPEN_DOCUMENT_TREE`), foreground service surviving screen lock, native Share Sheet (`ACTION_SEND` / `ACTION_SEND_MULTIPLE`), and `MulticastLock` same-Wi-Fi discovery. |
| **Phone / Tablet / Any Browser** | No install required | Open **[blueink.redlineseal.com](https://blueink.redlineseal.com)** (also hosts write-only **`/drop/<code>`** Blind Drop Boxes). |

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

## How to Use (By Role)

### Everyday Users
1. **PC + Phone:** Open BlueInk on your computer → click **Pair Device** → scan the QR code (or open **[blueink.redlineseal.com](https://blueink.redlineseal.com)** and enter the 6-digit code) → verify the matching `XXXX · XXXX` code → click **Accept**.
2. **Offline Hotspot:** Turn off mobile data or connect your PC to your phone's hotspot (or USB tether). BlueInk switches to **Same Wi-Fi (Offline)** automatically and displays a direct IP QR code.
3. **Quick Send:** Right-click any file or folder in Windows Explorer → **Send with BlueInk**, or share directly from your Android Gallery via **Share → BlueInk**.
4. **Clipboard & Screenshots:** Use the **Clipboard** tab to send text, links, or `Ctrl+V` screenshots across devices.

### Developers & Self-Hosters
- Local engine: `crates/blueink-core` and `crates/blueink-daemon` (Rust).
- Desktop shell: `apps/desktop/src-tauri` (Tauri v2 with signed updater, single-instance `--send` IPC, silent `--minimized` autostart, notifications, and Explorer integration).
- UI: `apps/web` (React 19 + TypeScript + Vite).
- Self-host the zero-disk encrypted relay: `blueink relay --port 4320` (`BLUEINK_RELAY_URL` overrides the endpoint; `BLUEINK_WEB_URL` overrides the guest web client URL).

### Reviewers (60-Second Verification)
```bash
cd apps/web && npm install && npm run build && cd ../..
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

## License

MIT — see [LICENSE](LICENSE).
