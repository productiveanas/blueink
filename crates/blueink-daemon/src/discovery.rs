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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_code: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_lan_url: Option<String>,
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
    let mut base = format!(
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
    );
    if let Some(ref rc) = b.relay_code {
        if !rc.is_empty() {
            base.push('|');
            base.push_str(rc);
        }
    }
    base
}

fn is_rfc1918_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
}

/// Prefers the real UDP sender IPv4 when it is a private LAN address so stale/virtual
/// interface IPs advertised inside beacons never cause direct-Wi-Fi connection timeouts.
pub fn resolve_reachable_lan_url(src_ip: std::net::IpAddr, beacon: &LanBeacon) -> (String, Option<String>) {
    let scheme = if beacon.tls { "https" } else { "http" };
    if let std::net::IpAddr::V4(v4) = src_ip {
        if is_rfc1918_ipv4(v4) {
            let derived = format_origin(scheme, &v4.to_string(), beacon.port);
            let fallback = if !beacon.lan_url.is_empty()
                && beacon.lan_url.trim_end_matches('/') != derived.trim_end_matches('/')
            {
                Some(beacon.lan_url.clone())
            } else {
                None
            };
            return (derived, fallback);
        }
    }
    (beacon.lan_url.clone(), None)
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
    sign_beacon_with_relay(identity, lan_url, mdns_url, local_phrase, os_label, tls, port, version, now_unix, None)
}

#[allow(clippy::too_many_arguments)]
pub fn sign_beacon_with_relay(
    identity: &DeviceIdentity,
    lan_url: &str,
    mdns_url: &str,
    local_phrase: &str,
    os_label: &str,
    tls: bool,
    port: u16,
    version: &str,
    now_unix: u64,
    relay_code: Option<String>,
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
        relay_code: relay_code.filter(|s| !s.is_empty()),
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
    pub relay_code: Option<String>,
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
            if let Ok((n, src_addr)) = sock.recv_from(&mut buf) {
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
                        let (reachable_lan_url, fallback_lan_url) =
                            resolve_reachable_lan_url(src_addr.ip(), &beacon);
                        let mut map = recv_peers.lock().unwrap();
                        prune_expired_peers(&mut map, now);
                        map.insert(
                            beacon.fingerprint.clone(),
                            DiscoveredPeer {
                                device_name: beacon.device_name,
                                fingerprint: beacon.fingerprint,
                                public_key_hex: beacon.public_key_hex,
                                lan_url: reachable_lan_url,
                                mdns_url,
                                local_phrase: beacon.local_phrase,
                                os_label: beacon.os_label,
                                tls: beacon.tls,
                                port: beacon.port,
                                version: beacon.version,
                                relay_code: beacon.relay_code,
                                fallback_lan_url,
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
            let (lan_url, phrase, paused, relay_code) = {
                let d = cfg.dynamic.lock().unwrap();
                (d.lan_url.clone(), d.local_phrase.clone(), d.paused, d.relay_code.clone())
            };
            if !paused {
                let scheme = if cfg.tls { "https" } else { "http" };
                let mdns_url = format_origin(scheme, &format!("{}.local", phrase), cfg.port);
                let beacon = sign_beacon_with_relay(
                    &cfg.identity,
                    &lan_url,
                    &mdns_url,
                    &phrase,
                    &cfg.os_label,
                    cfg.tls,
                    cfg.port,
                    &cfg.version,
                    unix_now(),
                    relay_code,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn v212_beacon_without_relay_code_verifies_and_deserializes() {
        let id = DeviceIdentity::generate("Desk-PC");
        let b = sign_beacon(&id, "http://192.168.1.25:4310/", "http://imonline.local:4310/", "imonline", "windows", false, 4310, "2.1.2", 1_700_000_000);
        assert!(b.relay_code.is_none());
        let json = serde_json::to_string(&b).unwrap();
        assert!(!json.contains("relay_code"));
        let decoded: LanBeacon = serde_json::from_str(&json).unwrap();
        assert!(decoded.relay_code.is_none());
        assert!(verify_beacon(&decoded, 1_700_000_010));
    }

    #[test]
    fn beacon_with_relay_code_signs_and_verifies_and_detects_tamper() {
        let id = DeviceIdentity::generate("Desk-PC");
        let mut b = sign_beacon_with_relay(
            &id,
            "http://192.168.1.25:4310/",
            "http://imonline.local:4310/",
            "imonline",
            "windows",
            false,
            4310,
            "2.1.3",
            1_700_000_000,
            Some("482910".into()),
        );
        assert!(verify_beacon(&b, 1_700_000_005));
        b.relay_code = Some("999999".into());
        assert!(!verify_beacon(&b, 1_700_000_005));
    }

    #[test]
    fn resolve_reachable_lan_url_prefers_real_udp_sender_ipv4() {
        let id = DeviceIdentity::generate("Desk-PC");
        let b = sign_beacon(&id, "http://192.168.56.1:4310/", "http://imonline.local:4310/", "imonline", "windows", false, 4310, "2.1.3", 1_700_000_000);
        let (primary, fallback) = resolve_reachable_lan_url(IpAddr::V4(Ipv4Addr::new(10, 191, 10, 150)), &b);
        assert_eq!(primary, "http://10.191.10.150:4310/");
        assert_eq!(fallback.as_deref(), Some("http://192.168.56.1:4310/"));
    }
}
