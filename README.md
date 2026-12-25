<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-wordmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-wordmark-light.svg" />
    <img src="assets/logo-wordmark-dark.svg" alt="BlueInk — Local-first personal cloud" width="320" />
  </picture>
</p>

<p align="center">
  <strong>Access and share your files and folders across your devices over local Wi-Fi.</strong><br />
  Windows, macOS, and Linux. Encrypted, offline-first, no cloud fees.
</p>

<p align="center">
  <a href="https://github.com/productiveanas/blueink/releases/latest">
    <img src="https://img.shields.io/badge/Download_Latest-Windows_%C2%B7_macOS_%C2%B7_Linux-2563EB?style=for-the-badge" alt="Download Latest Release" />
  </a>
  &nbsp;
  <a href="https://github.com/productiveanas/blueink/releases/tag/v1.0.1">
    <img src="https://img.shields.io/badge/Release-v1.0.1-0F172A?style=for-the-badge" alt="Release v1.0.1" />
  </a>
  &nbsp;
  <a href="https://anas.redlineseal.com">
    <img src="https://img.shields.io/badge/Portfolio-Live-10B981?style=for-the-badge" alt="Portfolio" />
  </a>
</p>

<p align="center">
  <img src="assets/preview-desktop.png" alt="BlueInk v1.0 Desktop Workspace" width="76%" />
  &nbsp;
  <img src="assets/preview-mobile.png" alt="BlueInk v1.0 Mobile Companion PWA" width="20%" />
</p>

---

## Download & Install

