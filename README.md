<p align="center">
  <img src="assets/logo-wordmark-light.svg" alt="BlueInk — Local-first personal cloud" width="320" />
</p>

Access and share your files and folders across your laptop and phone over local Wi-Fi. Windows, Mac, and Linux. Encrypted, offline-first, no cloud fees.

---

## Why BlueInk Exists

Cloud drives charge monthly fees, eat mobile data, and force a 2 GB video sitting two meters away to travel across an ocean and back. Basic LAN sharing tools force you to hunt for a raw executable, stare at a black terminal window, type ugly numbers like `http://172.25.106.150:4310`, and expose your entire `Documents` folder.

**BlueInk v1.0 fixes all of that:**

- **Native Desktop App First:** Real Windows installer (`.exe` / `.msi`), Start Menu & Desktop icon, System Tray background mode, native folder picker, and zero black command-line window.
- **Human-Friendly Local Addresses (`imonline.local`):** Everyday rotating words (`imonline`, `senditover`, `readytopair`, `dropitnow`) with 1-click Shuffle, custom words, and clean port `80` binding (automatic fallback to `:4310` if occupied) — plus **Connect by Word** inside the app.
- **Real Wi-Fi Detection & Firewall Fix:** Automatically skips virtual WSL/Hyper-V/Docker adapters (`172.25.x.x`) so phones and laptops always receive your real physical Wi-Fi address (`192.168.x.x`), with an Adapter Switcher and automatic Windows Firewall allow rule.
- **Laptop ↔ Laptop & Mobile ↔ Laptop:** Nearby devices appear automatically over signed LAN discovery + mDNS. Zero QR code needed between computers — just click **Connect** and tap **Accept** (or use QR / 6-digit PIN for phones).
- **Opt-In Anywhere / Public Wi-Fi Mode:** Offline local Wi-Fi is the default. When on strict campus/hotel Wi-Fi (AP Client Isolation) or mobile data, toggle on **Anywhere Mode** for a two-word room (`imonline-mango`) protected by end-to-end `X25519 + ChaCha20-Poly1305` encryption through a zero-disk blind relay (`blueink relay`).
- **Selective Shared Spaces & Full Folder Transfers:** Never exposes your raw `Documents` folder by default. Create named spaces with exact permissions (**View Only RAM Mode**, **View & Download**, **Two-Way Drop**), share scoped `/s/:code` links with optional PIN/expiry, drag-and-drop nested folders, download full folders as ZIPs, and preview images, PDFs, videos, audio, and code inline.

---

## How to Use (By Role)

### 1. Everyday Users (Desktop & Mobile — Recommended)

1. **Install BlueInk Desktop** *(Primary Download)*: Download the latest Windows installer (`BlueInk_1.0.0_x64-setup.exe` or `.msi`), macOS `.dmg`, or Linux `.AppImage` from **GitHub Releases**.
   - On Windows, the installer creates Start Menu / Desktop icons and automatically adds the Private Wi-Fi Firewall rule.
2. **Launch BlueInk:** It opens cleanly in its own native window and stays quietly in your **System Tray** when closed (no black Command Prompt window).
3. **Choose What to Share:** BlueInk starts with one safe empty space (`~/BlueInk Shared`). Click **+** next to **Shared Spaces** to add any specific folder and choose **View Only (RAM)**, **View & Download**, or **Two-Way Drop**.
4. **Connect Another Computer or Phone:**
   - **Laptop ↔ Laptop:** Open BlueInk on both laptops on the same Wi-Fi → click the other computer under **Nearby Devices** (or type its single word like `imonline` in **Connect by Word**) → tap **Accept**.
   - **Phone ↔ Laptop:** Click **Pair Phone / Guest** and scan the QR code, **or** open your phone browser to `http://imonline.local` (fallback Wi-Fi IP shown underneath) and enter the 6-digit PIN or request approval.
   - **Strict Campus / Hotel Wi-Fi or 4G/5G:** Toggle **Anywhere Mode** under **Nearby Devices**, share the 2-word code (`imonline-mango`), and approve the incoming request.
5. **Send Files & Entire Folders:** Drag and drop files or entire nested folders anywhere onto the window — open **Transfers** to watch live per-file and total progress, speed, ETA, Pause/Resume, and **BLAKE3 Verified** integrity badges.

### 2. Developers & Integrators

All desktop and guest browser actions are backed by clean HTTP endpoints served directly from the local BlueInk daemon (`http://127.0.0.1:4310` or port `80` when free):

```bash
# Public identity & phrase probe (used by Connect by Word)
curl -s http://127.0.0.1:4310/api/hello

# List detected physical Wi-Fi/Ethernet adapters (virtual WSL/Docker flagged)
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

# Upload a file into a nested folder path (streams BLAKE3 hash in constant memory)
curl -s -X POST "http://127.0.0.1:4310/api/upload?space=space_main&relPath=ProjectA/sub/notes.txt" \
  --data-binary "@notes.txt"

# Download an entire folder as a ZIP archive
curl -s -o ProjectA.zip "http://127.0.0.1:4310/api/download/zip?space=space_main&path=ProjectA"
```

