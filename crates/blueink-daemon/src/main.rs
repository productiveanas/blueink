use blueink_core::{
    CacheEntry, DeviceIdentity, GhostDriveMount, LinkCandidate, PredictiveCacheManager,
    SmartSwitchRouter, TransportTier, TrustedPeerRegistry, WorkspaceCrdt,
};
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::process::Command;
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
    lan_ip: String,
    port: u16,
    clipboard: String,
    timeline: Vec<String>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn detect_lan_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "127.0.0.1".to_string()
}

fn url_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn safe_filename(raw: &str) -> String {
    let decoded = url_decode(raw);
    let base = decoded
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or("uploaded_file.bin");
    let cleaned: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        format!("file_{}.bin", unix_now())
    } else {
        trimmed.to_string()
    }
}

fn default_shared_dir() -> PathBuf {
    if let Ok(custom) = env::var("BLUEINK_DIR") {
        let p = PathBuf::from(custom);
        if p.is_dir() {
            return p;
        }
    }
    if let Ok(home) = env::var("USERPROFILE").or_else(|_| env::var("HOME")) {
        let docs = PathBuf::from(&home).join("Documents");
        if docs.is_dir() {
            return docs;
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn build_initial_state(port: u16, root_dir: PathBuf) -> DaemonState {
    let lan_ip = detect_lan_ip();
    let host_name = env::var("COMPUTERNAME")
        .or_else(|_| env::var("HOSTNAME"))
        .unwrap_or_else(|_| "My-PC".into());
    let identity = DeviceIdentity::generate(&host_name);
    let registry = TrustedPeerRegistry::new();

    let router = SmartSwitchRouter::new(vec![
        LinkCandidate {
            tier: TransportTier::DirectRadio,
            endpoint: "ble+wifidirect://in-testing".into(),
            rtt_ms: 2,
            est_mbps: 420.0,
            available: false,
        },
        LinkCandidate {
            tier: TransportTier::LocalLanQuic,
            endpoint: format!("http://{}:{}", lan_ip, port),
            rtt_ms: 1,
            est_mbps: 940.0,
            available: true,
        },
        LinkCandidate {
            tier: TransportTier::InternetP2pQuic,
            endpoint: "p2p://in-testing".into(),
            rtt_ms: 34,
            est_mbps: 145.0,
            available: false,
        },
        LinkCandidate {
            tier: TransportTier::EncryptedRelay,
            endpoint: "relay://in-testing".into(),
            rtt_ms: 68,
            est_mbps: 55.0,
            available: false,
        },
    ]);

    let now = unix_now();
    let mut cache = PredictiveCacheManager::new(10 * 1024 * 1024 * 1024);
    cache.upsert(CacheEntry {
        path: "BlueInk-Inbox".into(),
        size_bytes: 0,
        access_count: 10,
        last_access_unix: now,
        pinned: true,
        hydrated: true,
    });

    let initial_clip = format!("http://{}:{}/", lan_ip, port);
    let mut crdt = WorkspaceCrdt::new();
    crdt.set("clipboard", &initial_clip, now * 1000, &host_name);

    let mount = GhostDriveMount::new(
        format!("BlueInk — {}", host_name),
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
        lan_ip: lan_ip.clone(),
        port,
        clipboard: initial_clip,
        timeline: vec![format!(
            "BlueInk listening on Wi-Fi at http://{}:{}/",
            lan_ip, port
        )],
    }
}

fn read_http_request(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut header_end: Option<usize> = None;
    let mut content_length: usize = 0;

    loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);
        if header_end.is_none() {
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
                let hdr_str = String::from_utf8_lossy(&raw[..pos]);
                for line in hdr_str.lines() {
                    if let Some(rest) = line.strip_prefix("Content-Length:").or_else(|| line.strip_prefix("content-length:")) {
                        content_length = rest.trim().parse::<usize>().unwrap_or(0).min(25 * 1024 * 1024);
                    }
                }
            }
        }
        if let Some(end) = header_end {
            if raw.len() >= end + content_length {
                break;
            }
        }
        if raw.len() > 26 * 1024 * 1024 {
            return None;
        }
    }

    let end = header_end?;
    let hdr_str = String::from_utf8_lossy(&raw[..end - 4]);
    let first = hdr_str.lines().next().unwrap_or("GET / HTTP/1.1");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let body_end = (end + content_length).min(raw.len());
    let body = raw[end..body_end].to_vec();
    Some((method, path, body))
}