Grab the latest build directly from **[BlueInk Releases (Latest)](https://github.com/productiveanas/blueink/releases/latest)**:

| Platform | Recommended Download | Notes |
| :--- | :--- | :--- |
| **Windows 10 / 11 (x64)** | `BlueInk_1.0.1_x64-setup.exe` or `.msi` | Creates Start Menu/Desktop shortcuts, System Tray mode, zero console flashing, and Private + Public Wi-Fi Firewall rules. *(Not yet code-signed — if SmartScreen warns, click **More info → Run anyway**.)* |
| **macOS 14+ (Apple Silicon)** | `BlueInk_1.0.1_aarch64.dmg` | Drag **BlueInk** into **Applications**. *(Unsigned preview — right-click → **Open** on first launch.)* |
| **Linux (x64)** | `BlueInk_1.0.1_amd64.AppImage` or `.deb` | Make AppImage executable (`chmod +x *.AppImage`) or install the `.deb` package. |
| **Phone / Tablet (iOS & Android)** | Zero install (Browser / PWA) | On local Wi-Fi: scan the QR code or open the IP/`imonline.local` address. Over 4G/5G/public Wi-Fi: open **[redlineseal.com/blueink](https://redlineseal.com/blueink)** and enter your 2-word Anywhere code. |
| **Headless Server / Docker** | `blueink-cli-*` binaries on [Releases](https://github.com/productiveanas/blueink/releases/latest) | Optional CLI daemon and zero-disk E2E blind relay (`blueink relay --port 4320`). |

---

## What It Does

- **Runs like a real desktop app:** Opens cleanly in its own native window with **zero black terminal window** and minimizes quietly to your System Tray when closed.
- **No ugly IP addresses or ports:** Advertises rotating everyday local names like `imonline.local` or `senditover.local` (with 1-click Shuffle, custom words, and **Connect by Word**), automatically preferring port `80` with silent fallback to `:4310`.
- **Finds your real Wi-Fi network:** Automatically skips virtual WSL, Hyper-V, VirtualBox (`192.168.56.x`), Docker, and VPN switches, plus includes an **Adapter Switcher** and **Windows Firewall** helper.
- **Seamless across every device:** Laptop ↔ Laptop discovery needs zero QR codes — just click the nearby device and tap **Accept**. Phones pair with a camera QR scan, 6-digit PIN, or 1-tap approval.
- **Works even on strict campus/hotel Wi-Fi or 4G/5G:** Local Wi-Fi (offline) is the default. Toggle on **Anywhere Mode** to register a live two-word room (`catchthis-meadow`) protected by end-to-end `X25519 + ChaCha20-Poly1305` encryption through a zero-disk blind relay (`https://api.redlineseal.com`), and connect from any phone or laptop browser at **[redlineseal.com/blueink](https://redlineseal.com/blueink)** (or scan the inline QR code).
- **Selective sharing & full folder transfers:** Never dumps your raw `Documents` folder by default. Create named **Shared Spaces** (**View Only RAM**, **View & Download**, **Two-Way Drop**), share expiring PIN-protected `/s/:code` links, drag-and-drop nested folders, download folders as ZIPs, and preview images, PDFs, videos, audio, and code inline with **BLAKE3 Verified** integrity badges.

---

## How to Use (By Role)

### Everyday Users
1. Install **BlueInk** from **[Releases](https://github.com/productiveanas/blueink/releases/latest)** and open it.
2. BlueInk starts with one safe empty space (`~/BlueInk Shared`). Click **+** next to **Shared Spaces** to add any specific folder and choose guest permissions.
3. On another laptop, open BlueInk on the same Wi-Fi → click your computer in **Nearby Devices** (or type its single word in **Connect by Word**) → tap **Accept**.
4. On a phone on the **same Wi-Fi**, click **Pair Phone / Guest** to scan the QR code (direct IP fallback works reliably on Android & iOS) — or visit `http://imonline.local`. If Windows blocks the first connection, click **Allow Firewall** once inside **Wi-Fi Adapters & Firewall**.
5. On a **phone hotspot, campus Wi-Fi, 4G/5G, or another city**, open **Devices**, toggle **Anywhere Mode** ON, and scan the QR code or visit **[redlineseal.com/blueink](https://redlineseal.com/blueink)** with the 2-word code. Click **Accept** on your computer to start browsing and sending files end-to-end encrypted.
6. Drag and drop files or entire folders anywhere into the window to watch live progress, speed, ETA, and **BLAKE3 Verified** checks inside **Transfers**.

### Developers & Integrators

```bash
# Public identity & phrase probe (used by Connect by Word)
curl -s http://127.0.0.1:4310/api/hello

# List detected physical Wi-Fi/Ethernet adapters (virtual switches flagged)
curl -s http://127.0.0.1:4310/api/network

# Rotate friendly 1-word local phrase (re-registers mDNS + UDP beacons)
curl -s -X POST http://127.0.0.1:4310/api/phrase/shuffle

# Resolve a nearby device by single word
curl -s -X POST http://127.0.0.1:4310/api/connect/word \
  -H "Content-Type: application/json" \
  -d '{"word":"imonline"}'

# Create a scoped, PIN-protected share link expiring in 24 hours
curl -s -X POST http://127.0.0.1:4310/api/share-links \
  -H "Content-Type: application/json" \
  -d '{"spaceId":"space_main","relPath":"ProjectA","permission":"read_download","pin":"482910","expiresIn":"24h"}'

# Stream a file into a nested folder path (live BLAKE3 verification)
curl -s -X POST "http://127.0.0.1:4310/api/upload?space=space_main&relPath=ProjectA/sub/notes.txt" \
  --data-binary "@notes.txt"

# Download an entire folder as a ZIP archive
curl -s -o ProjectA.zip "http://127.0.0.1:4310/api/download/zip?space=space_main&path=ProjectA"
```

### DevOps / Self-Hosters (Optional CLI & Blind Relay)

```bash
# Headless local file server without opening a browser
./blueink --port 4310 --no-browser

# Self-host your own zero-disk E2E encrypted blind relay (`X25519 + ChaCha20-Poly1305`)
./blueink relay --port 4320
```

| Environment Variable | Default | Purpose |
| :--- | :--- | :--- |
| `BLUEINK_PORT` | Auto (`80` → `4310`) | Force a specific HTTP bind port |
| `BLUEINK_DIR` | `~/BlueInk Shared` | Default folder for the initial Shared Space |
| `BLUEINK_STATE_DIR` | `~/.blueink` | Directory for encrypted `state.enc` & `master.key` |
| `BLUEINK_PHRASE` | Random everyday word | Initial 1-word mDNS `.local` phrase |
| `BLUEINK_RELAY_URL` | `https://api.redlineseal.com` | Blind relay endpoint for opt-in Anywhere Mode |
| `BLUEINK_TLS` | `0` | Enable built-in pure-Rust TLS 1.3 (`1` to enable) |
| `BLUEINK_MAX_UPLOAD_MB` | `4096` | Per-file streaming upload cap (4 GiB default) |

### Reviewers & Hiring Managers (60-Second Verification)

```bash
cd apps/web && npm install && npm run build && cd ../..
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release --example bench_blueink
```

---

## Architecture

- **`crates/blueink-core`:** Ed25519 identity, BLAKE3 delta chunker, CRDT clipboard, phrase generators, and `X25519 + ChaCha20-Poly1305` E2E relay framing.
- **`crates/blueink-daemon`:** Physical NIC enumeration (`if-addrs`), RFC 6762 mDNS (`mdns-sd`), multi-subnet UDP beacons, Named Shared Spaces, scoped `/s/:code` links, streaming ZIPs (`zip`), thumbnails (`image`), WebDAV, zero-disk `blueink relay`, and embedded web bundle (`rust-embed`).
- **`apps/web`:** React 19 + TypeScript + Vite desktop & mobile PWA with native `<dialog>`, CSS `light-dark()` theming, and bundled `Plus Jakarta Sans` + `JetBrains Mono` fonts.
- **`apps/desktop/src-tauri`:** Native Tauri v2 shell with System Tray, native folder picker, and Windows NSIS firewall hooks.

## License

MIT — see [LICENSE](LICENSE).
