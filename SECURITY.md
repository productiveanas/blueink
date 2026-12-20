# Security Policy & Honest Threat Model — BlueInk

BlueInk follows a **zero-hype security policy**: every control listed under *Enforced Today* is implemented and covered by automated tests in `v0.4.0`.

## Enforced Today (`v0.4.0`)

| Control | Implementation |
| :--- | :--- |
| **Pure-Rust TLS 1.3 (Optional)** | `BLUEINK_TLS=1` / `--tls` enables `rustls` + `rustls-pure` TLS 1.3 (post-quantum `X25519MLKEM768` preferred, zero C/OpenSSL) using a self-signed Ed25519 X.509 cert (`rcgen`) with its BLAKE3 fingerprint shown in the host UI & `/api/status`. |
| **Encrypted State at Rest** | `state.enc` is sealed with **ChaCha20-Poly1305 AEAD** (`BIENC1` envelope + fresh random 96-bit nonce) using `master.key` (`0o600` on Unix) or `BLUEINK_KEY_PASSPHRASE` (BLAKE3 KDF). Any tampered byte fails authentication. |
| **Remote Wi-Fi Auth & Lockout** | Host-only SVG QR token (`403` to remote peers) + 6-digit PIN verified in constant time (`ct_eq` via `blake3::hash`). **5 failed PIN attempts lock that IP for 60s (`429`, `Retry-After: 60`)**. Sessions issue `HttpOnly; SameSite=Lax` cookies (`; Secure` when TLS enabled) and store only BLAKE3 digests. |
| **Signed LAN Peer Discovery** | UDP discovery beacons (`BLUEINK_DISCOVERY_PORT`, default `4311`) are signed with `Ed25519` and rejected if modified or older than `60s`. |
| **Streaming Limits & Path Jail** | Streaming uploads cap at `BLUEINK_MAX_UPLOAD_MB` (default `4 GiB`, `413` above cap), atomic `.tmp` rename, `resolve_jailed_path` / `resolve_jailed_write_target` blocking `..` escapes, and `safe_filename` sanitization. |
| **WebDAV XML & DOM XSS Safety** | `PROPFIND /dav` XML-escapes every path; `DELETE` refuses deleting the shared root; both UIs avoid `.innerHTML` interpolation and external CDN links. |
| **Socket Timeouts & Headers** | `30s` TCP read/write timeouts, `X-Content-Type-Options: nosniff`, `Cache-Control: no-store`. |

## Honest Current Boundaries

- **Default mode is HTTP on LAN** so Windows `net use Z:` mounts without importing a self-signed CA. Turn on `BLUEINK_TLS=1` on shared/untrusted Wi-Fi networks, and never expose port `4310` directly to the public internet.
- **Self-signed TLS cert trust:** Clients connecting via `BLUEINK_TLS=1` must accept the host's self-signed cert after comparing the BLAKE3 fingerprint shown on the host PC.
- **OS Keychain / TPM Integration:** `BLUEINK_KEY_PASSPHRASE` avoids storing `master.key` on disk; native Windows TPM / Apple Secure Enclave / Android Keystore adapters remain planned.

## Reporting a Vulnerability

Email **`productiveanas@gmail.com`** privately with reproduction steps, OS, and version (`v0.4.0`). Do not open public GitHub issues for unpatched vulnerabilities.
