use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// Hardware-ready Ed25519 cryptographic identity generated once per device.
#[derive(Clone)]
pub struct DeviceIdentity {
    pub device_name: String,
    signing_key: SigningKey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingTicket {
    pub device_name: String,
    pub public_key_hex: String,
    pub lan_hint: String,
    pub issued_at_unix: u64,
    pub expires_at_unix: u64,
    pub signature_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustedPeer {
    pub device_id: String,
    pub device_name: String,
    pub public_key_hex: String,
    pub lan_hint: String,
    pub paired_at_unix: u64,
    pub biometric_required: bool,
    pub online: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct TrustedPeerRegistry {
    peers: HashMap<String, TrustedPeer>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl DeviceIdentity {
    pub fn generate(device_name: impl Into<String>) -> Self {
        let mut csprng = OsRng;
        let signing_key = SigningKey::generate(&mut csprng);
        Self {
            device_name: device_name.into(),
            signing_key,
        }
    }

    pub fn from_secret_bytes(device_name: impl Into<String>, secret: [u8; 32]) -> Self {
        Self {
            device_name: device_name.into(),
            signing_key: SigningKey::from_bytes(&secret),
        }
    }

    /// Exports the raw 32-byte Ed25519 secret scalar for protected local persistence.
    pub fn secret_bytes(&self) -> [u8; 32] {
        self.signing_key.to_bytes()
    }

    /// Signs arbitrary bytes using this device's Ed25519 private key.
    pub fn sign_bytes(&self, msg: &[u8]) -> [u8; 64] {
        self.signing_key.sign(msg).to_bytes()
    }

    /// Verifies an Ed25519 signature hex string against a 32-byte public key hex string.
    pub fn verify_bytes(pub_hex: &str, msg: &[u8], sig_hex: &str) -> bool {
        let Ok(pk_bytes) = hex::decode(pub_hex) else {
            return false;
        };
        let Ok(pk_arr) = <[u8; 32]>::try_from(pk_bytes) else {
            return false;
        };
        let Ok(verifying_key) = VerifyingKey::from_bytes(&pk_arr) else {
            return false;
        };
        let Ok(sig_bytes) = hex::decode(sig_hex) else {
            return false;
        };
        let Ok(sig_arr) = <[u8; 64]>::try_from(sig_bytes) else {
            return false;
        };
        let signature = Signature::from_bytes(&sig_arr);
        verifying_key.verify(msg, &signature).is_ok()
    }

    pub fn public_key_hex(&self) -> String {
        hex::encode(self.signing_key.verifying_key().to_bytes())
    }

    /// Short human-verifiable BLAKE3 fingerprint shown during QR / NFC pairing.
    pub fn fingerprint(&self) -> String {
        let hash = blake3::hash(self.signing_key.verifying_key().as_bytes());
        let h = hash.to_hex();
        format!(
            "{}-{}-{}-{}",
            h[0..4].to_uppercase(),
            h[4..8].to_uppercase(),
            h[8..12].to_uppercase(),
            h[12..16].to_uppercase()
        )
    }

    pub fn create_pairing_ticket(&self, lan_hint: impl Into<String>, ttl_secs: u64) -> PairingTicket {
        let now = unix_now();
        let expires = now + ttl_secs.max(30);
        let pub_hex = self.public_key_hex();
        let hint = lan_hint.into();
        let canonical = format!("BLUEINK-PAIR-V1|{}|{}|{}|{}|{}", self.device_name, pub_hex, hint, now, expires);
        let sig = self.signing_key.sign(canonical.as_bytes());
        PairingTicket {
            device_name: self.device_name.clone(),
            public_key_hex: pub_hex,
            lan_hint: hint,
            issued_at_unix: now,
            expires_at_unix: expires,
            signature_b64: URL_SAFE_NO_PAD.encode(sig.to_bytes()),
        }
    }
}

impl PairingTicket {
    pub fn verify(&self) -> Result<(), String> {
        if unix_now() > self.expires_at_unix {
            return Err("pairing ticket has expired".into());
        }
        let pk_bytes = hex::decode(&self.public_key_hex).map_err(|_| "invalid public key hex")?;
        let pk_arr: [u8; 32] = pk_bytes.try_into().map_err(|_| "public key must be 32 bytes")?;
        let verifying_key = VerifyingKey::from_bytes(&pk_arr).map_err(|_| "malformed Ed25519 key")?;

        let sig_bytes = URL_SAFE_NO_PAD
            .decode(&self.signature_b64)
            .map_err(|_| "invalid signature encoding")?;
        let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| "signature must be 64 bytes")?;
        let signature = Signature::from_bytes(&sig_arr);

        let canonical = format!(
            "BLUEINK-PAIR-V1|{}|{}|{}|{}|{}",
            self.device_name, self.public_key_hex, self.lan_hint, self.issued_at_unix, self.expires_at_unix
        );
        verifying_key
            .verify(canonical.as_bytes(), &signature)
            .map_err(|_| "Ed25519 signature verification failed".into())
    }
}

impl TrustedPeerRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pair_from_ticket(&mut self, ticket: &PairingTicket, biometric_required: bool) -> Result<TrustedPeer, String> {
        ticket.verify()?;
        let device_id = blake3::hash(ticket.public_key_hex.as_bytes()).to_hex()[0..16].to_string();
        let peer = TrustedPeer {
            device_id: device_id.clone(),
            device_name: ticket.device_name.clone(),
            public_key_hex: ticket.public_key_hex.clone(),
            lan_hint: ticket.lan_hint.clone(),
            paired_at_unix: unix_now(),
            biometric_required,
            online: true,
        };
        self.peers.insert(device_id, peer.clone());
        Ok(peer)
    }

    pub fn revoke(&mut self, device_id: &str) -> bool {
        self.peers.remove(device_id).is_some()
    }

    pub fn list(&self) -> Vec<TrustedPeer> {
        self.peers.values().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_pairing_verifies_and_rejects_tampering() {
        let laptop = DeviceIdentity::generate("Anas-Workstation");
        let mut ticket = laptop.create_pairing_ticket("192.168.1.42:4433", 300);
        assert!(ticket.verify().is_ok());

        let mut registry = TrustedPeerRegistry::new();
        let peer = registry.pair_from_ticket(&ticket, true).expect("pair succeeds");
        assert_eq!(peer.device_name, "Anas-Workstation");
        assert_eq!(registry.list().len(), 1);

        // Tampering with LAN hint invalidates the Ed25519 signature immediately
        ticket.lan_hint = "10.0.0.99:4433".into();
        assert!(ticket.verify().is_err());
    }
}
