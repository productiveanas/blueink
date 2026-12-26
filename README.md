<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-wordmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-wordmark-light.svg" />
    <img src="assets/logo-wordmark-dark.svg" alt="BlueInk" width="300" />
  </picture>
</p>

<p align="center">
  <strong>Send files, share folders, and sync your clipboard across your devices.</strong><br />
  Windows, macOS, Linux, iOS, and Android. Encrypted, private, and free.
</p>

<p align="center">
  <a href="https://github.com/productiveanas/blueink/releases/latest">
    <img src="https://img.shields.io/badge/Download_Latest-Windows_%C2%B7_macOS_%C2%B7_Linux-2563EB?style=for-the-badge" alt="Download Latest Release" />
  </a>
  &nbsp;
  <a href="https://github.com/productiveanas/blueink/releases/tag/v1.1.0">
    <img src="https://img.shields.io/badge/Release-v1.1.0-0F172A?style=for-the-badge" alt="Release v1.1.0" />
  </a>
  &nbsp;
  <a href="https://redlineseal.com/blueink">
    <img src="https://img.shields.io/badge/Connect_Phone-redlineseal.com%2Fblueink-10B981?style=for-the-badge" alt="Phone Companion" />
  </a>
</p>

---

## Download & Install

Grab the latest build directly from **[BlueInk Releases](https://github.com/productiveanas/blueink/releases/latest)**:

| Platform | Download | Notes |
| :--- | :--- | :--- |
| **Windows 10 / 11 (x64)** | `BlueInk_1.1.0_x64-setup.exe` or `.msi` | Includes signed automatic in-app updates, System Tray mode, native notifications, and Wi-Fi firewall setup. |
| **macOS 14+ (Apple Silicon)** | `BlueInk_1.1.0_aarch64.dmg` | Drag **BlueInk** into **Applications**. Includes signed automatic updates. |
| **Linux (x64)** | `BlueInk_1.1.0_amd64.AppImage` or `.deb` | Run directly or install via `.deb`. |
| **Phone / Tablet (iOS & Android)** | No install required | Scan the QR code in BlueInk or open **[redlineseal.com/blueink](https://redlineseal.com/blueink)**. |

*Starting with `v1.1.0`, desktop updates install automatically right inside the app.*

---

## What It Does

- **One-step pairing:** Click **Pair Device**, scan the QR code (or type the 6-digit code at `redlineseal.com/blueink`), and click **Accept**.
- **Real device list:** See every connected phone or computer by its actual name with live online status, quick **Send Files**, and 1-click **Disconnect**.
- **Private by default:** Zero personal folders are exposed when you pair. Incoming files save neatly to `~/BlueInk Received`.
- **Per-device permissions:** Choose which specific folders and whether Clipboard Sync are enabled for each paired device individually. Guests can never delete your files.
- **Built-in desktop polish:** Signed automatic in-app updates, single-instance window focus, optional Start on Login, and native OS notifications when minimized to the System Tray.

---

## How to Use

### Everyday Users
1. Install **BlueInk** and open it.
2. Click **Pair Device**.
3. On your phone or another laptop, scan the QR code (or visit **[redlineseal.com/blueink](https://redlineseal.com/blueink)** and enter the 6-digit code).
4. Click **Accept** on your computer — you are connected!
5. Send files either way, check **Transfers** to open `BlueInk Received`, or opt into sharing specific folders under **Shared Folders**.

### Developers & Self-Hosters
- Local engine: `crates/blueink-core` and `crates/blueink-daemon` (Rust).
- Desktop shell: `apps/desktop/src-tauri` (Tauri v2 with updater, single-instance, autostart, notifications, and native file pickers).
- UI: `apps/web` (React 19 + TypeScript + Vite).
- Run `blueink relay --port 4320` to self-host your own zero-disk encrypted relay server (`BLUEINK_RELAY_URL` overrides the default endpoint).

### Reviewers (60-Second Verification)
```bash
cd apps/web && npm install && npm run build && cd ../..
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

## License

MIT — see [LICENSE](LICENSE).
