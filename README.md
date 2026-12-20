# BlueInk *(v0.3.0-beta — Secure Local Personal Cloud)*

**Scan one QR code on your computer to browse folders, send files, preview items in volatile memory, and share your clipboard between your phone and PC over Wi-Fi — protected by a 6-digit PIN with brute-force lockout, persistent paired sessions, zero cloud servers, and no monthly fees.**

---

## How to Use BlueInk in 3 Steps

1. **Download & Double-Click on Windows:** Grab `blueink-windows-x64.exe` from the [Releases page](https://github.com/productiveanas/blueink/releases) and run it. BlueInk opens automatically in your browser and shows a **scannable QR code** and a **6-digit pairing PIN** (5 wrong guesses lock pairing for 60 seconds).
2. **Scan Once With Your Phone Camera:** Point your phone camera at the QR code (while on the same private Wi-Fi) and tap the link — or enter the 6-digit PIN. Pairing survives PC restarts using **BLAKE3-hashed sessions** in `~/.blueink/state.json`. Lost a device? Click **Revoke Paired Devices** on your PC anytime.
3. **Work Across Your Devices Immediately:**
   - **Browse, filter & download real files** straight from your PC to your phone.
   - **Drag & drop uploads** from phone/browser straight into `BlueInk-Inbox/` with a live progress bar and BLAKE3 integrity tag.
   - **Preview files in volatile RAM (`/guest`)** without saving downloads to disk, with WebCrypto `SHA-256` hashing and a 1-click **Wipe RAM & Sign Out** button.
   - **Sync your clipboard live** and **switch shared folders** (`Documents`, `Desktop`, `Downloads`) directly from your PC.
   - **Mount as a Windows Drive (Optional):** Run `net use Z: http://127.0.0.1:4310/dav/` in Command Prompt to browse your shared folder inside File Explorer (fast metadata-only `PROPFIND`).

---

## What Works Today vs. What Is Still In Testing

| Capability | Status |
| :--- | :---: |
| Single-file Windows desktop app (`blueink.exe`, **2.32 MiB** / `2,429,785` bytes) | ✅ Works Today |
| Host-only SVG QR pairing + 6-digit PIN + constant-time check + **5-try / 60s `429` lockout** | ✅ Works Today |
| Persistent pairing across restarts (BLAKE3-hashed tokens) + **Revoke Devices** / **New PIN** / **Sign Out** | ✅ Works Today |
| 100% offline XSS-safe UI (`0` `.innerHTML`, `0` external CDNs) + drag-and-drop upload progress | ✅ Works Today |
| Real PIN-gated volatile-RAM file viewer (`/guest`) with WebCrypto `SHA-256` & 1-click wipe | ✅ Works Today |
| Fast metadata-only, XML-escaped WebDAV mount (`Z:` / Finder `Cmd+K` / `davfs2`) | ✅ Works Today |
| Core Rust sync engine, daemon security & WASM helpers | ✅ Verified (`15/15` tests, `0` clippy warnings) |
| Encrypted `QUIC`/Noise WAN P2P transport & TPM/Secure Enclave key storage | 🧪 In Testing |
| Native Android & iOS companion apps (`UniFFI`) & Tauri desktop shell | 🧪 In Testing |

---

## Verified Local Benchmarks (`v0.3.0-beta`, Release Mode)

Measured locally on **Rust 1.100.1** (`--release`, Windows 11) with zero extra benchmarking crates:

- **Core engine (`cargo run --release --example bench_blueink`):**

| Operation | Workload | Elapsed | Throughput |
| :--- | :--- | ---: | ---: |
| BLAKE3 64 KiB chunking | 64 MiB (`1,024` unique chunks) | `61.69 ms` | **`1,037.5 MiB/s`** |
| BLAKE3 chunk verification | 64 MiB (`1,024` chunks) | `61.97 ms` | **`1,032.8 MiB/s`** |
| Delta resume diff | 95% cached (`52` missing chunks) | **`383.20 µs`** | — |
| Ed25519 pairing ticket sign | 500 tickets | `65.30 µs/op` | **`15,315 ops/s`** |
| Ed25519 pairing ticket verify | 500 tickets | `126.98 µs/op` | **`7,875 ops/s`** |
| Workspace CRDT set + merge | 10,000 updates (256 keys) | `17.24 ms` | **`579,929 ops/s`** |

- **Live HTTP Daemon Loopback Round-Trip (`cargo test --release -p blueink-daemon -- --nocapture`):**
  - **4 MiB upload** (`POST /api/upload`, disk write + BLAKE3 digest): **`148.61 ms` (`26.9 MiB/s`)**
  - **4 MiB download** (`GET /api/download`, byte-for-byte verified): **`49.94 ms` (`80.1 MiB/s`)**
- **Release Binary Size (`cargo build --release --bin blueink`):** **`2,429,785` bytes (`2.32 MiB`)**

*Honest note:* Loopback disk throughput fluctuates with host antivirus/CPU load during compilation; earlier uncontended `v0.2.0-beta` runs recorded `52.7–103.8 MiB/s` upload and `139.7–196.8 MiB/s` download. Above figures reflect the exact final `v0.3.0-beta` verification run.

---

## How to Use BlueInk (By Role)

### 1. Everyday Users (Windows, macOS/Linux & Phone/Tablet)
- **Windows:** Double-click `blueink-windows-x64.exe`, scan the QR code with your phone camera on private Wi-Fi, or mount as a drive via `net use Z: http://127.0.0.1:4310/dav/`.
- **macOS / Linux:** Run `BLUEINK_DIR=~/Documents ./target/release/blueink serve`.
  - **macOS Finder:** `Cmd + K` → `http://127.0.0.1:4310/dav/` → **Connect**.
  - **Linux:** `mount -t davfs http://127.0.0.1:4310/dav/ ~/blueink` or browse `dav://127.0.0.1:4310/dav/`.
- **Borrowed Computer (`/guest`):** Open `/guest`, enter the 6-digit PIN from your host PC, preview files strictly in browser RAM, and click **Wipe RAM & Sign Out** when finished.

### 2. Developers / Integrators (Daemon HTTP API & Rust `blueink-core`)

```bash
# 1. Pair using the 6-digit PIN (5 failures -> 429 Too Many Requests for 60s)
curl -i -c cookies.txt -X POST http://<HOST_LAN_IP>:4310/api/pair \
  -H "Content-Type: application/json" -d '{"pin":"123456"}'

# 2. List folder entries
curl -s -b cookies.txt "http://<HOST_LAN_IP>:4310/api/status"

# 3. Upload & download with BLAKE3 integrity prefix
curl -s -b cookies.txt -X POST --data-binary @report.pdf \
  "http://<HOST_LAN_IP>:4310/api/upload?name=report.pdf"
curl -b cookies.txt -o report_copy.pdf \
  "http://<HOST_LAN_IP>:4310/api/download?path=BlueInk-Inbox/report.pdf"

# 4. Sync live clipboard / sign out / host-only revoke & PIN rotation
curl -s -b cookies.txt -X POST http://<HOST_LAN_IP>:4310/api/clipboard \
  -H "Content-Type: application/json" -d '{"text":"https://example.com"}'
curl -s -b cookies.txt -X POST http://<HOST_LAN_IP>:4310/api/logout
curl -s -X POST http://127.0.0.1:4310/api/pin/rotate
curl -s -X POST http://127.0.0.1:4310/api/sessions/revoke
```

**Embed `blueink-core` in Rust:**
```rust
use blueink_core::{chunker::DEFAULT_CHUNK_SIZE, DeviceIdentity, FileManifest, WorkspaceCrdt};

let id = DeviceIdentity::generate("Workstation");
let ticket = id.create_pairing_ticket("192.168.1.42:4310", 300);
assert!(ticket.verify().is_ok());

let manifest = FileManifest::from_bytes("notes.bin", b"hello offline world", DEFAULT_CHUNK_SIZE);
assert!(manifest.verify_chunk(0, b"hello offline world"));

let mut crdt = WorkspaceCrdt::new();
crdt.set("clipboard", "synced text", 1_700_000_000_000, &id.device_name);
```

### 3. DevOps / Self-Hosters & Power Users

| Environment Variable | Default | Purpose |
| --- | --- | --- |
| `BLUEINK_PORT` | `4310` | TCP port for Web UI, REST API & WebDAV |
| `BLUEINK_DIR` | `~/Documents` | Initial shared root folder jailed against `..` traversal |
| `BLUEINK_STATE_DIR` | `~/.blueink` | Directory holding `state.json` (Ed25519 key + BLAKE3 session hashes) |
| `BLUEINK_PIN` | Random 6-digit | Pin a fixed 6-digit pairing PIN (6 ASCII digits) |
| `BLUEINK_NO_OPEN` | *(unset)* | Set to `1` to skip auto-opening the browser on Windows |
| `BLUEINK_SIMULATE_REMOTE` | *(unset)* | Set to `1` to enforce PIN/cookie auth on loopback requests |

**Security note:** LAN HTTP is plaintext today — allow inbound TCP `4310` on trusted private Wi-Fi only (see [`SECURITY.md`](SECURITY.md)).

### 4. Reviewers / Hiring Managers (60-Second Check)
```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release --example bench_blueink
cargo build --release --bin blueink
```
Expected: `15/15` tests pass (`6` core + `8` daemon + `1` wasm), `0` clippy warnings, `BLUEINK_CORE_BENCHMARK` printed, `blueink.exe` at **`2.32 MiB`**.

---

## Documentation & Licensing

- [`ARCHITECTURE.md`](ARCHITECTURE.md) · [`SECURITY.md`](SECURITY.md) · [`CHANGELOG.md`](CHANGELOG.md) · [`CONTRIBUTING.md`](CONTRIBUTING.md) · [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)
- Dual-licensed under **`MIT OR Apache-2.0`** ([`LICENSE-MIT`](LICENSE-MIT) / [`LICENSE-APACHE`](LICENSE-APACHE)).
