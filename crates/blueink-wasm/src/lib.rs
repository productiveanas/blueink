use blueink_core::{FileManifest, PairingTicket, WorkspaceCrdt};

/// Computes a deterministic BLAKE3 digest for files decrypted strictly inside browser RAM.
pub fn blake3_hash_hex(bytes: &[u8]) -> String {
    FileManifest::from_bytes("guest-ram-object", bytes, 64 * 1024).root_blake3_hex
}

/// Verifies an Ed25519-signed pairing ticket JSON payload inside WebAssembly.
pub fn verify_pairing_ticket_json(json_str: &str) -> Result<String, String> {
    let ticket: PairingTicket = serde_json::from_str(json_str).map_err(|e| e.to_string())?;
    ticket.verify()?;
    Ok(ticket.device_name)
}

/// Computes a non-destructive side-by-side filename for concurrent offline binary edits.
pub fn resolve_conflict_path(path: &str, peer_label: &str) -> String {
    WorkspaceCrdt::resolve_binary_conflict(path, peer_label).preserved_sibling_path
}

#[cfg(test)]
mod tests {
    use super::*;
    use blueink_core::DeviceIdentity;

    #[test]
    fn wasm_guest_helpers_verify_ticket_and_hash_ram_bytes() {
        let id = DeviceIdentity::generate("Phone-Pixel");
        let ticket = id.create_pairing_ticket("192.168.1.9:4433", 120);
        let json = serde_json::to_string(&ticket).unwrap();
        assert_eq!(verify_pairing_ticket_json(&json).unwrap(), "Phone-Pixel");
        assert_eq!(blake3_hash_hex(b"zero-cloud-ram").len(), 64);
        assert_eq!(resolve_conflict_path("deck.pptx", "Tablet"), "deck (Tablet).pptx");
    }
}
