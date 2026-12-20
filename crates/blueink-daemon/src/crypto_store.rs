use blueink_core::DeviceIdentity;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use ed25519_dalek::{Signer, SigningKey};
use rand_core::{OsRng, RngCore};
use rcgen::{CertificateParams, DnType, PublicKeyData, SanType, SignatureAlgorithm, PKCS_ED25519};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::env;
use std::fs;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

const ENC_MAGIC: &[u8; 6] = b"BIENC1";
const NONCE_LEN: usize = 12;

/// Fixed RFC 8410 Section 7 PKCS#8 v1 prefix for a 32-byte Ed25519 private key seed.
const ED25519_PKCS8_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

struct DalekRcgenKey {
    signing: SigningKey,
    public_bytes: [u8; 32],
}

impl PublicKeyData for DalekRcgenKey {
    fn der_bytes(&self) -> &[u8] {
        &self.public_bytes
    }

    fn algorithm(&self) -> &'static SignatureAlgorithm {
        &PKCS_ED25519
    }
}

impl rcgen::SigningKey for DalekRcgenKey {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(self.signing.sign(msg).to_bytes().to_vec())
    }
}

/// Restricts file permissions to owner read/write (`0o600`) on Unix systems.
#[cfg(unix)]
pub fn restrict_file_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
pub fn restrict_file_permissions(_path: &Path) {}

/// Restricts directory permissions to owner rwx (`0o700`) on Unix systems.
#[cfg(unix)]
pub fn restrict_dir_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(0o700);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
pub fn restrict_dir_permissions(_path: &Path) {}

/// Loads or creates the 32-byte AEAD master key used to encrypt `state.enc` at rest.
/// If `BLUEINK_KEY_PASSPHRASE` is set, derives the key via BLAKE3 KDF instead of storing a file.
pub fn load_or_create_master_key(state_dir: &Path) -> [u8; 32] {
    if let Ok(pass) = env::var("BLUEINK_KEY_PASSPHRASE") {
        if !pass.is_empty() {
            return blake3::derive_key("blueink-state-master-key-v1", pass.as_bytes());
        }
    }

    let _ = fs::create_dir_all(state_dir);
    restrict_dir_permissions(state_dir);
    let key_path = state_dir.join("master.key");

    if let Ok(raw) = fs::read(&key_path) {
        if raw.len() == 32 {
            let mut key = [0u8; 32];
            key.copy_from_slice(&raw);
            restrict_file_permissions(&key_path);
            return key;
        }
    }

    let mut key = [0u8; 32];
    OsRng.fill_bytes(&mut key);
    let tmp = key_path.with_extension("key.tmp");
    if fs::write(&tmp, key).is_ok() {
        restrict_file_permissions(&tmp);
        let _ = fs::rename(&tmp, &key_path);
        restrict_file_permissions(&key_path);
    }
    key
}

