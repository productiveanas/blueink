use crate::network::{format_origin, physical_broadcast_addrs};
use blueink_core::DeviceIdentity;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::UdpSocket;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BEACON_MAX_SKEW_SECS: u64 = 60;
const PEER_TTL_SECS: u64 = 25;
const BROADCAST_INTERVAL_SECS: u64 = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanBeacon {
    pub device_name: String,
    pub fingerprint: String,
    pub public_key_hex: String,
    pub lan_url: String,
    #[serde(default)]
    pub mdns_url: String,
    #[serde(default)]
    pub local_phrase: String,
    #[serde(default = "default_os_label")]
    pub os_label: String,
    pub tls: bool,
    pub port: u16,
    pub version: String,
    pub timestamp_unix: u64,
    pub sig_hex: String,
}

fn default_os_label() -> String {
    "desktop".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredPeer {
    pub device_name: String,
    pub fingerprint: String,
    pub public_key_hex: String,
    pub lan_url: String,
    #[serde(default)]
    pub mdns_url: String,
    #[serde(default)]
    pub local_phrase: String,
    #[serde(default = "default_os_label")]
    pub os_label: String,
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
        "BLUEINK-BEACON-V2|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        b.device_name,
        b.fingerprint,
        b.public_key_hex,
        b.lan_url,
        b.local_phrase,
        b.os_label,
        b.tls,
        b.port,
        b.version,
        b.timestamp_unix
    )
}

#[allow(clippy::too_many_arguments)]
pub fn sign_beacon(
    identity: &DeviceIdentity,
    lan_url: &str,
    mdns_url: &str,
    local_phrase: &str,
    os_label: &str,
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
        mdns_url: mdns_url.to_string(),
        local_phrase: local_phrase.to_string(),
        os_label: os_label.to_string(),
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
    let msg = canonical_payload(beacon);
    DeviceIdentity::verify_bytes(&beacon.public_key_hex, msg.as_bytes(), &beacon.sig_hex)
}

pub fn prune_expired_peers(peers: &mut HashMap<String, DiscoveredPeer>, now_unix: u64) {
    peers.retain(|_, p| now_unix.saturating_sub(p.last_seen_unix) <= PEER_TTL_SECS);
}

pub struct DiscoveryDynamicState {
    pub lan_url: String,
    pub local_phrase: String,
    pub paused: bool,
}

#[derive(Clone)]
pub struct DiscoveryConfig {
    pub identity: DeviceIdentity,
    pub dynamic: Arc<Mutex<DiscoveryDynamicState>>,
    pub os_label: String,
    pub tls: bool,
    pub port: u16,
    pub version: String,
    pub discovery_port: u16,
}

/// Spawns Ed25519-signed UDP LAN discovery broadcasting across ALL physical IPv4 subnets.
pub fn spawn_lan_discovery(
    cfg: DiscoveryConfig,
    peers: Arc<Mutex<HashMap<String, DiscoveredPeer>>>,
) {
    let own_fp = cfg.identity.fingerprint();
    let recv_port = cfg.discovery_port;
    let recv_peers = Arc::clone(&peers);

    // Listener thread
    thread::spawn(move || {
        let Ok(sock) = UdpSocket::bind(("0.0.0.0", recv_port)) else {
            return;
        };
        let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
        let mut buf = [0u8; 4096];
        loop {
            if let Ok((n, _)) = sock.recv_from(&mut buf) {
                let now = unix_now();
                if let Ok(beacon) = serde_json::from_slice::<LanBeacon>(&buf[..n]) {
                    if beacon.fingerprint != own_fp && verify_beacon(&beacon, now) {
                        let scheme = if beacon.tls { "https" } else { "http" };
                        let mdns_url = if !beacon.mdns_url.is_empty() {
                            beacon.mdns_url.clone()
                        } else if !beacon.local_phrase.is_empty() {
                            format_origin(scheme, &format!("{}.local", beacon.local_phrase), beacon.port)
                        } else {
                            beacon.lan_url.clone()
                        };
                        let mut map = recv_peers.lock().unwrap();
                        prune_expired_peers(&mut map, now);
                        map.insert(
                            beacon.fingerprint.clone(),
                            DiscoveredPeer {
                                device_name: beacon.device_name,
                                fingerprint: beacon.fingerprint,
                                public_key_hex: beacon.public_key_hex,
                                lan_url: beacon.lan_url,
                                mdns_url,
                                local_phrase: beacon.local_phrase,
                                os_label: beacon.os_label,
                                tls: beacon.tls,
                                port: beacon.port,
                                version: beacon.version,
                                last_seen_unix: now,
                            },
                        );
                    }
                }
            }
        }
    });

    // Broadcaster thread across ALL physical subnets
    thread::spawn(move || {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
            return;
        };
        let _ = sock.set_broadcast(true);
        loop {
            let (lan_url, phrase, paused) = {
                let d = cfg.dynamic.lock().unwrap();
                (d.lan_url.clone(), d.local_phrase.clone(), d.paused)
            };
            if !paused {
                let scheme = if cfg.tls { "https" } else { "http" };
                let mdns_url = format_origin(scheme, &format!("{}.local", phrase), cfg.port);
                let beacon = sign_beacon(
                    &cfg.identity,
                    &lan_url,
                    &mdns_url,
                    &phrase,
                    &cfg.os_label,
                    cfg.tls,
                    cfg.port,
                    &cfg.version,
                    unix_now(),
                );
                if let Ok(payload) = serde_json::to_vec(&beacon) {
                    for bcast_ip in physical_broadcast_addrs() {
                        let target = format!("{}:{}", bcast_ip, cfg.discovery_port);
                        let _ = sock.send_to(&payload, &target);
                    }
                }
            }
            thread::sleep(Duration::from_secs(BROADCAST_INTERVAL_SECS));
        }
    });
}
