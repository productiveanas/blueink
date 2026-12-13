# BlueInk — Offline-First Personal Cloud & Ghost Drive

> **A unified, offline-first personal cloud that turns all your devices into one seamless workspace—auto-connecting from across the desk or across the world with zero cloud dependency.**

BlueInk pairs your hardware **once** via a signed `Ed25519` QR/NFC handshake. From that point forward, your devices link opportunistically over direct radio, local LAN QUIC, internet P2P hole-punching, or blind encrypted relays, mounting remote files natively as a local **Ghost Drive** backed by a **Predictive Cache Manager** and **Conflict-Free Replicated Data Types (CRDTs)**.

---

## Architecture

```mermaid
flowchart TB
  subgraph Surfaces["Five User Access Surfaces"]
    VFS["1. Native Ghost Drive\nWindows WebDAV/cldapi · FUSE · FileProvider"]
    Desktop["2. Desktop Control Center\nTauri 2 + System Tray UI"]
    Guest["3. Zero-Install Guest Web\nWebRTC + blueink-wasm RAM Vault"]
    Mobile["4. Mobile Companion\nExpo + Rust UniFFI (blueink.udl)"]
    CLI["5. CLI Daemon\nblueink init | pair | mount | serve"]
  end

  subgraph Core["Rust Shared Core (crates/blueink-core)"]
    ID["Ed25519 Identity &\nTrusted Peer Registry"]
    CH["BLAKE3 64 KiB\nResumable Delta Chunker"]
    SW["Smart-Switch Router\nBLE -> LAN QUIC -> P2P -> Relay -> Offline"]
    PC["Predictive Cache Manager\nRecency/Frequency + Disk Cap"]
    CRDT["LWW-Element-Map CRDT &\nZero-Loss Binary Conflict Preserver"]
  end

  Surfaces --> Core
```

---

## Five User Access Surfaces

1. **Native OS Ghost Drive (`/dav/` WebDAV Loopback + `cldapi` / FUSE / FileProvider):** Mount on Windows File Explorer immediately via `net use Z: http://127.0.0.1:4310/dav`.
2. **Desktop Companion Control Center (`apps/desktop` + `http://127.0.0.1:4310/`):** 1-scan QR pairing, live Smart-Switch transport tier migration, biometric lock gate, predictive cache cap slider, and visual side-by-side conflict resolver.
3. **Zero-Install Guest Web App (`crates/blueink-wasm` + `http://127.0.0.1:4310/guest`):** Stream and BLAKE3-verify files in browser RAM on any borrowed laptop with zero install.
4. **Mobile Companion FFI (`apps/mobile/uniffi/blueink.udl`):** Typed UniFFI interface bridging `blueink-core` to Swift (iOS) and Kotlin (Android).
5. **CLI & Background Daemon (`crates/blueink-daemon`):** `blueink init`, `blueink pair`, `blueink status`, `blueink mount`, `blueink serve`.

---

## Quick Start & Verification

```bash
# Run full Rust workspace test suite (Ed25519, BLAKE3 delta/tamper, Smart-Switch migration, Predictive Cache, CRDTs, Wasm)
cargo test --workspace

# Start local daemon, Control Center UI, Guest Web & Windows WebDAV Ghost Drive
cargo run --bin blueink -- serve

# Mount Ghost Drive natively in Windows Explorer
net use Z: http://127.0.0.1:4310/dav
```

Licensed dual **MIT OR Apache-2.0**. See [`SECURITY.md`](./SECURITY.md) for the cryptographic threat model.
