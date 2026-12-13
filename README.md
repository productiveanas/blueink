# BlueInk *(Early Alpha — In Testing)*

**Access your computer's files, send files from your phone, and share your clipboard over Wi-Fi — with zero cloud servers and no monthly fees.**

> **Honest Status (`v0.1.0-alpha`):** BlueInk is currently in **early alpha testing**. Local Wi-Fi file browsing, phone-to-PC file sending, live shared clipboard, and Windows File Explorer drive mounting work today on Windows. Native Android/iOS apps, offline direct radio (BLE/Wi-Fi Direct), and remote internet P2P access are actively in testing.

---

## How to Use BlueInk in 3 Steps (No Technical Setup)

1. **Download & Run on Windows:** Download `blueink-windows-x64.exe` from the [Releases page](https://github.com/productiveanas/blueink/releases) and double-click it. BlueInk automatically opens in your browser and shows your local Wi-Fi link (for example, `http://192.168.1.42:4310/`).
2. **Open on Your Phone or Second Laptop:** Type that link into your phone's browser while on the same Wi-Fi. No app store install or sign-up required.
3. **Transfer Files & Sync Clipboard:**
   - **Download files** from your PC straight to your phone.
   - **Send files** from your phone directly into your PC's `Documents/BlueInk-Inbox/` folder (every upload is integrity-checked automatically).
   - **Sync your clipboard** to paste links or notes between devices.
   - **Mount as a Windows Drive (Optional):** Run `net use Z: http://127.0.0.1:4310/dav/` in Command Prompt to browse your shared folder natively inside File Explorer.

*(Want to share a different folder than `Documents`? Set `BLUEINK_DIR=C:\Path\To\Folder` before launching `blueink-windows-x64.exe`.)*

---

## What Works Today vs. What Is Still In Testing

| Capability | Current Status |
| :--- | :---: |
| Windows single-file executable (`blueink-windows-x64.exe`) | ✅ Works Today |
| Browse & download PC files from your phone over Wi-Fi | ✅ Works Today |
| Send files from phone/laptop straight to PC (`BlueInk-Inbox/`) | ✅ Works Today |
| Live shared clipboard between PC and phone | ✅ Works Today |
| Mount shared folder in Windows File Explorer via WebDAV | ✅ Works Today |
| Core Rust engine: Ed25519 keys, BLAKE3 chunking, conflict preservation | ✅ Unit-Tested (`6/6`) |
| Native Android & iOS companion apps (`UniFFI`) | 🧪 In Testing |
| Direct Bluetooth / Wi-Fi Direct without a router | 🧪 In Testing |
| Remote P2P sync across different internet networks | 🧪 In Testing |

---

## Build From Source (For Developers)

```bash
cargo test --workspace
cargo build --release --bin blueink
./target/release/blueink serve
```

## License & Security
Open-sourced under the [MIT License](LICENSE-MIT). See [SECURITY.md](SECURITY.md) for responsible vulnerability disclosure.
