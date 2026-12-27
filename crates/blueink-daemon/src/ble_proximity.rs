use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// Canonical BlueInk BLE Proximity Service UUID (128-bit).
pub const BLUEINK_BLE_SERVICE_UUID: &str = "0000b1e1-0000-1000-8000-00805f9b34fb";
/// RSSI threshold corresponding to roughly 30–50 cm close-range tap handoff.
pub const BLE_CLOSE_RSSI_DBM: i32 = -58;
pub const BLE_TTL_SECS: u64 = 15;
const BEACON_MAGIC: [u8; 2] = [0xB1, 0xEC];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BleNearbyPeer {
    pub fingerprint_hex: String,
    pub pair_code: String,
    pub device_name: String,
    pub rssi_dbm: i32,
    pub close_range: bool,
    pub last_seen_unix: u64,
}

#[derive(Debug, Clone, Default)]
pub struct BleState {
    pub enabled: bool,
    pub peers: HashMap<String, BleNearbyPeer>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Encodes a compact 16-byte BlueInk BLE advertising payload:
/// `[0..2] magic 0xB1 0xEC | [2] version=1 | [3..9] 6-digit ASCII code | [9..16] 7-byte fingerprint prefix`
pub fn encode_ble_beacon(pair_code: &str, fingerprint_hex: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..2].copy_from_slice(&BEACON_MAGIC);
    out[2] = 1;
    let digits: Vec<u8> = pair_code
        .bytes()
        .filter(|b| b.is_ascii_digit())
        .take(6)
        .collect();
    for (i, b) in digits.iter().enumerate() {
        out[3 + i] = *b;
    }
    let clean_fp = fingerprint_hex.trim().to_ascii_lowercase();
    if let Ok(fp_bytes) = hex::decode(&clean_fp) {
        let take = fp_bytes.len().min(7);
        out[9..9 + take].copy_from_slice(&fp_bytes[..take]);
    }
    out
}

pub fn decode_ble_beacon(bytes: &[u8]) -> Option<(String, String)> {
    if bytes.len() < 16 || bytes[0..2] != BEACON_MAGIC || bytes[2] != 1 {
        return None;
    }
    let code_bytes = &bytes[3..9];
    let code = String::from_utf8(code_bytes.iter().copied().filter(|&b| b != 0).collect()).ok()?;
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let fp_hex = hex::encode(&bytes[9..16]);
    Some((code, fp_hex))
}

impl BleState {
    pub fn prune(&mut self, now_unix: u64) {
        self.peers
            .retain(|_, p| now_unix.saturating_sub(p.last_seen_unix) <= BLE_TTL_SECS);
    }

    pub fn record_peer(
        &mut self,
        fingerprint_hex: &str,
        pair_code: &str,
        device_name: &str,
        rssi_dbm: i32,
    ) {
        let now = unix_now();
        self.prune(now);
        let fp = fingerprint_hex.trim().to_ascii_lowercase();
        if fp.is_empty() {
            return;
        }
        self.peers.insert(
            fp.clone(),
            BleNearbyPeer {
                fingerprint_hex: fp,
                pair_code: pair_code.trim().to_string(),
                device_name: if device_name.trim().is_empty() {
                    "Nearby BlueInk Device".into()
                } else {
                    device_name.trim().to_string()
                },
                rssi_dbm,
                close_range: rssi_dbm >= BLE_CLOSE_RSSI_DBM,
                last_seen_unix: now,
            },
        );
    }

    pub fn list_nearby(&mut self) -> Vec<BleNearbyPeer> {
        self.prune(unix_now());
        let mut v: Vec<BleNearbyPeer> = self.peers.values().cloned().collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.rssi_dbm));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ble_beacon_roundtrip_and_proximity_threshold() {
        let frame = encode_ble_beacon("482913", "aabbccddeeff001122");
        let (code, fp) = decode_ble_beacon(&frame).unwrap();
        assert_eq!(code, "482913");
        assert_eq!(fp, "aabbccddeeff00");
        assert!(decode_ble_beacon(&[0u8; 4]).is_none());

        let mut st = BleState::default();
        st.record_peer("aabbccddeeff00", "482913", "Pixel 9", -52);
        st.record_peer("11223344556677", "998877", "Far Phone", -78);
        let list = st.list_nearby();
        assert_eq!(list.len(), 2);
        assert!(list[0].close_range);
        assert!(!list[1].close_range);
    }
}
