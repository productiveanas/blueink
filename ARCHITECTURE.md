# BlueInk Architecture (`v0.3.0-beta`)

BlueInk is organized as a lean, zero-external-runtime 3-crate Rust workspace:

```text
blueink/
├── crates/
│   ├── blueink-core/      # Pure sync, crypto & cache engine (no HTTP/GUI coupling)
│   │   ├── identity.rs    # Ed25519 DeviceIdentity, signed PairingTicket, TrustedPeerRegistry
│   │   ├── chunker.rs     # 64 KiB BLAKE3 content-addressed chunking & delta diffing
│   │   ├── crdt.rs        # Last-Write-Wins workspace CRDT & binary conflict preservation
│   │   ├── cache.rs       # Recency/frequency/pin predictive offline cache planner
│   │   ├── transport.rs   # Opportunistic Smart-Switch transport tier router (model)
│   │   ├── vfs.rs         # GhostDriveMount metadata-only WebDAV listing + capped previews
│   │   └── examples/
│   │       └── bench_blueink.rs  # Release-mode BLAKE3, Ed25519 & CRDT benchmark
│   ├── blueink-daemon/    # Single-file local Wi-Fi daemon (`blueink.exe`, ~2.3 MiB)
│   │   ├── src/main.rs    # HTTP + WebDAV server, QR/PIN pairing, lockout, state persistence
│   │   └── ui/
│   │       ├── desktop.html  # Offline XSS-safe host & paired device console
│   │       └── guest.html    # PIN-gated real volatile-RAM file viewer
│   └── blueink-wasm/      # WebAssembly guest helpers (ticket verify, BLAKE3 RAM hashing)
└── apps/                  # Scaffolding for future native shells (In Testing / Planned)
    ├── desktop/src-tauri/ # Tauri desktop packaging config
    └── mobile/uniffi/     # UniFFI bindings definition for Android/iOS
```

## Runtime State & Auth Flow

1. **Startup:** Loads (or generates) `state.json` inside `BLUEINK_STATE_DIR` (default `~/.blueink/`). Restores the host's `Ed25519` keypair, last shared folder, clipboard, and **BLAKE3 hashes** of paired session cookies (never raw tokens).
2. **Host PC (`127.0.0.1` / `::1`):** Trusted as local owner unless `BLUEINK_SIMULATE_REMOTE=1` is set. Can view `/api/qr.svg`, rotate the 6-digit PIN (`POST /api/pin/rotate`), switch shared folders (`POST /api/folder`), and revoke all paired devices (`POST /api/sessions/revoke`).
3. **Remote Wi-Fi Device:** Blocked with `401 Unauthorized` until pairing via QR token (`GET /?pair=<token>`) or 6-digit PIN (`POST /api/pair`, locked `60s` with `429` after 5 wrong guesses). Receives a 30-day `HttpOnly; SameSite=Lax` cookie.
4. **WebDAV Mount (`/dav/`):** Uses `GhostDriveMount::list_metadata()` (zero file-body reads) and XML-escapes every path inside `PROPFIND` responses.
5. **Volatile RAM Viewer (`/guest`):** Fetches real files over `/api/download` into `Uint8Array` memory buffers, computes WebCrypto `SHA-256` when on localhost/HTTPS, and zeroes buffers + revokes `ObjectURL`s on **Wipe RAM & Sign Out**.
