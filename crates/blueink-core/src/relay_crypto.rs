use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand_core::{OsRng, RngCore};
use x25519_dalek::{PublicKey, StaticSecret};

pub const RELAY_FRAME_MAGIC: &[u8; 4] = b"BIR1";
pub const RELAY_NONCE_LEN: usize = 12;

/// Ephemeral X25519 keypair for BlueInk Anywhere Mode end-to-end encrypted blind relay sessions.
/// The relay server only ever sees opaque `BIR1 || nonce || ciphertext || poly1305_tag` frames.
pub struct RelayKeypair {
    secret: StaticSecret,
    public: PublicKey,
}

impl RelayKeypair {
    pub fn generate() -> Self {
        let secret = StaticSecret::random_from_rng(OsRng);
        let public = PublicKey::from(&secret);
        Self { secret, public }
    }

    pub fn from_secret_bytes(bytes: [u8; 32]) -> Self {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret);
        Self { secret, public }
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        *self.public.as_bytes()
    }

    pub fn public_hex(&self) -> String {
        hex::encode(self.public_bytes())
    }

    pub fn secret_bytes(&self) -> [u8; 32] {
        self.secret.to_bytes()
    }

    /// Derives a symmetric 32-byte ChaCha20-Poly1305 session key bound to both X25519 ECDH
    /// output and the normalized 2-word room phrase so frames cannot be replayed across rooms.
    pub fn derive_session_key(&self, peer_public: &[u8; 32], room_phrase: &str) -> [u8; 32] {
        let peer_pk = PublicKey::from(*peer_public);
        let shared = self.secret.diffie_hellman(&peer_pk);
        let mut material = Vec::with_capacity(32 + 1 + room_phrase.len());
        material.extend_from_slice(shared.as_bytes());
        material.push(b'|');
        material.extend_from_slice(room_phrase.trim().to_ascii_lowercase().as_bytes());
        blake3::derive_key("blueink-anywhere-relay-e2ee-v1", &material)
    }
}

/// Derives a sleek, deterministic 32-bit verification code (`XXXX · XXXX` uppercase hex)
/// from the negotiated X25519 session key using BLAKE3 key derivation.
/// Matching codes on both screens confirm end-to-end encryption without a man-in-the-middle.
pub fn derive_verification_code(session_key: &[u8; 32]) -> String {
    let hash = blake3::derive_key("blueink-sas-code-v1", session_key);
    format!(
        "{:02X}{:02X} · {:02X}{:02X}",
        hash[0], hash[1], hash[2], hash[3]
    )
}

/// Parses a 64-character hex-encoded X25519 public key.
pub fn parse_public_key_hex(s: &str) -> Option<[u8; 32]> {
    let bytes = hex::decode(s.trim()).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Some(out)
}

/// Encrypts a relay payload using ChaCha20-Poly1305 (`BIR1 || nonce(12) || ciphertext+tag`).
pub fn seal_frame(key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = ChaCha20Poly1305::new(key.into());
    let mut nonce_bytes = [0u8; RELAY_NONCE_LEN];
    OsRng.fill_bytes(&mut nonce_bytes);
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
        .map_err(|_| "Relay AEAD encryption failed".to_string())?;
    let mut out = Vec::with_capacity(RELAY_FRAME_MAGIC.len() + RELAY_NONCE_LEN + ct.len());
    out.extend_from_slice(RELAY_FRAME_MAGIC);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypts and authenticates a `BIR1` relay frame. Rejects wrong keys, wrong rooms, or tampering.
pub fn open_frame(key: &[u8; 32], frame: &[u8]) -> Result<Vec<u8>, String> {
    let min_len = RELAY_FRAME_MAGIC.len() + RELAY_NONCE_LEN + 16;
    if frame.len() < min_len || &frame[..4] != RELAY_FRAME_MAGIC {
        return Err("Invalid or truncated relay frame".into());
    }
    let nonce_bytes = &frame[4..4 + RELAY_NONCE_LEN];
    let ct = &frame[4 + RELAY_NONCE_LEN..];
    let cipher = ChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ct)
        .map_err(|_| "Relay frame authentication failed".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x25519_chacha_relay_roundtrip_and_room_binding() {
        let host = RelayKeypair::generate();
        let guest = RelayKeypair::generate();
        let room = "imonline-mango";

        let host_key = host.derive_session_key(&guest.public_bytes(), room);
        let guest_key = guest.derive_session_key(&host.public_bytes(), room);
        assert_eq!(host_key, guest_key);

        let payload = b"{\"type\":\"file_offer\",\"name\":\"design.fig\",\"size\":4096}";
        let frame = seal_frame(&guest_key, payload).unwrap();
        // Confirm relay frame exposes zero plaintext metadata
        assert!(!frame.windows(10).any(|w| w == b"design.fig"));
        let opened = open_frame(&host_key, &frame).unwrap();
        assert_eq!(opened, payload);

        // Wrong room phrase derives a completely different key and fails authentication
        let wrong_room_key = host.derive_session_key(&guest.public_bytes(), "ready-cobalt");
        assert!(open_frame(&wrong_room_key, &frame).is_err());

        // Single-bit tampering fails Poly1305 authentication
        let mut tampered = frame.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert!(open_frame(&host_key, &tampered).is_err());
    }

    #[test]
    fn js_noble_crypto_cross_language_parity() {
        let host = RelayKeypair::from_secret_bytes([0x11; 32]);
        let guest = RelayKeypair::from_secret_bytes([0x22; 32]);
        assert_eq!(
            host.public_hex(),
            "7b4e909bbe7ffe44c465a220037d608ee35897d31ef972f07f74892cb0f73f13"
        );
        assert_eq!(
            guest.public_hex(),
            "0faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f20"
        );
        let key = host.derive_session_key(&guest.public_bytes(), "imonline-mango");
        assert_eq!(
            hex::encode(key),
            "23eb5a4baa74d30a621ba80378ed0a8cb91272c2e88de46f3e34540a8d88071d"
        );
        let js_frame = hex::decode(
            "42495231333333333333333333333333aa93e53cad7b2f009611b7bb2bc6f60c531983c6730628a573baaa8bf9f8cb9f4edac541"
        ).unwrap();
        let plain = open_frame(&key, &js_frame).unwrap();
        assert_eq!(plain, b"blueink-parity-check");
    }

    #[test]
    fn verification_code_is_deterministic_formatted_and_sensitive() {
        let key_a = [0x42u8; 32];
        let mut key_b = key_a;
        key_b[31] ^= 0x01;

        let code_a1 = derive_verification_code(&key_a);
        let code_a2 = derive_verification_code(&key_a);
        let code_b = derive_verification_code(&key_b);

        assert_eq!(code_a1, code_a2);
        assert_eq!(code_a1, "4D6F · 1440");
        assert_ne!(code_a1, code_b);
        assert_eq!(code_a1.chars().count(), 11);
        assert!(code_a1.contains(" · "));
        let parts: Vec<&str> = code_a1.split(" · ").collect();
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p.len() == 4 && p.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())));
    }
}