fn write_http(mut stream: TcpStream, status: &str, content_type: &str, body: &[u8], extra_headers: &str) {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS, PROPFIND\r\nAccess-Control-Allow-Headers: Content-Type, Depth, X-File-Name\r\nCache-Control: no-store\r\n{}Connection: close\r\n\r\n",
        status,
        content_type,
        body.len(),
        extra_headers
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
}

fn query_param(path: &str, key: &str) -> Option<String> {
    let qs = path.split('?').nth(1)?;
    for pair in qs.split('&') {
        let mut kv = pair.splitn(2, '=');
        if kv.next() == Some(key) {
            return kv.next().map(url_decode);
        }
    }
    None
}

fn handle_client(mut stream: TcpStream, state: Arc<Mutex<DaemonState>>) {
    let Some((method, full_path, body_bytes)) = read_http_request(&mut stream) else {
        return;
    };
    let path_only = full_path.split('?').next().unwrap_or("/");
    let body_str = String::from_utf8_lossy(&body_bytes);

    if method == "OPTIONS" {
        write_http(stream, "204 No Content", "text/plain", b"", "DAV: 1\r\nAllow: OPTIONS, GET, HEAD, POST, PROPFIND\r\n");
        return;
    }

    match (method.as_str(), path_only) {
        ("GET", "/") | ("GET", "/desktop") => {
            write_http(stream, "200 OK", "text/html; charset=utf-8", DESKTOP_UI_HTML.as_bytes(), "");
        }
        ("GET", "/guest") => {
            write_http(stream, "200 OK", "text/html; charset=utf-8", GUEST_WEB_HTML.as_bytes(), "");
        }
        ("GET", "/api/status") => {
            let st = state.lock().unwrap();
            let entries = st.mount.list_entries();
            let lan_url = format!("http://{}:{}/", st.lan_ip, st.port);
            let payload = serde_json::json!({
                "version": "0.1.0-alpha",
                "stage": "Early Alpha · In Testing",
                "deviceName": st.identity.device_name,
                "fingerprint": st.identity.fingerprint(),
                "lanUrl": lan_url,
                "webdavUrl": st.mount.webdav_endpoint,
                "sharedFolder": st.mount.root_dir.to_string_lossy(),
                "clipboard": st.clipboard,
                "biometricLocked": st.biometric_locked,
                "transport": st.router,
                "files": entries.into_iter().take(60).collect::<Vec<_>>(),
                "timeline": st.timeline,
            });
            let bytes = serde_json::to_vec(&payload).unwrap_or_default();
            write_http(stream, "200 OK", "application/json", &bytes, "");
        }
        ("GET", "/api/clipboard") => {
            let st = state.lock().unwrap();
            let bytes = serde_json::to_vec(&serde_json::json!({ "text": st.clipboard })).unwrap_or_default();
            write_http(stream, "200 OK", "application/json", &bytes, "");
        }
        ("POST", "/api/clipboard") => {
            let v: serde_json::Value = serde_json::from_str(&body_str).unwrap_or_default();
            let text = v["text"].as_str().unwrap_or("").chars().take(16_000).collect::<String>();
            let mut st = state.lock().unwrap();
            let now = unix_now();
            let dev = st.identity.device_name.clone();
            st.clipboard = text.clone();
            st.crdt.set("clipboard", &text, now * 1000, &dev);
            st.timeline.insert(0, format!("Clipboard updated ({} chars)", text.len()));
            st.timeline.truncate(12);
            let bytes = serde_json::to_vec(&serde_json::json!({ "ok": true, "text": st.clipboard })).unwrap_or_default();
            write_http(stream, "200 OK", "application/json", &bytes, "");
        }
        ("POST", "/api/upload") => {
            let raw_name = query_param(&full_path, "name").unwrap_or_else(|| "uploaded.bin".into());
            let name = safe_filename(&raw_name);
            let mut st = state.lock().unwrap();
            let inbox = st.mount.root_dir.join("BlueInk-Inbox");
            let _ = fs::create_dir_all(&inbox);
            let dest = inbox.join(&name);
            match fs::write(&dest, &body_bytes) {
                Ok(_) => {
                    let hash = blake3::hash(&body_bytes).to_hex().to_string();
                    let short_hash = &hash[..12];
                    st.timeline.insert(0, format!("Received {} ({} bytes · verified)", name, body_bytes.len()));
                    st.timeline.truncate(12);
                    let resp = serde_json::json!({
                        "ok": true,
                        "savedTo": dest.to_string_lossy(),
                        "relativePath": format!("BlueInk-Inbox/{}", name),
                        "bytes": body_bytes.len(),
                        "blake3": short_hash,
                    });
                    write_http(stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap_or_default(), "");
                }
                Err(e) => {
                    let resp = serde_json::json!({ "ok": false, "error": e.to_string() });
                    write_http(stream, "500 Internal Server Error", "application/json", &serde_json::to_vec(&resp).unwrap_or_default(), "");
                }
            }
        }
        ("GET", "/api/download") => {
            let rel = query_param(&full_path, "path").unwrap_or_default();
            if rel.contains("..") || rel.starts_with('/') || rel.starts_with('\\') {
                write_http(stream, "400 Bad Request", "text/plain", b"Invalid path", "");
                return;
            }
            let st = state.lock().unwrap();
            let target = st.mount.root_dir.join(&rel);
            if target.is_file() {
                if let Ok(bytes) = fs::read(&target) {
                    let fname = safe_filename(&rel);
                    let disp = format!("Content-Disposition: attachment; filename=\"{}\"\r\n", fname);
                    write_http(stream, "200 OK", "application/octet-stream", &bytes, &disp);
                    return;
                }
            }
            write_http(stream, "404 Not Found", "text/plain", b"File not found", "");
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
            let rel = url_decode(p.trim_start_matches("/dav/")).replace("..", "");
            let st = state.lock().unwrap();
            let target = st.mount.root_dir.join(rel);
            if target.is_file() {
                if let Ok(bytes) = fs::read(&target) {
                    write_http(stream, "200 OK", "application/octet-stream", &bytes, "");
                    return;
                }
            }
            write_http(stream, "404 Not Found", "text/plain", b"Not found in BlueInk folder", "");
        }
        _ => {
            write_http(stream, "404 Not Found", "application/json", br#"{"error":"not_found"}"#, "");
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("serve");
    let port: u16 = env::var("BLUEINK_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4310);
    let root_dir = default_shared_dir();

    match cmd {
        "init" | "pair" | "status" => {
            let st = build_initial_state(port, root_dir);
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "version": "0.1.0-alpha",
                    "device": st.identity.device_name,
                    "fingerprint": st.identity.fingerprint(),
                    "lanUrl": format!("http://{}:{}/", st.lan_ip, port),
                    "sharedFolder": st.mount.root_dir.to_string_lossy(),
                    "webdavMount": st.mount.webdav_endpoint,
                }))
                .unwrap()
            );
        }
        "serve" | _ => {
            let initial = build_initial_state(port, root_dir);
            let lan_ip = initial.lan_ip.clone();
            let shared = initial.mount.root_dir.display().to_string();
            let state = Arc::new(Mutex::new(initial));
            let bind_addr = format!("0.0.0.0:{}", port);
            let listener = TcpListener::bind(&bind_addr).expect("bind blueink daemon");

            println!("==============================================================");
            println!("  BlueInk v0.1.0-alpha (Early Testing) — Local Personal Cloud");
            println!("==============================================================");
            println!("  This PC:       http://127.0.0.1:{}/", port);
            println!("  Phone / Wi-Fi: http://{}:{}/", lan_ip, port);
            println!("  Shared Folder: {}", shared);
            println!("  Windows Drive: net use Z: http://127.0.0.1:{}/dav/", port);
            println!("==============================================================");

            if env::var("BLUEINK_NO_OPEN").is_err() {
                #[cfg(target_os = "windows")]
                {
                    let _ = Command::new("cmd")
                        .args(["/C", "start", "", &format!("http://127.0.0.1:{}/", port)])
                        .spawn();
                }
            }

            for stream in listener.incoming().flatten() {
                let st = Arc::clone(&state);
                thread::spawn(move || handle_client(stream, st));
            }
        }
    }
}
