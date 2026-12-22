<p align="center">
  <img src="assets/cover.png" alt="BlueInk — Your personal cloud over Wi-Fi with zero cloud fees" width="100%" />
</p>

# BlueInk *(v0.4.0 — Encrypted Local-First Personal Cloud)*

[![CI](https://github.com/productiveanas/blueink/actions/workflows/ci.yml/badge.svg)](https://github.com/productiveanas/blueink/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-2563EB.svg)](LICENSE)

**Access and share your files across your devices over local Wi-Fi. Windows, Mac, and Linux. Encrypted, offline-first, no cloud fees.**

> **The Problem It Solves:** Cloud drives charge monthly fees and scan your files. Remote desktop apps freeze whenever Wi-Fi drops. Ordinary LAN file-sharing scripts run unencrypted with no resume, no brute-force protection, and wiped pairing on every restart. **BlueInk turns your own PC and phone into a private, encrypted, resumable workspace you control end-to-end.**

---

## Who It Helps
- **Everyday Users:** Browse folders, drag-and-drop large files, preview documents strictly in RAM, and sync your clipboard between phone and PC with zero accounts or subscriptions.
- **Privacy & Security-Conscious Teams:** Pure-Rust TLS 1.3 (`rustls-pure`, post-quantum `X25519MLKEM768` ready), ChaCha20-Poly1305 encrypted state at rest (`state.enc`), constant-time auth, 5-try / 60s PIN lockout, and 100% offline UIs.
- **Developers & Systems Engineers:** Clean 3-crate Rust workspace (`blueink-core`, `blueink-daemon`, `blueink-wasm`) exposing streaming HTTP, `Range: bytes` resume, BLAKE3 delta-chunk endpoints, Read/Write WebDAV, and Ed25519 UDP discovery.

---

## What Works Today vs. What Is Still Planned

| Capability | Status |
| :--- | :---: |
| Single-file Windows / Linux / macOS daemon (`blueink.exe`, **5.85 MiB** pure Rust) | ✅ Works Today |
| Built-in **pure-Rust TLS 1.3** (`BLUEINK_TLS=1` / `--tls`, Ed25519 X.509, `X25519MLKEM768`) | ✅ Works Today |
| **ChaCha20-Poly1305 encrypted `state.enc`** + `0o600` Unix permissions (`master.key` / passphrase) | ✅ Works Today |
| Host-only SVG QR + 6-digit PIN + constant-time check + **5-try / 60s `429` lockout** + revoke/rotate | ✅ Works Today |
| **Multi-GB streaming uploads** (64 KiB chunks, live BLAKE3, atomic rename, configurable `4 GiB` cap) | ✅ Works Today |
| **Streaming downloads with HTTP `Range`** (`206 Partial Content` / `416`) + video seek & resume | ✅ Works Today |
| **BLAKE3 delta-chunk sync API** (`/api/manifest`, `/api/chunk`) | ✅ Works Today |
| **Read/Write WebDAV drive** (`OPTIONS`, `HEAD`, `PROPFIND`, `GET`, `PUT`, `MKCOL`, `DELETE`) | ✅ Works Today |
| **Live Ed25519 UDP LAN peer discovery** + live `PredictiveCacheManager` & `SmartSwitchRouter` | ✅ Works Today |
| 100% offline XSS-safe UI (`0` `.innerHTML`, `0` external CDNs) + real volatile-RAM `/guest` viewer | ✅ Works Today |
| Verified multi-OS build & tests (`0` `ring` / `aws-lc-sys` / `openssl-sys`) | ✅ Verified (`20/20` tests, `0` clippy warnings) |
| Native Android/iOS (`UniFFI`), Tauri shell & hosted public WAN DERP relays | 🧪 Planned |

---

## Verified Local Benchmarks (`v0.4.0`, Release Mode)

Measured locally on **Rust 1.100.1** (`--release`, Windows 11, pure-Rust `rustls-pure` + `rcgen` + `chacha20poly1305`):

- **Core engine (`cargo run --release --example bench_blueink`):**

| Operation | Workload | Elapsed | Throughput |
| :--- | :--- | ---: | ---: |
| BLAKE3 64 KiB chunking | 64 MiB (`1,024` unique chunks) | `107.67 ms` | **`594.4 MiB/s`** |
| BLAKE3 chunk verification | 64 MiB (`1,024` chunks) | `104.81 ms` | **`610.6 MiB/s`** |
| Delta resume diff | 95% cached (`52` missing chunks) | **`302.00 µs`** | — |
| Ed25519 pairing ticket sign | 500 tickets | `118.89 µs/op` | **`8,411 ops/s`** |
| Ed25519 pairing ticket verify | 500 tickets | `211.14 µs/op` | **`4,736 ops/s`** |
| Workspace CRDT set + merge | 10,000 updates (256 keys) | `41.70 ms` | **`239,814 ops/s`** |

- **Live Streaming Daemon Round-Trip (`cargo test --release -p blueink-daemon -- --nocapture`):**
  - **4 MiB streaming upload** (64 KiB TCP→disk + live BLAKE3 + `fsync` + atomic rename): **`1,006.85 ms` (`4.0 MiB/s`)** *(unbuffered `File` writes — adding a `256 KiB` `BufWriter` is an easy next throughput boost)*
  - **4 MiB streaming download** (64 KiB disk→TCP, byte-for-byte verified): **`44.52 ms` (`89.8 MiB/s`)**
- **Release Binary Size (`cargo build --release --bin blueink`):** **`6,139,116` bytes (`5.85 MiB`)** — includes full pure-Rust TLS 1.3 + `ML-KEM` + `P-256`/`P-384` + `AES-GCM` + `ChaCha20-Poly1305` + `Ed25519` + `X.509` + `BLAKE3` + QR SVG + streaming WebDAV.
- **Embedded Zero-Dependency UI (`desktop.html` + `guest.html`):** **`48,642` bytes (`47.5 KiB`)** (`desktop.html` `33,814 B` + `guest.html` `14,828 B` — only `+6.5 KiB` over the previous UI, CI-guarded at `≤ 64 KiB` UI and `≤ 7.0 MiB` release binary).
- **Pure-Rust Audit (`cargo tree -p blueink-daemon`):** `0` `ring` / `aws-lc-sys` / `openssl-sys` dependencies.

---

## 3-Path How to Access BlueInk

| Path | Best For | Command / Steps |
| :--- | :--- | :--- |
| **1. Prebuilt Single-File Binary** | Everyday users (zero Rust or runtime deps) | Download `blueink-windows-x64.exe`, `blueink-linux-x64`, or `blueink-macos-arm64` from [GitHub Releases](https://github.com/productiveanas/blueink/releases) and launch (add `--tls` for built-in HTTPS). |
| **2. Build & Run from Source** | Developers & reviewers | `cargo run --release --bin blueink` (opens `http://127.0.0.1:4310` with zero external packages). |
| **3. Phone & Borrowed Laptop over LAN** | Instant cross-device access | Scan the QR code inside the pairing dialog to open `/` (Personal Cloud Finder), open **`/guest`** on a borrowed laptop for the volatile-RAM viewer, or mount `/dav/` via OS-tabbed WebDAV commands (`Windows`, `macOS`, `Linux`). |

---

## How to Use BlueInk (By Role)

### 1. Everyday Users (Windows, macOS, Linux & Phone)
1. **Start BlueInk:** Download `blueink-windows-x64.exe`, `blueink-linux-x64`, or `blueink-macos-arm64` from the [Releases page](https://github.com/productiveanas/blueink/releases) and run it (add `--tls` or `BLUEINK_TLS=1` to enable built-in HTTPS/TLS 1.3).
2. **Pair Once:** Scan the QR code shown on your PC with your phone camera (same private Wi-Fi) or enter the 6-digit PIN. Pairing survives PC restarts inside encrypted `~/.blueink/state.enc`. Click **Revoke Paired Devices** anytime if a device is lost.
3. **Move & Preview Files:**
   - Drag & drop files (up to `4 GiB` by default) into the upload box — live progress bar + automatic BLAKE3 integrity tag.
   - Filter folders instantly, switch between `Documents`/`Desktop`/`Downloads`, and sync your clipboard live.
   - Open **`/guest`** on a borrowed laptop, enter the 6-digit PIN, preview text/images directly in browser RAM, and click **Wipe RAM & Sign Out** when done.
4. **Mount as a Read/Write Drive:**
   - **Windows Command Prompt:** `net use Z: http://127.0.0.1:4310/dav/`
   - **macOS Finder:** `Cmd + K` → `http://127.0.0.1:4310/dav/` → **Connect**
   - **Linux (`davfs2`):** `mount -t davfs http://127.0.0.1:4310/dav/ ~/blueink`

### 2. Developers / Integrators (HTTP, Streaming `Range`, BLAKE3 Delta, WebDAV R/W & Rust SDK)

```bash
# 1. Pair using the 6-digit PIN (5 failures -> 429 Too Many Requests for 60s)
curl -i -c cookies.txt -X POST http://<HOST_LAN_IP>:4310/api/pair \
  -H "Content-Type: application/json" -d '{"pin":"123456"}'

# 2. Stream an upload (constant RAM, live BLAKE3 hash) & download a byte range (206 Partial Content)
curl -s -b cookies.txt -X POST --data-binary @video.mp4 \
  "http://<HOST_LAN_IP>:4310/api/upload?name=video.mp4"
curl -i -b cookies.txt -H "Range: bytes=0-65535" \
  "http://<HOST_LAN_IP>:4310/api/download?path=BlueInk-Inbox/video.mp4" -o first_chunk.bin

# 3. Content-addressed BLAKE3 delta-chunk manifest & single chunk fetch
curl -s -b cookies.txt "http://<HOST_LAN_IP>:4310/api/manifest?path=BlueInk-Inbox/video.mp4"
curl -D - -b cookies.txt "http://<HOST_LAN_IP>:4310/api/chunk?path=BlueInk-Inbox/video.mp4&index=0" -o chunk0.bin

# 4. Read/Write WebDAV operations (jailed inside shared folder)
curl -i -b cookies.txt -X MKCOL "http://<HOST_LAN_IP>:4310/dav/projects"
curl -i -b cookies.txt -X PUT --data-binary @notes.txt "http://<HOST_LAN_IP>:4310/dav/projects/notes.txt"
curl -I -b cookies.txt "http://<HOST_LAN_IP>:4310/dav/projects/notes.txt"
curl -i -b cookies.txt -X DELETE "http://<HOST_LAN_IP>:4310/dav/projects/notes.txt"

# 5. Live clipboard, status (includes discovered peers, hotFiles, tlsFingerprint) & security actions
curl -s -b cookies.txt "http://<HOST_LAN_IP>:4310/api/status"
curl -s -b cookies.txt -X POST http://<HOST_LAN_IP>:4310/api/logout
curl -s -X POST http://127.0.0.1:4310/api/pin/rotate
curl -s -X POST http://127.0.0.1:4310/api/sessions/revoke
```

**Embed `blueink-core` directly in Rust:**
```rust
use blueink_core::{chunker::DEFAULT_CHUNK_SIZE, DeviceIdentity, FileManifest, WorkspaceCrdt};

let id = DeviceIdentity::generate("Workstation");
let sig = id.sign_bytes(b"hello peer");
assert!(DeviceIdentity::verify_bytes(&id.public_key_hex(), b"hello peer", &hex::encode(sig)));

let manifest = FileManifest::from_bytes("notes.bin", b"hello offline world", DEFAULT_CHUNK_SIZE);
assert!(manifest.verify_chunk(0, b"hello offline world"));

let mut crdt = WorkspaceCrdt::new();
crdt.set("clipboard", "synced text", 1_700_000_000_000, &id.device_name);
```

### 3. DevOps / Self-Hosters & Power Users

| Environment Variable | Default | Purpose |
| --- | --- | --- |
| `BLUEINK_PORT` | `4310` | TCP port for Web UI, REST API & WebDAV |
| `BLUEINK_TLS` | `0` | Set to `1` (or pass `--tls`) for built-in pure-Rust **TLS 1.3** (`https://`) |
| `BLUEINK_DIR` | `~/Documents` | Shared root folder jailed against `..` traversal |
| `BLUEINK_STATE_DIR` | `~/.blueink` | Directory storing encrypted `state.enc` + `master.key` (`0o600` on Unix) |
| `BLUEINK_KEY_PASSPHRASE` | *(unset)* | Derive AEAD master key via BLAKE3 KDF instead of saving `master.key` |
| `BLUEINK_MAX_UPLOAD_MB` | `4096` | Streaming upload cap in MiB (`413 Payload Too Large` above cap) |
| `BLUEINK_DISCOVERY_PORT` | `4311` | UDP port for Ed25519-signed LAN peer discovery beacons |
| `BLUEINK_PIN` | Random 6-digit | Pin a fixed 6-digit pairing PIN (6 ASCII digits) |
| `BLUEINK_NO_OPEN` | *(unset)* | Set to `1` to skip auto-opening the browser on Windows |
| `BLUEINK_SIMULATE_REMOTE` | *(unset)* | Set to `1` to enforce PIN/cookie auth on loopback requests |

**Notes:** On default HTTP mode (`BLUEINK_TLS=0`), use only on trusted private Wi-Fi. Turn on `BLUEINK_TLS=1` for encrypted LAN HTTPS; check the displayed cert fingerprint beside the QR code. Note `.cargo/config.toml` automatically sets `getrandom_backend="windows_legacy"` for contributors building on `windows-gnu`.

### 4. Reviewers / Hiring Managers (60-Second Check)
```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release --example bench_blueink
cargo build --release --bin blueink
```
Expected: `0` clippy warnings, **`20/20` tests pass** (`6` core + `13` daemon + `1` wasm, incl. live pure-Rust TLS 1.3 handshake, ChaCha20-Poly1305 tamper test, HTTP `Range` `206`/`416`, Read/Write WebDAV, and BLAKE3 delta-chunk fetch), `BLUEINK_CORE_BENCHMARK` printed, embedded UI **`47.5 KiB`** (`≤ 64 KiB` CI gate), `blueink.exe` at **`5.85 MiB`** (`≤ 7.0 MiB` CI gate).

---

## Documentation & Licensing

- [`ARCHITECTURE.md`](ARCHITECTURE.md) · [`SECURITY.md`](SECURITY.md) · [`CHANGELOG.md`](CHANGELOG.md) · [`CONTRIBUTING.md`](CONTRIBUTING.md) · [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)
- Licensed under the **MIT License** ([`LICENSE`](LICENSE)).
