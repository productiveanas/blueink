# BlueInk *(v0.2.0-beta — Secure Local Personal Cloud)*

**Scan one QR code on your computer to browse folders, send files, and share your clipboard between your phone and PC over Wi-Fi — protected by a 6-digit PIN, with zero cloud servers and no monthly fees.**

---

## How to Use BlueInk in 3 Steps

1. **Download & Double-Click on Windows:** Grab `blueink-windows-x64.exe` from the [Releases page](https://github.com/productiveanas/blueink/releases) and run it. BlueInk opens automatically in your browser and shows a **scannable QR code** and a **6-digit pairing PIN**.
2. **Scan Once With Your Phone Camera:** Point your phone camera at the QR code (while on the same Wi-Fi) and tap the link — or type the Wi-Fi URL and enter the 6-digit PIN. Nobody else on the Wi-Fi can access your computer without that QR code or PIN.
3. **Work Across Your Devices Immediately:**
   - **Browse subfolders & download real files** straight from your PC to your phone.
   - **Switch shared folders** (`Documents`, `Desktop`, `Downloads`) directly from your PC.
   - **Send files from phone to PC** straight into `BlueInk-Inbox/` (every upload is integrity-checked automatically).
   - **Sync your clipboard live** to paste links or notes between devices.
   - **Mount as a Windows Drive (Optional):** Run `net use Z: http://127.0.0.1:4310/dav/` in Command Prompt to browse your shared folder inside File Explorer.

---

## What Works Today vs. What Is Still In Testing

| Capability | Status |
| :--- | :---: |
| Single-file Windows desktop app (`blueink-windows-x64.exe`, 2.3 MB) | ✅ Works Today |
| Real camera-scannable QR pairing + 6-digit PIN + `HttpOnly` session lock | ✅ Works Today |
| Browse subfolders, switch folders & download PC files over Wi-Fi | ✅ Works Today |
| Send files from phone straight to PC (`BlueInk-Inbox/`, BLAKE3 verified) | ✅ Works Today |
| Live shared clipboard between PC and paired devices | ✅ Works Today |
| Mount shared folder in Windows File Explorer via WebDAV | ✅ Works Today |
| Core Rust sync engine (Ed25519 keys, BLAKE3 delta chunking, conflict preservation) | ✅ Verified (`6/6` tests) |
| Native Android & iOS companion apps (`UniFFI`) | 🧪 In Testing |
| Direct Bluetooth / Wi-Fi Direct without a router & remote WAN P2P sync | 🧪 In Testing |

---

## Build From Source

```bash
cargo test --workspace
cargo build --release --bin blueink
./target/release/blueink serve
```

Licensed under the [MIT License](LICENSE-MIT). See [SECURITY.md](SECURITY.md) for responsible disclosure.
