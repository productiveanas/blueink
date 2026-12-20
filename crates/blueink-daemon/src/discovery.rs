use blueink_core::DeviceIdentity;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::UdpSocket;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BEACON_MAX_SKEW_SECS: u64 = 60;
const PEER_TTL_SECS: u64 = 20;
const BROADCAST_INTERVAL_SECS: u64 = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanBeacon {
    pub device_name: String,
    pub fingerprint: String,
    pub public_key_hex: String,
    pub lan_url: String,
    pub tls: bool,
    pub port: u16,
    pub version: String,
    pub timestamp_unix: u64,
    pub sig_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredPeer {
    pub device_name: String,
    pub fingerprint: String,
    pub public_key_hex: String,
    pub lan_url: String,
    pub tls: bool,
    pub port: u16,
    pub version: String,
    pub last_seen_unix: u64,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn canonical_payload(b: &LanBeacon) -> String {
    format!(
        "BLUEINK-BEACON-V1|{}|{}|{}|{}|{}|{}|{}|{}",
        b.device_name,
        b.fingerprint,
        b.public_key_hex,
        b.lan_url,
        b.tls,
        b.port,
        b.version,
        b.timestamp_unix
    )
}

pub fn sign_beacon(
    identity: &DeviceIdentity,
    lan_url: &str,
    tls: bool,
    port: u16,
    version: &str,
    now_unix: u64,
) -> LanBeacon {
    let mut beacon = LanBeacon {
        device_name: identity.device_name.clone(),
        fingerprint: identity.fingerprint(),
        public_key_hex: identity.public_key_hex(),
        lan_url: lan_url.to_string(),
        tls,
        port,
        version: version.to_string(),
        timestamp_unix: now_unix,
        sig_hex: String::new(),
    };
    let msg = canonical_payload(&beacon);
    beacon.sig_hex = bytes_to_hex(&identity.sign_bytes(msg.as_bytes()));
    beacon
}

pub fn verify_beacon(beacon: &LanBeacon, now_unix: u64) -> bool {
    let age = now_unix.abs_diff(beacon.timestamp_unix);
    if age > BEACON_MAX_SKEW_SECS {
        return false;
    }
    if beacon.device_name.is_empty() || beacon.lan_url.is_empty() {
        return false;
    }
    let msg = canonical_payload(beacon);
    DeviceIdentity::verify_bytes(&beacon.public_key_hex, msg.as_bytes(), &beacon.sig_hex)
}

pub fn prune_expired_peers(peers: &mut HashMap<String, DiscoveredPeer>, now_unix: u64) {
    peers.retain(|_, p| now_unix.saturating_sub(p.last_seen_unix) <= PEER_TTL_SECS);
}

pub struct DiscoveryConfig {
    pub self_fingerprint: String,
    pub peers_store: Arc<Mutex<HashMap<String, DiscoveredPeer>>>,
    pub udp_port: u16,
    pub identity_secret: [u8; 32],
    pub device_name: String,
    pub lan_url: String,
    pub tls: bool,
    pub http_port: u16,
    pub version: &'static str,
}

/// Spawns lightweight non-fatal UDP LAN discovery threads (signed Ed25519 beacons).
/// If UDP broadcast or binding is blocked by a firewall, the daemon keeps running normally.
pub fn spawn_lan_discovery(cfg: DiscoveryConfig) {
    let rx_peers = Arc::clone(&cfg.peers_store);
    let rx_self_fp = cfg.self_fingerprint.clone();
    let udp_port = cfg.udp_port;

    // Receiver thread
    thread::spawn(move || {
        let Ok(sock) = UdpSocket::bind(format!("0.0.0.0:{}", udp_port)) else {
            return;
        };
        let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
        let mut buf = [0u8; 4096];
        loop {
            match sock.recv_from(&mut buf) {
                Ok((n, _)) => {
                    let now = unix_now();
                    if let Ok(beacon) = serde_json::from_slice::<LanBeacon>(&buf[..n]) {
                        if beacon.fingerprint != rx_self_fp && verify_beacon(&beacon, now) {
                            let mut map = rx_peers.lock().unwrap();
                            prune_expired_peers(&mut map, now);
                            map.insert(
                                beacon.fingerprint.clone(),
                                DiscoveredPeer {
                                    device_name: beacon.device_name,
                                    fingerprint: beacon.fingerprint,
                                    public_key_hex: beacon.public_key_hex,
                                    lan_url: beacon.lan_url,
                                    tls: beacon.tls,
                                    port: beacon.port,
                                    version: beacon.version,
                                    last_seen_unix: now,
                                },
                            );
                        }
                    }
                }
                Err(_) => {
                    let now = unix_now();
                    let mut map = rx_peers.lock().unwrap();
                    prune_expired_peers(&mut map, now);
                }
            }
        }
    });

    // Broadcaster thread
    thread::spawn(move || {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
            return;
        };
        if sock.set_broadcast(true).is_err() {
            return;
        }
        let target = format!("255.255.255.255:{}", cfg.udp_port);
        let id = DeviceIdentity::from_secret_bytes(cfg.device_name, cfg.identity_secret);
        loop {
            let beacon = sign_beacon(&id, &cfg.lan_url, cfg.tls, cfg.http_port, cfg.version, unix_now());
            if let Ok(bytes) = serde_json::to_vec(&beacon) {
                let _ = sock.send_to(&bytes, &target);
            }
            thread::sleep(Duration::from_secs(BROADCAST_INTERVAL_SECS));
        }
    });
}
