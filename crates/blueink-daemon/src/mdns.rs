use crate::discovery::DiscoveredPeer;
use crate::network::format_origin;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

pub const SERVICE_TYPE: &str = "_blueink._tcp.local.";

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub struct MdnsHandle {
    daemon: Option<ServiceDaemon>,
    current_fullname: Option<String>,
    device_name: String,
    fingerprint: String,
    public_key_hex: String,
    os_label: String,
    version: String,
    tls: bool,
    port: u16,
}

impl MdnsHandle {
    /// Starts an RFC 6762 mDNS responder + peer browser advertising `<phrase>.local.`
    /// and `_blueink._tcp.local.` across local Wi-Fi/Ethernet interfaces.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        phrase: &str,
        ip: &str,
        port: u16,
        tls: bool,
        device_name: &str,
        fingerprint: &str,
        public_key_hex: &str,
        os_label: &str,
        version: &str,
        peers: Arc<Mutex<HashMap<String, DiscoveredPeer>>>,
    ) -> Self {
        let mut handle = Self {
            daemon: None,
            current_fullname: None,
            device_name: device_name.to_string(),
            fingerprint: fingerprint.to_string(),
            public_key_hex: public_key_hex.to_string(),
            os_label: os_label.to_string(),
            version: version.to_string(),
            tls,
            port,
        };

        let Ok(daemon) = ServiceDaemon::new() else {
            return handle;
        };

        let own_fp = fingerprint.to_string();
        if let Ok(receiver) = daemon.browse(SERVICE_TYPE) {
            thread::spawn(move || {
                while let Ok(event) = receiver.recv() {
                    if let ServiceEvent::ServiceResolved(info) = event {
                        let txt = info.get_properties();
                        let fp = txt.get_property_val_str("fp").unwrap_or("").to_string();
                        if fp.is_empty() || fp == own_fp {
                            continue;
                        }
                        let phrase = txt
                            .get_property_val_str("phrase")
                            .unwrap_or("blueink")
                            .to_string();
                        let dev = txt
                            .get_property_val_str("device")
                            .unwrap_or("Nearby Device")
                            .to_string();
                        let os = txt
                            .get_property_val_str("os")
                            .unwrap_or("desktop")
                            .to_string();
                        let pub_hex = txt.get_property_val_str("pub").unwrap_or("").to_string();
                        let ver = txt.get_property_val_str("ver").unwrap_or("1.0.0").to_string();
                        let peer_tls = txt.get_property_val_str("tls").unwrap_or("0") == "1";
                        let peer_port = info.get_port();
                        let Some(addr) = info.get_addresses_v4().into_iter().next() else {
                            continue;
                        };
                        let scheme = if peer_tls { "https" } else { "http" };
                        let lan_url = format_origin(scheme, &addr.to_string(), peer_port);
                        let mdns_url = format_origin(scheme, &format!("{}.local", phrase), peer_port);
                        let mut map = peers.lock().unwrap();
                        map.insert(
                            fp.clone(),
                            DiscoveredPeer {
                                device_name: dev,
                                fingerprint: fp,
                                public_key_hex: pub_hex,
                                lan_url,
                                fallback_lan_url: None,
                                mdns_url,
                                local_phrase: phrase,
                                os_label: os,
                                tls: peer_tls,
                                port: peer_port,
                                version: ver,
                                relay_code: None,
                                last_seen_unix: unix_now(),
                            },
                        );
                    }
                }
            });
        }

        handle.daemon = Some(daemon);
        handle.register(phrase, ip);
        handle
    }

    /// Registers or re-registers `<phrase>.local.` with the active physical Wi-Fi IP.
    pub fn register(&mut self, phrase: &str, ip: &str) {
        let Some(ref daemon) = self.daemon else {
            return;
        };
        if let Some(old) = self.current_fullname.take() {
            let _ = daemon.unregister(&old);
        }
        let host_fqdn = format!("{}.local.", phrase);
        let short_fp: String = self.fingerprint.chars().take(6).collect();
        let instance_name = format!("{}-{}", phrase, short_fp);
        let mut props = HashMap::new();
        props.insert("phrase".into(), phrase.to_string());
        props.insert("device".into(), self.device_name.clone());
        props.insert("fp".into(), self.fingerprint.clone());
        props.insert("pub".into(), self.public_key_hex.clone());
        props.insert("os".into(), self.os_label.clone());
        props.insert("ver".into(), self.version.clone());
        props.insert("tls".into(), if self.tls { "1".into() } else { "0".into() });

        if let Ok(info) = ServiceInfo::new(
            SERVICE_TYPE,
            &instance_name,
            &host_fqdn,
            ip,
            self.port,
            Some(props),
        ) {
            self.current_fullname = Some(info.get_fullname().to_string());
            let _ = daemon.register(info);
        }
    }
}
