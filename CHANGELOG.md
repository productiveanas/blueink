# Changelog

All notable changes to BlueInk follow [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.3.0-beta] - 2026-12-20
### Security & Reliability
- **Fixed DOM XSS** in `desktop.html`: eliminated all unsafe `.innerHTML` interpolation and inline `onclick` handlers; rebuilt with `createElement` + `textContent` + `addEventListener`.
- **Replaced mock `/guest` page** with a **real PIN/cookie-gated volatile-RAM viewer** (`guest.html`) that previews real files in memory with WebCrypto `SHA-256` hashing and a 1-click **Wipe RAM & Sign Out** control.
- **PIN brute-force lockout:** `POST /api/pair` locks out offending IPs for 60 seconds (`429 Too Many Requests`, `Retry-After: 60`) after 5 consecutive failures.
- **Constant-time token/PIN comparison** via `blake3::hash` equality (`ct_eq`).
- **Persistent paired state:** Saves host `Ed25519` key, last shared folder, clipboard, and **BLAKE3-hashed** session cookies atomically in `~/.blueink/state.json` (or `BLUEINK_STATE_DIR`).
- **Revocation, rotation & logout:** Added host-only `POST /api/sessions/revoke`, `POST /api/pin/rotate`, and authenticated `POST /api/logout`.
- **Socket timeouts & fast WebDAV:** Added 15s TCP read/write timeouts, `X-Content-Type-Options: nosniff`, and metadata-only `GhostDriveMount::list_metadata()` so `PROPFIND` never loads whole files into RAM.
- **100% offline UI:** Removed external `fonts.googleapis.com` links from both UI pages.
- **Added UX upgrades:** Drag-and-drop uploads with progress bar, folder search filter, 1-click copy buttons, and 5s background refresh.

### Open-Source Standardization
- Unified workspace version to `0.3.0-beta` via `env!("CARGO_PKG_VERSION")`.
- Added `LICENSE-APACHE` (completing `MIT OR Apache-2.0`), `ARCHITECTURE.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `CHANGELOG.md`, honest `SECURITY.md` (`productiveanas@gmail.com`), GitHub issue/PR templates, and `.github/workflows/release.yml`.

## [0.2.0-beta] - 2026-12-20
- Release-mode Rust core benchmark (`bench_blueink`), WebDAV XML escaping, daemon security tests, zero-warning `clippy`, and role-based `README.md`.
- Camera-scannable SVG QR pairing, 6-digit PIN + `HttpOnly` session cookies, subfolder browsing.

## [0.1.0] - 2026-12-19
- Initial Rust core workspace (`blueink-core`, `blueink-daemon`, `blueink-wasm`) with Ed25519 identity, BLAKE3 chunking, LWW CRDT, predictive cache planner, and WebDAV mount.
