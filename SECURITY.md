# Security Policy & Threat Model — BlueInk

## Cryptographic Design
- **Device Identity (`Ed25519`):** Each device generates an `Ed25519` keypair stored locally (hardware TPM / Secure Enclave / Android Keystore adapters).
- **Pairing Integrity:** QR/NFC pairing tickets bind device name, 32-byte public key, LAN endpoint hint, and expiry under an `Ed25519` signature. Any modified byte invalidates verification immediately.
- **Content Integrity (`BLAKE3`):** Every 64 KiB file chunk and full file manifest is content-addressed with `BLAKE3`. Any corrupted or tampered chunk is dropped before touching the local cache or Ghost Drive.
- **Zero-Cloud Relay Blindness:** Fallback relay traffic carries end-to-end encrypted payloads only; relay nodes never possess device private keys or plaintext filenames.
- **Guest RAM Isolation (`blueink-wasm`):** Borrowed-laptop guest sessions decrypt chunks strictly inside browser memory without writing plaintext files to disk.

## Reporting a Vulnerability
Please report security issues privately to `admin@redlineseal.com` with reproduction steps. Do not open public GitHub issues for unpatched cryptographic or VFS vulnerabilities.