### 3. DevOps / Self-Hosters (Optional Headless CLI & Blind Relay Server)

The optional `blueink` CLI binary runs headless on Linux servers/Docker — including the zero-disk **Anywhere Mode blind relay**:

```bash
# Run headless local file server on a fixed port without opening a browser
./blueink --port 4310 --no-browser

# Run your own zero-disk E2E encrypted blind relay server (`X25519 + ChaCha20-Poly1305`)
./blueink relay --port 4320
```

| Environment Variable | Default | Purpose |
| :--- | :--- | :--- |
| `BLUEINK_PORT` | Auto (`80` → `4310`) | Force a specific HTTP bind port |
| `BLUEINK_DIR` | `~/BlueInk Shared` | Default folder for the initial Shared Space |
| `BLUEINK_STATE_DIR` | `~/.blueink` | Directory for encrypted `state.enc` & `master.key` |
| `BLUEINK_PHRASE` | Random everyday word | Initial 1-word mDNS `.local` phrase |
| `BLUEINK_RELAY_URL` | `https://blueink.redlineseal.com` | Blind relay endpoint for opt-in Anywhere Mode |
| `BLUEINK_TLS` | `0` | Enable built-in pure-Rust TLS 1.3 (`1` to enable) |
| `BLUEINK_MAX_UPLOAD_MB` | `4096` | Per-file streaming upload cap (4 GiB default) |

### 4. Reviewers & Hiring Managers (60-Second Verification)

```bash
# 1. Build the unified React 19 + TypeScript + Vite UI (embedded into Rust)
cd apps/web && npm install && npm run build && cd ../..

# 2. Run all Rust unit & integration tests (core, crypto, NIC filter, mDNS, relay, folder ZIP, consent)
cargo test --workspace

# 3. Verify zero clippy warnings across the workspace
cargo clippy --workspace --all-targets -- -D warnings

# 4. Run the release BLAKE3 delta-chunking benchmark
cargo run --release --example bench_blueink
```

---

## Works Today vs. Planned / In Progress

| Capability | Status |
| :--- | :--- |
| Custom vector logo + multi-size `.ico`, Tray & PWA icons | ✅ Works Today |
| Physical NIC enumeration (skips WSL/Hyper-V/Docker) + Adapter Switcher + Windows Firewall helper | ✅ Works Today |
| 1-word mDNS `.local` naming (`imonline.local`) + Shuffle + Custom + Port `80` → `4310` auto-bind | ✅ Works Today |
| Signed Ed25519 LAN discovery + Connect by Word + AirDrop-style Accept/Decline consent | ✅ Works Today |
| Named Shared Spaces (`view_only` / `read_download` / `drop_two_way`) + Scoped `/s/:code` links | ✅ Works Today |
| Nested folder upload, streaming folder ZIP download, inline thumbnails, Image/PDF/Video/Audio/Code previews | ✅ Works Today |
| Unified React 19 + Vite UI + Installable Mobile PWA + Tauri v2 Desktop App & NSIS/MSI Installer config | ✅ Works Today |
| Zero-disk E2E encrypted `X25519 + ChaCha20-Poly1305` `blueink relay` server + Anywhere Mode UI controls | ✅ Works Today *(self-hostable; public hosted `blueink.redlineseal.com` relay deployment pending container host)* |
| Native iOS / Android store builds (UniFFI bridge) | ⬜ Planned *(installable Mobile PWA works today on iOS & Android)* |

---

## Architecture Overview

- **`crates/blueink-core`:** Ed25519 device identity, BLAKE3 delta chunker, CRDT clipboard state, Smart-Switch transport router, human-friendly phrase generators, and `X25519 + ChaCha20-Poly1305` E2E relay framing.
- **`crates/blueink-daemon`:** Multi-NIC physical interface engine (`if-addrs`), RFC 6762 mDNS responder/browser (`mdns-sd`), signed UDP discovery across all physical subnets, Named Shared Spaces, scoped `/s/:code` links, streaming folder ZIPs (`zip`), thumbnailer (`image`), WebDAV server, zero-disk `blueink relay` server, and embedded web UI (`rust-embed`).
- **`apps/web`:** React 19 + TypeScript + Vite 3-pane desktop & mobile-first PWA using native `<dialog closedby="any">`, CSS `light-dark()` theming, self-hosted `Plus Jakarta Sans` + `JetBrains Mono`, and zero raw `innerHTML`.
- **`apps/desktop/src-tauri`:** Primary Tauri v2 native desktop shell with `windows_subsystem = "windows"`, System Tray menu, native OS folder picker (`tauri-plugin-dialog`), and Windows NSIS installer hooks that add the Private Wi-Fi Firewall rule automatically.

## License

MIT — see [LICENSE](LICENSE).
