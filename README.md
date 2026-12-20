# BlueInk *(v0.2.0-beta — Secure Local Personal Cloud)*

**Scan one QR code on your computer to browse folders, send files, and share your clipboard between your phone and PC over Wi-Fi — protected by a 6-digit PIN, with zero cloud servers and no monthly fees.**

---

## How to Use BlueInk in 3 Steps

1. **Download & Double-Click on Windows:** Grab `blueink-windows-x64.exe` from the [Releases page](https://github.com/productiveanas/blueink/releases) and run it. BlueInk opens automatically in your browser and shows a **scannable QR code** and a **6-digit pairing PIN**.
2. **Scan Once With Your Phone Camera:** Point your phone camera at the QR code (while on the same Wi-Fi) and tap the link — or type the Wi-Fi URL and enter the 6-digit PIN. Nobody else on the Wi-Fi can access your computer without that QR code or PIN.
3. **Work Across Your Devices Immediately:**
   - **Browse subfolders & download real files** straight from your PC to your phone.
   - **Switch shared folders** (`Documents`, `Desktop`, `Downloads`) directly from your PC.
   - **Send files from phone to PC** straight into `BlueInk-Inbox/` (every upload is BLAKE3 integrity-checked automatically).
   - **Sync your clipboard live** to paste links or notes between devices.
   - **Mount as a Windows Drive (Optional):** Run `net use Z: http://127.0.0.1:4310/dav/` in Command Prompt to browse your shared folder inside File Explorer.

---

## What Works Today vs. What Is Still In Testing

| Capability | Status |
| :--- | :---: |
| Single-file Windows desktop app (`blueink.exe`, **2.24 MiB** / `2,350,071` bytes) | ✅ Works Today |
| Real camera-scannable QR pairing + 6-digit PIN + `HttpOnly` session lock | ✅ Works Today |
| Browse subfolders, switch folders & download PC files over Wi-Fi (path-jail hardened) | ✅ Works Today |
| Send files from phone straight to PC (`BlueInk-Inbox/`, BLAKE3 verified) | ✅ Works Today |
| Live shared clipboard between PC and paired devices (LWW CRDT) | ✅ Works Today |
| Mount shared folder in Windows File Explorer via WebDAV (XML-escaped `PROPFIND`) | ✅ Works Today |
| Core Rust sync engine, daemon security & WASM helpers | ✅ Verified (`11/11` tests, `0` clippy warnings) |
| Native Android & iOS companion apps (`UniFFI`) | 🧪 In Testing |
| Direct Bluetooth / Wi-Fi Direct without a router & remote WAN P2P sync | 🧪 In Testing |

---

## Verified Local Benchmarks (Release Mode)

Measured locally on **Rust 1.100.1** (`--release`, Windows 11) with zero extra benchmarking crates:

- **Core engine (`cargo run --release --example bench_blueink`):**

| Operation | Workload | Elapsed | Throughput |
| :--- | :--- | ---: | ---: |
| BLAKE3 64 KiB chunking | 64 MiB (`1,024` unique chunks) | `60.31 ms` | **`1,061.2 MiB/s`** |
| BLAKE3 chunk verification | 64 MiB (`1,024` chunks) | `99.14 ms` | **`645.5 MiB/s`** |
| Delta resume diff | 95% cached (`52` missing chunks) | **`211.30 µs`** | — |
| Ed25519 pairing ticket sign | 500 tickets | `78.42 µs/op` | **`12,751 ops/s`** |
| Ed25519 pairing ticket verify | 500 tickets | `119.99 µs/op` | **`8,334 ops/s`** |
| Workspace CRDT set + merge | 10,000 updates (256 keys) | `21.07 ms` | **`474,518 ops/s`** |

- **Live HTTP Daemon Loopback Round-Trip (`cargo test --release -p blueink-daemon -- --nocapture`):**
  - **4 MiB upload** (`POST /api/upload`, disk write + BLAKE3 digest): **`75.85 ms` (`52.7 MiB/s`)**
  - **4 MiB download** (`GET /api/download`, byte-for-byte verified): **`28.62 ms` (`139.7 MiB/s`)**
- **Release Binary Size (`cargo build --release --bin blueink`):** **`2,350,071` bytes (`2.24 MiB`)**

*Note on honest measurement:* Throughput varies with host CPU/storage load; an uncontended back-to-back run reached `1,876.9 MiB/s` BLAKE3 chunking and `103.8 MiB/s` loopback upload. Above figures reflect the final verified run after all lint fixes.

---

## Build, Test & Benchmark From Source

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release --example bench_blueink
cargo build --release --bin blueink
./target/release/blueink serve
```

---

## How to Use BlueInk (By Role)

### 1. Everyday Users (Windows, macOS/Linux & Phone/Tablet)
- **Windows:** Double-click `blueink-windows-x64.exe` (opens automatically in your browser), scan the QR code with your phone camera on the same Wi-Fi (or enter the 6-digit PIN), and mount inside File Explorer with:
  ```bat
  net use Z: http://127.0.0.1:4310/dav/
  ```
- **macOS / Linux:** Build or run the binary from Terminal, then open the printed `http://127.0.0.1:4310/` link:
  ```bash
  BLUEINK_DIR=~/Documents ./target/release/blueink serve
  ```
  - **Mount in macOS Finder:** Press `Cmd + K` → enter `http://127.0.0.1:4310/dav/` → **Connect**.
  - **Mount on Linux:** Use `davfs2` (`mount -t davfs http://127.0.0.1:4310/dav/ ~/blueink`) or browse via any file manager supporting `dav://127.0.0.1:4310/dav/`.
- **Phone / Tablet:** After scanning the QR code once, your browser stores an `HttpOnly` session cookie (`30 days`) — browse subfolders, download files, upload photos/docs into `BlueInk-Inbox/`, and sync clipboard text without touching cloud storage.

### 2. Developers / Integrators (Daemon HTTP API & Rust `blueink-core`)

**Pair a remote Wi-Fi device with its 6-digit PIN & interact via `curl`:**
```bash
# 1. Pair using the PIN printed on the host PC (saves HttpOnly cookie to cookies.txt)
curl -i -c cookies.txt -X POST http://<HOST_LAN_IP>:4310/api/pair \
  -H "Content-Type: application/json" \
  -d '{"pin":"123456"}'

# 2. Check status & list files (pass ?sub=FolderName for subfolders)
curl -s -b cookies.txt "http://<HOST_LAN_IP>:4310/api/status"

# 3. Upload a file into BlueInk-Inbox/ (returns BLAKE3 integrity prefix)
curl -s -b cookies.txt -X POST --data-binary @report.pdf \
  "http://<HOST_LAN_IP>:4310/api/upload?name=report.pdf"

# 4. Download it back byte-for-byte
curl -b cookies.txt -o report_copy.pdf \
  "http://<HOST_LAN_IP>:4310/api/download?path=BlueInk-Inbox/report.pdf"

# 5. Update the live shared clipboard (CRDT last-write-wins)
curl -s -b cookies.txt -X POST http://<HOST_LAN_IP>:4310/api/clipboard \
  -H "Content-Type: application/json" \
  -d '{"text":"https://example.com/meeting-notes"}'
```
Unpaired remote requests to `/api/status`, `/api/upload`, `/api/download`, `/api/clipboard`, or `/dav/` immediately return **`401 Unauthorized`**.

**Embed `blueink-core` directly in Rust:**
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
| `BLUEINK_PIN` | Random 6-digit | Pin a fixed 6-digit pairing PIN (must be 6 ASCII digits) |
| `BLUEINK_NO_OPEN` | *(unset)* | Set to `1` to prevent auto-opening the browser on Windows |
| `BLUEINK_SIMULATE_REMOTE` | *(unset)* | Set to `1` to force PIN/cookie auth even on loopback requests |

**Network Note:** Allow inbound TCP `4310` on Private/Home Wi-Fi only (never expose plaintext HTTP `4310` directly to the public internet). End-to-end encrypted WAN P2P transport is listed in the *In Testing* row above.

### 4. Reviewers / Hiring Managers (60-Second Check)
```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release --example bench_blueink
cargo build --release --bin blueink
```
Expected result: `11/11` tests pass (`5` core + `5` daemon + `1` wasm), `0` clippy warnings, `BLUEINK_CORE_BENCHMARK` printed, and `target/release/blueink.exe` at **`2.24 MiB`**.

Licensed under the [MIT License](LICENSE-MIT). See [SECURITY.md](SECURITY.md) for responsible disclosure.