/// Encrypts a serializable state struct with ChaCha20-Poly1305 (`BIENC1 || nonce || ct`).
pub fn seal_json<T: Serialize>(value: &T, key: &[u8; 32]) -> Result<Vec<u8>, String> {
    let plaintext = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let cipher = ChaCha20Poly1305::new(key.into());
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ct = cipher
        .encrypt(nonce, plaintext.as_ref())
        .map_err(|_| "AEAD encryption failed".to_string())?;

    let mut out = Vec::with_capacity(ENC_MAGIC.len() + NONCE_LEN + ct.len());
    out.extend_from_slice(ENC_MAGIC);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypts and authenticates a `BIENC1` ChaCha20-Poly1305 blob, rejecting any tampered byte.
pub fn open_json<T: DeserializeOwned>(blob: &[u8], key: &[u8; 32]) -> Result<T, String> {
    if blob.len() < ENC_MAGIC.len() + NONCE_LEN + 16 {
        return Err("encrypted state blob truncated".into());
    }
    if &blob[..ENC_MAGIC.len()] != ENC_MAGIC {
        return Err("unexpected state envelope magic".into());
    }
    let nonce_start = ENC_MAGIC.len();
    let ct_start = nonce_start + NONCE_LEN;
    let nonce = Nonce::from_slice(&blob[nonce_start..ct_start]);
    let cipher = ChaCha20Poly1305::new(key.into());
    let plaintext = cipher
        .decrypt(nonce, &blob[ct_start..])
        .map_err(|_| "AEAD authentication failed (wrong key or tampered state)".to_string())?;
    serde_json::from_slice(&plaintext).map_err(|e| e.to_string())
}

/// Atomically writes `state.enc` using temp-file + rename and `0o600` Unix permissions.
pub fn write_encrypted_state<T: Serialize>(path: &Path, value: &T, key: &[u8; 32]) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
        restrict_dir_permissions(parent);
    }
    let Ok(sealed) = seal_json(value, key) else {
        return;
    };
    let tmp = path.with_extension("enc.tmp");
    if fs::write(&tmp, &sealed).is_ok() {
        restrict_file_permissions(&tmp);
        if fs::rename(&tmp, path).is_ok() {
            restrict_file_permissions(path);
        }
    }
}

/// Generates a self-signed Ed25519 X.509 certificate and builds a pure-Rust TLS 1.3
/// `ServerConfig` via `rustls-pure` (zero C / zero OpenSSL / supports X25519MLKEM768).
/// Returns `(ServerConfig, cert_der, cert_blake3_fingerprint)`.
pub fn build_tls_server_config(
    identity: &DeviceIdentity,
    lan_ip: &str,
) -> Result<(Arc<rustls::ServerConfig>, CertificateDer<'static>, String), String> {
    let secret = identity.secret_bytes();
    let signing = SigningKey::from_bytes(&secret);
    let public_bytes = signing.verifying_key().to_bytes();
    let rcgen_key = DalekRcgenKey {
        signing,
        public_bytes,
    };

    let mut params = CertificateParams::new(vec!["localhost".to_string()])
        .map_err(|e| format!("cert params failed: {}", e))?;
    let mut serial = [0u8; 16];
    OsRng.fill_bytes(&mut serial);
    serial[0] &= 0x7f;
    if serial[0] == 0 {
        serial[0] = 0x01;
    }
    params.serial_number = Some(rcgen::SerialNumber::from_slice(&serial));
    params
        .distinguished_name
        .push(DnType::CommonName, format!("BlueInk-{}", identity.device_name));
    params.subject_alt_names.push(SanType::IpAddress(
        "127.0.0.1".parse::<IpAddr>().unwrap(),
    ));
    if let Ok(ip) = lan_ip.parse::<IpAddr>() {
        if !ip.is_loopback() {
            params.subject_alt_names.push(SanType::IpAddress(ip));
        }
    }

    let cert = params
        .self_signed(&rcgen_key)
        .map_err(|e| format!("self-signed cert generation failed: {}", e))?;
    let cert_der = cert.der().clone();
    let digest = blake3::hash(cert_der.as_ref()).to_hex().to_string();
    let fingerprint = format!(
        "{}-{}-{}-{}",
        digest[0..4].to_uppercase(),
        digest[4..8].to_uppercase(),
        digest[8..12].to_uppercase(),
        digest[12..16].to_uppercase()
    );

    let mut pkcs8 = Vec::with_capacity(48);
    pkcs8.extend_from_slice(&ED25519_PKCS8_PREFIX);
    pkcs8.extend_from_slice(&secret);
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8));

    let provider = Arc::new(rustls_pure::provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| format!("tls 1.3 config failed: {}", e))?
        .with_no_client_auth()
        .with_single_cert(vec![cert_der.clone()], key_der)
        .map_err(|e| format!("tls cert attach failed: {}", e))?;

    Ok((Arc::new(config), cert_der, fingerprint))
}
