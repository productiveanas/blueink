use blueink_core::{
    CacheEntry, DeviceIdentity, GhostDriveMount, LinkCandidate, PredictiveCacheManager,
    SmartSwitchRouter, TransportTier, TrustedPeerRegistry, WorkspaceCrdt,
};
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

const DESKTOP_UI_HTML: &str = include_str!("../ui/desktop.html");
const GUEST_WEB_HTML: &str = include_str!("../ui/guest.html");

struct DaemonState {
    identity: DeviceIdentity,
    registry: TrustedPeerRegistry,
    router: SmartSwitchRouter,
    cache: PredictiveCacheManager,
    crdt: WorkspaceCrdt,
    mount: GhostDriveMount,
    biometric_locked: bool,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn build_initial_state(port: u16, root_dir: PathBuf) -> DaemonState {
    let identity = DeviceIdentity::generate("Anas-Workstation");
    let mut registry = TrustedPeerRegistry::new();

    // Seed two realistic paired personal hardware devices with real Ed25519 keys
    let phone = DeviceIdentity::generate("Pixel-9-Pro (Mobile)");
    let phone_ticket = phone.create_pairing_ticket("192.168.1.48:4433", 600);
    let _ = registry.pair_from_ticket(&phone_ticket, true);

    let ultrabook = DeviceIdentity::generate("ThinkPad-X1 (Field)");
    let lap_ticket = ultrabook.create_pairing_ticket("192.168.1.63:4433", 600);
    let _ = registry.pair_from_ticket(&lap_ticket, false);

    let router = SmartSwitchRouter::new(vec![
        LinkCandidate {
            tier: TransportTier::DirectRadio,
            endpoint: "ble+wifidirect://peer-radio".into(),
            rtt_ms: 2,
            est_mbps: 420.0,
            available: false,
        },
        LinkCandidate {
            tier: TransportTier::LocalLanQuic,
            endpoint: format!("quic://192.168.1.42:{}", port + 100),
            rtt_ms: 1,
            est_mbps: 940.0,
            available: true,
        },
        LinkCandidate {
            tier: TransportTier::InternetP2pQuic,
            endpoint: "quic+ice://holepunch.peer:4433".into(),
            rtt_ms: 34,
            est_mbps: 145.0,
            available: true,
        },
        LinkCandidate {
            tier: TransportTier::EncryptedRelay,
            endpoint: "https://relay.blueink.dev/e2e".into(),
            rtt_ms: 68,
            est_mbps: 55.0,
            available: true,
        },
    ]);

    let now = unix_now();
    let mut cache = PredictiveCacheManager::new(10 * 1024 * 1024 * 1024); // 10 GB default cap
    cache.upsert(CacheEntry {
        path: "Cargo.toml".into(),
        size_bytes: 280,
        access_count: 24,
        last_access_unix: now.saturating_sub(120),
        pinned: true,
        hydrated: true,
    });
    cache.upsert(CacheEntry {
        path: "README.md".into(),
        size_bytes: 4_800,
        access_count: 19,
        last_access_unix: now.saturating_sub(300),
        pinned: true,
        hydrated: true,
    });
    cache.upsert(CacheEntry {
        path: "SECURITY.md".into(),
        size_bytes: 3_100,
        access_count: 11,
        last_access_unix: now.saturating_sub(900),
        pinned: false,
        hydrated: false,
    });

    let mut crdt = WorkspaceCrdt::new();
    crdt.set("clipboard", "net use Z: http://127.0.0.1:4310/dav", now * 1000, "Anas-Workstation");
    crdt.set("active_workspace", "blueink/crates/blueink-core", now * 1000, "Anas-Workstation");

    let mount = GhostDriveMount::new(
        "BlueInk — Anas-Workstation",
        root_dir,
        format!("http://127.0.0.1:{}/dav/", port),
    );

    DaemonState {
        identity,
        registry,
        router,
        cache,
        crdt,
        mount,
        biometric_locked: false,
    }
}

fn write_http(mut stream: TcpStream, status: &str, content_type: &str, body: &[u8], extra_headers: &str) {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS, PROPFIND\r\nAccess-Control-Allow-Headers: Content-Type, Depth\r\nCache-Control: no-store\r\n{}Connection: close\r\n\r\n",
        status,
        content_type,
        body.len(),
        extra_headers
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
}

fn handle_client(mut stream: TcpStream, state: Arc<Mutex<DaemonState>>) {
    let mut buf = [0u8; 8192];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req_str.lines();
    let first = lines.next().unwrap_or("GET / HTTP/1.1");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    let body_raw = req_str.split("\r\n\r\n").nth(1).unwrap_or("");

    if method == "OPTIONS" {
        write_http(stream, "204 No Content", "text/plain", b"", "DAV: 1\r\nAllow: OPTIONS, GET, HEAD, PROPFIND\r\n");
        return;
    }

    match (method, path) {
        ("GET", "/") | ("GET", "/desktop") => {
            write_http(stream, "200 OK", "text/html; charset=utf-8", DESKTOP_UI_HTML.as_bytes(), "");
        }
        ("GET", "/guest") => {
            write_http(stream, "200 OK", "text/html; charset=utf-8", GUEST_WEB_HTML.as_bytes(), "");
        }
        ("GET", "/api/status") => {
            let st = state.lock().unwrap();
            let ticket = st.identity.create_pairing_ticket(&st.router.active_endpoint, 300);
            let entries = st.mount.list_entries();
            let plan = st.cache.compute_plan(unix_now());
            let payload = serde_json::json!({
                "deviceName": st.identity.device_name,
                "publicKeyHex": st.identity.public_key_hex(),
                "fingerprint": st.identity.fingerprint(),
                "biometricLocked": st.biometric_locked,
                "pairingTicket": ticket,
                "peers": st.registry.list(),
                "transport": st.router,
                "mount": st.mount,
                "files": entries,
                "cachePlan": plan,
                "crdt": st.crdt,
                "conflictExample": WorkspaceCrdt::resolve_binary_conflict("designs/architecture_v3.fig", "ThinkPad-X1"),
            });
            let bytes = serde_json::to_vec(&payload).unwrap_or_default();
            write_http(stream, "200 OK", "application/json", &bytes, "");
        }
        ("POST", "/api/transport/toggle") => {
            let v: serde_json::Value = serde_json::from_str(body_raw).unwrap_or_default();
            let tier_name = v["tier"].as_str().unwrap_or("");
            let avail = v["available"].as_bool().unwrap_or(true);
            let tier = match tier_name {
                "DirectRadio" => Some(TransportTier::DirectRadio),
                "LocalLanQuic" => Some(TransportTier::LocalLanQuic),
                "InternetP2pQuic" => Some(TransportTier::InternetP2pQuic),
                "EncryptedRelay" => Some(TransportTier::EncryptedRelay),
                _ => None,
            };
            let mut st = state.lock().unwrap();
            if let Some(t) = tier {
                st.router.set_tier_availability(t, avail);
            }
            let bytes = serde_json::to_vec(&st.router).unwrap_or_default();
            write_http(stream, "200 OK", "application/json", &bytes, "");
        }
        ("POST", "/api/cache/cap") => {
            let v: serde_json::Value = serde_json::from_str(body_raw).unwrap_or_default();
            let gb = v["capGb"].as_u64().unwrap_or(10).clamp(1, 500);
            let mut st = state.lock().unwrap();
            st.cache.cap_bytes = gb * 1024 * 1024 * 1024;
            let plan = st.cache.compute_plan(unix_now());
            let bytes = serde_json::to_vec(&plan).unwrap_or_default();
            write_http(stream, "200 OK", "application/json", &bytes, "");
        }
        ("POST", "/api/biometric/toggle") => {
            let mut st = state.lock().unwrap();
            st.biometric_locked = !st.biometric_locked;
            let bytes = serde_json::to_vec(&serde_json::json!({ "biometricLocked": st.biometric_locked })).unwrap_or_default();
            write_http(stream, "200 OK", "application/json", &bytes, "");
        }
        ("PROPFIND", p) if p.starts_with("/dav") => {
            let st = state.lock().unwrap();
            let entries = st.mount.list_entries();
            let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">");
            xml.push_str("<D:response><D:href>/dav/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
            for e in entries.iter().take(60) {
                let res_type = if e.is_dir { "<D:collection/>" } else { "" };
                xml.push_str(&format!(
                    "<D:response><D:href>/dav/{}</D:href><D:propstat><D:prop><D:resourcetype>{}</D:resourcetype><D:getcontentlength>{}</D:getcontentlength></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                    e.relative_path, res_type, e.size_bytes
                ));
            }
            xml.push_str("</D:multistatus>");
            write_http(stream, "207 Multi-Status", "application/xml; charset=utf-8", xml.as_bytes(), "DAV: 1\r\n");
        }
        ("GET", p) if p.starts_with("/dav/") => {
            let rel = p.trim_start_matches("/dav/").replace("..", "");
            let st = state.lock().unwrap();
            let target = st.mount.root_dir.join(rel);
            if target.is_file() {
                if let Ok(bytes) = fs::read(&target) {
                    write_http(stream, "200 OK", "application/octet-stream", &bytes, "");
                    return;
                }
            }
            write_http(stream, "404 Not Found", "text/plain", b"Not found in Ghost Drive", "");
        }
        _ => {
            write_http(stream, "404 Not Found", "application/json", br#"{"error":"not_found"}"#, "");
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("status");
    let port: u16 = env::var("BLUEINK_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4310);
    let root_dir = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    match cmd {
        "init" | "pair" | "status" => {
            let st = build_initial_state(port, root_dir);
            let ticket = st.identity.create_pairing_ticket(&st.router.active_endpoint, 300);
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "command": cmd,
                    "device": st.identity.device_name,
                    "fingerprint": st.identity.fingerprint(),
                    "activeTransport": st.router.active_tier,
                    "webdavMount": st.mount.webdav_endpoint,
                    "pairingTicket": ticket,
                }))
                .unwrap()
            );
        }
        "mount" => {
            println!("BlueInk Ghost Drive Windows Mount Instructions:");
            println!("  1. Start daemon: blueink serve");
            println!("  2. Map native drive in File Explorer: net use Z: http://127.0.0.1:{}/dav", port);
            println!("  3. Zero-install Guest Web Access: http://127.0.0.1:{}/guest", port);
        }
        "serve" => {
            let state = Arc::new(Mutex::new(build_initial_state(port, root_dir)));
            let addr = format!("127.0.0.1:{}", port);
            let listener = TcpListener::bind(&addr).expect("bind blueink daemon");
            println!("[blueink-daemon] Control Center UI:  http://{}/", addr);
            println!("[blueink-daemon] Zero-Install Guest: http://{}/guest", addr);
            println!("[blueink-daemon] Ghost Drive WebDAV: http://{}/dav/", addr);
            for stream in listener.incoming().flatten() {
                let st = Arc::clone(&state);
                thread::spawn(move || handle_client(stream, st));
            }
        }
        _ => {
            eprintln!("Usage: blueink <init|pair|status|mount|serve>");
        }
    }
}
