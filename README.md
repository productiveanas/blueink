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

Licensed under the [MIT License](LICENSE-MIT). See [SECURITY.md](SECURITY.md) for responsible disclosure.
