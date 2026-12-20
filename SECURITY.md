# Security Policy & Honest Threat Model — BlueInk

BlueInk follows a **zero-hype security policy**: this document distinguishes clearly between protections **enforced today (`v0.3.0-beta`)** and capabilities **planned for future releases**.

## Enforced Today (`v0.3.0-beta`)

| Control | Implementation |
| :--- | :--- |
| **Remote Wi-Fi Authentication** | Remote peers must pair via host-only SVG QR token (`GET /api/qr.svg` returns `403` to non-loopback peers) or 6-digit PIN (`POST /api/pair`), receiving a 30-day `HttpOnly; SameSite=Lax` cookie. |
| **Constant-Time Verification** | Pairing PINs and QR tokens compare BLAKE3 digests (`ct_eq`) rather than raw string equality. |
| **PIN Brute-Force Lockout** | Per-IP rate limiter locks `POST /api/pair` for **60 seconds** (`429 Too Many Requests`, `Retry-After: 60`) after **5 consecutive failures**. |
| **Hashed Session Persistence** | `~/.blueink/state.json` (or `BLUEINK_STATE_DIR`) stores **only BLAKE3 digests** of session tokens — never raw cookie secrets — via atomic temp-file rename. |
| **Revocation & Rotation** | Host-only `POST /api/sessions/revoke` invalidates all paired devices & rotates QR link; `POST /api/pin/rotate` rotates both PIN and QR token; `POST /api/logout` invalidates the caller's session. |
| **Path-Jail & Upload Hygiene** | `resolve_jailed_path` rejects `..` and canonicalizes targets inside the shared root; `safe_filename` strips directory separators and unsafe characters on upload. |
| **WebDAV XML & DOM XSS Safety** | `PROPFIND /dav` XML-escapes every path; `desktop.html` and `guest.html` build dynamic DOM exclusively via `createElement` + `textContent` (zero `.innerHTML` interpolation) and ship zero external font requests. |
| **Socket Timeouts & `nosniff`** | 15-second read/write TCP timeouts guard against slowloris stalls; every response sets `X-Content-Type-Options: nosniff` and `Cache-Control: no-store`. |
| **Content Integrity (`BLAKE3`)** | Uploads return BLAKE3 prefixes; `blueink-core` verifies 64 KiB content-addressed chunks and `Ed25519` pairing tickets against any single-bit modification. |

## Important Current Limitation (Read Before Using on Public Wi-Fi)

- **LAN HTTP is plaintext today.** Use BlueInk **only on trusted home/office private Wi-Fi networks**. Do **not** expose port `4310` directly to the public internet or untrusted cafe/airport Wi-Fi.

## Planned Security Milestones (Not Yet Active in Daemon)

- **End-to-End Encrypted Transport (`QUIC` / Noise Protocol / `Iroh`)** for encrypted LAN and WAN peer-to-peer sync.
- **Hardware Key Storage** (Windows TPM / DPAPI, Apple Secure Enclave, Android Keystore) for persisting `Ed25519` identity keys instead of plaintext JSON inside `~/.blueink/state.json`.
- **Blind Encrypted Relay Nodes (DERP-style)** for strict CGNAT/firewall traversal.
- **Native Biometric Unlock** on companion mobile apps before sensitive drive operations.

## Reporting a Vulnerability

Please report security issues privately to **`productiveanas@gmail.com`** with reproduction steps, OS/version (`v0.3.0-beta`), and expected vs. actual behavior. Do not open public GitHub issues for unpatched vulnerabilities.
