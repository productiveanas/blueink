<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-wordmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-wordmark-light.svg" />
    <img src="assets/logo-wordmark-dark.svg" alt="BlueInk" width="300" />
  </picture>
</p>

<p align="center">
  <strong>Send files, share folders, and sync your clipboard across your devices.</strong><br />
  Works on Windows, macOS, Linux, iOS, and Android — with or without installing an app. Encrypted, private, and free.
</p>

<p align="center">
  <a href="https://github.com/productiveanas/blueink/releases/latest">
    <img src="https://img.shields.io/badge/Download_Latest-Windows_%C2%B7_macOS_%C2%B7_Linux-2563EB?style=for-the-badge" alt="Download Latest Release" />
  </a>
  &nbsp;
  <a href="https://github.com/productiveanas/blueink/releases/tag/v1.3.0">
    <img src="https://img.shields.io/badge/Release-v1.3.0-0F172A?style=for-the-badge" alt="Release v1.3.0" />
  </a>
  &nbsp;
  <a href="https://redlineseal.com/blueink">
    <img src="https://img.shields.io/badge/Open_Web_App-redlineseal.com%2Fblueink-10B981?style=for-the-badge" alt="Open Web App" />
  </a>
</p>

---

## Download & Install

Grab the latest build directly from **[BlueInk Releases](https://github.com/productiveanas/blueink/releases/latest)**:

| Platform | Download | Notes |
| :--- | :--- | :--- |
| **Windows 10 / 11 (x64)** | `BlueInk_1.3.0_x64-setup.exe` or `.msi` | Signed in-app auto-updates, System Tray mode, native notifications, and Wi-Fi firewall setup. |
| **macOS 14+ (Apple Silicon)** | `BlueInk_1.3.0_aarch64.dmg` | Drag **BlueInk** into **Applications**. Includes signed automatic updates. |
| **Linux (x64)** | `BlueInk_1.3.0_amd64.AppImage` or `.deb` | Run directly or install via `.deb`. |
| **Phone / Tablet / Any Browser** | No install required | Open **[redlineseal.com/blueink](https://redlineseal.com/blueink)** (or choose **Add to Home Screen** on mobile). |

*Already running `v1.1.0` or `v1.2.0`? Open **Settings → Check → Update & Restart** to upgrade inside the app.*

---

## Three Ways to Share

1. **Desktop App ↔ Phone or Browser** — Install BlueInk on your PC or Mac, click **Pair Device**, and scan the QR code (or type the 6-digit code at **[redlineseal.com/blueink](https://redlineseal.com/blueink)**).
   - **Any Network (Default):** Works over mobile data, office Wi-Fi, or different cities with end-to-end encryption.
   - **Same Wi-Fi (Offline LAN):** Transfer multi-GB files directly over local Wi-Fi without touching the internet.
2. **Zero-Install Browser ↔ Browser (No App on Either Device)** — Open **[redlineseal.com/blueink](https://redlineseal.com/blueink)** on **both** devices (PC ↔ PC, Phone ↔ Phone, or PC ↔ Phone). One device chooses **Share from This Browser** to get a 6-digit code and QR code; the other enters the code, both click **Accept**, and you can send files and clipboard text with end-to-end encryption — nothing to install anywhere.
3. **Installable Mobile Web App (Home Screen)** — On Android Chrome, tap **Install on Home Screen** when prompted. On iPhone/iPad Safari, tap **Share → Add to Home Screen** for a full-screen app icon.

---

## What It Does

- **Nearby on this Wi-Fi (PC ↔ PC):** Other computers running BlueInk on the same Wi-Fi show up automatically — click **Connect**, then **Accept**.
- **Near-Field Sound Pairing:** Bring a phone near your PC (or another phone), tap **Broadcast Nearby Sound** on one and **Detect Nearby** on the other to pair via a 1-second CRC-checked near-silent tone (or **Soft Chime** fallback). Works even on separate Wi-Fi / 4G networks.
- **NFC Sticker Tap Link (Optional):** Turn on **NFC Sticker / Tap Link** in **Settings**, write the link to a cheap NTAG213 sticker on your laptop, and tap any modern iPhone or Android to open BlueInk and request approval instantly. Rotate the link anytime.
- **One persistent identity per device:** Refreshing or reconnecting updates your existing device card cleanly — never creating duplicates — and remembers your custom device name and permissions.
- **Dedicated PC Clipboard workspace:** Paste, send, browse synced clipboard history, open shared links, and toggle clipboard sync per device in one click.
- **Private by default:** Zero personal folders are exposed when you pair. Incoming files save neatly to `~/BlueInk Received`. Guests can never delete your files.
- **Per-device permissions & rename:** Rename any paired device (e.g., from a hardware model code to "My Phone"), toggle clipboard sync, and grant specific folders individually.
- **Two-way transfers & history:** Send files either way, see pending outgoing counts, open `BlueInk Received` directly, and clear history when done.
- **Zero-install browser rooms:** Share encrypted files and clipboard text directly between two browsers when neither device has BlueInk installed.

---

## How to Use (By Role)

### Everyday Users
1. **PC + Phone:** Open BlueInk on your computer → click **Pair Device** → scan the QR code (or open **[redlineseal.com/blueink](https://redlineseal.com/blueink)** and enter the 6-digit code) → click **Accept**.
2. **No Install on Either Device:** Open **[redlineseal.com/blueink](https://redlineseal.com/blueink)** on both devices. Tap **Share from This Browser** on Device A, then **Join a Device** with the 6-digit code on Device B.
3. **Clipboard & Folders:** Use the **Clipboard** tab on PC to send/copy text anytime. Opt into sharing specific folders under **Shared Folders**.

### Developers & Self-Hosters
- Local engine: `crates/blueink-core` and `crates/blueink-daemon` (Rust).
- Desktop shell: `apps/desktop/src-tauri` (Tauri v2 with signed updater, single-instance, autostart, notifications, and native file pickers).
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
