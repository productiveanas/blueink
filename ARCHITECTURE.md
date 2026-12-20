# BlueInk Architecture (`v0.4.0`)

BlueInk is a pure-Rust, zero-C-dependency 3-crate workspace:

```text
blueink/
├── crates/
│   ├── blueink-core/        # Pure sync, crypto, cache & transport engine
│   │   ├── identity.rs      # Ed25519 DeviceIdentity, sign_bytes/verify_bytes, PairingTicket
│   │   ├── chunker.rs       # 64 KiB BLAKE3 content-addressed chunking & delta diffing
│   │   ├── crdt.rs          # LWW workspace CRDT & binary conflict preservation
│   │   ├── cache.rs         # PredictiveCacheManager (wired live in daemon)
│   │   ├── transport.rs     # SmartSwitchRouter tier model (wired live in daemon)
│   │   ├── vfs.rs           # GhostDriveMount metadata-only WebDAV + capped previews
│   │   └── examples/bench_blueink.rs
│   ├── blueink-daemon/      # Single-binary local-first cloud daemon (`blueink.exe`, 5.85 MiB)
│   │   ├── src/
│   │   │   ├── main.rs         # Generic HTTP/HTTPS handler, Read/Write WebDAV, delta API, tests
│   │   │   ├── crypto_store.rs # ChaCha20-Poly1305 state.enc, 0o600 keyfile, pure-Rust TLS 1.3
│   │   │   ├── discovery.rs    # Non-fatal Ed25519-signed UDP LAN peer discovery
│   │   │   └── stream_io.rs    # Constant-RAM streaming upload, BLAKE3 hash & HTTP Range 206/416
│   │   └── ui/
│   │       ├── desktop.html    # Offline XSS-safe console (QR, TLS badge, peers, hot files)
│   │       └── guest.html      # PIN-gated real volatile-RAM viewer + WebCrypto SHA-256
│   └── blueink-wasm/        # WebAssembly helpers (ticket verification, BLAKE3 RAM hashing)
├── .cargo/config.toml       # `windows_legacy` getrandom backend for zero-MinGW windows-gnu builds
└── apps/                    # Future native shells (Planned: Tauri & UniFFI mobile)
```

## Key Design Decisions

1. **Zero C Crypto Dependencies:** Uses `rustls-pure` (`X25519MLKEM768` + `X25519` + `P-256`/`P-384`), custom `rcgen::SigningKey` over `ed25519-dalek`, `chacha20poly1305`, and `blake3` — compiles cleanly on Windows, macOS, and Linux with zero `ring`, `aws-lc-sys`, or `openssl-sys`.
2. **Generic Stream Pipeline:** `handle_client<S: Read + Write>` runs identically over raw `TcpStream` (HTTP) and `rustls::StreamOwned<ServerConnection, TcpStream>` (TLS 1.3 HTTPS).
3. **Constant-RAM I/O:** `stream_body_to_file` streams uploads in 64 KiB chunks while hashing BLAKE3 on the fly; `stream_file_response` streams downloads with `Range: bytes` (`206` / `416`).
