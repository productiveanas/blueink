use blueink_core::{DeviceIdentity, GhostDriveMount, WorkspaceCrdt};
use qrcode::{render::svg, QrCode};
use rand_core::{OsRng, RngCore};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

const DESKTOP_UI_HTML: &str = include_str!("../ui/desktop.html");
const GUEST_WEB_HTML: &str = include_str!("../ui/guest.html");

struct DaemonState {
    identity: DeviceIdentity,
    crdt: WorkspaceCrdt,
    mount: GhostDriveMount,
    lan_ip: String,
    port: u16,
    pair_pin: String,
    pair_token: String,
    sessions: HashSet<String>,
    clipboard: String,
    timeline: Vec<String>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random_hex(bytes_len: usize) -> String {
    let mut b = vec![0u8; bytes_len];
    OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

fn random_6_digit_pin() -> String {
    let n = OsRng.next_u32() % 1_000_000;
    format!("{:06}", n)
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

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn safe_filename(raw: &str) -> String {
    let decoded = url_decode(raw);
    let base = decoded
        .rsplit(['/', '\\'])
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

fn user_home_dir() -> PathBuf {
    env::var("USERPROFILE")
        .or_else(|_| env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn default_shared_dir() -> PathBuf {
    if let Ok(custom) = env::var("BLUEINK_DIR") {
        let p = PathBuf::from(custom);
        if p.is_dir() {
            return p;
        }
    }
    let docs = user_home_dir().join("Documents");
    if docs.is_dir() {
        return docs;
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn resolve_jailed_path(root: &Path, rel: &str) -> Option<PathBuf> {
    let clean_rel = rel.trim().trim_start_matches(['/', '\\']);
    if clean_rel.contains("..") {
        return None;
    }
    let canon_root = fs::canonicalize(root).ok()?;
    let candidate = if clean_rel.is_empty() {
        canon_root.clone()
    } else {
        canon_root.join(clean_rel)
    };
    let canon_target = fs::canonicalize(&candidate).ok()?;
    if canon_target.starts_with(&canon_root) {
        Some(canon_target)
    } else {
        None
    }
}

fn list_dir_entries(root: &Path, sub: &str) -> Vec<serde_json::Value> {
    let Some(dir) = resolve_jailed_path(root, sub) else {
        return vec![];
    };
    let Some(canon_root) = fs::canonicalize(root).ok() else {
        return vec![];
    };
    let Ok(rd) = fs::read_dir(&dir) else {
        return vec![];
    };
    let mut items = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let rel = path
            .strip_prefix(&canon_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        items.push(serde_json::json!({
            "name": name,
            "relativePath": rel,
            "isDir": meta.is_dir(),
            "sizeBytes": if meta.is_dir() { 0 } else { meta.len() },
        }));
    }
    items.sort_by(|a, b| {
        let da = a["isDir"].as_bool().unwrap_or(false);
        let db = b["isDir"].as_bool().unwrap_or(false);
        db.cmp(&da).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
        })
    });
    items.into_iter().take(120).collect()
}

fn build_initial_state(port: u16, root_dir: PathBuf) -> DaemonState {
    let lan_ip = detect_lan_ip();
    let host_name = env::var("COMPUTERNAME")
        .or_else(|_| env::var("HOSTNAME"))
        .unwrap_or_else(|_| "My-PC".into());
    let identity = DeviceIdentity::generate(&host_name);
    let pair_pin = env::var("BLUEINK_PIN")
        .ok()
        .filter(|s| s.len() == 6 && s.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_else(random_6_digit_pin);
    let pair_token = random_hex(16);

    let now = unix_now();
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
        crdt,
        mount,
        lan_ip: lan_ip.clone(),
        port,
        pair_pin,
        pair_token,
        sessions: HashSet::new(),
        clipboard: initial_clip,
        timeline: vec![format!(
            "BlueInk ready on Wi-Fi (http://{}:{}/) — protected by 6-digit PIN & QR pairing",
            lan_ip, port
        )],
    }
}

struct HttpReq {
    method: String,
    full_path: String,
    cookie_header: String,
    body: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream) -> Option<HttpReq> {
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
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse::<usize>().unwrap_or(0).min(50 * 1024 * 1024);
                        }
                    }
                }
            }
        }
        if let Some(end) = header_end {
            if raw.len() >= end + content_length {
                break;
            }
        }
        if raw.len() > 51 * 1024 * 1024 {
            return None;
        }
    }

    let end = header_end?;
    let hdr_str = String::from_utf8_lossy(&raw[..end - 4]);
    let mut lines = hdr_str.lines();
    let first = lines.next().unwrap_or("GET / HTTP/1.1");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let full_path = parts.next().unwrap_or("/").to_string();
    let mut cookie_header = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("cookie") {
                cookie_header = v.trim().to_string();
            }
        }
    }
    let body_end = (end + content_length).min(raw.len());
    Some(HttpReq {
        method,
        full_path,
        cookie_header,
        body: raw[end..body_end].to_vec(),
    })
}

fn write_http(mut stream: TcpStream, status: &str, content_type: &str, body: &[u8], extra_headers: &str) {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{}Connection: close\r\n\r\n",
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

fn extract_session_cookie(cookie_hdr: &str) -> Option<String> {
    for part in cookie_hdr.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix("blueink_session=") {
            return Some(val.to_string());
        }
    }
    None
}

fn is_authorized(is_local: bool, cookie_hdr: &str, st: &DaemonState) -> bool {
    if is_local {
        return true;
    }
    extract_session_cookie(cookie_hdr)
        .map(|tok| st.sessions.contains(&tok))
        .unwrap_or(false)
}

fn handle_client(mut stream: TcpStream, peer: Option<SocketAddr>, state: Arc<Mutex<DaemonState>>) {
    let Some(req) = read_http_request(&mut stream) else {
        return;
    };
    let is_local = peer.map(|a| a.ip().is_loopback()).unwrap_or(false)
        && env::var("BLUEINK_SIMULATE_REMOTE").is_err();
    let path_only = req.full_path.split('?').next().unwrap_or("/");
    let body_str = String::from_utf8_lossy(&req.body);

    if req.method == "OPTIONS" {
        write_http(stream, "204 No Content", "text/plain", b"", "DAV: 1\r\nAllow: OPTIONS, GET, HEAD, POST, PROPFIND\r\n");
        return;
    }

    // One-tap QR code auto-pair link: /?pair=<pair_token> -> sets HttpOnly session cookie & redirects to /
    if req.method == "GET" && path_only == "/" {
        if let Some(tok) = query_param(&req.full_path, "pair") {
            let mut st = state.lock().unwrap();
            if tok == st.pair_token {
                let sid = random_hex(24);
                st.sessions.insert(sid.clone());
                st.timeline.insert(0, "New phone/device paired via QR scan".into());
                st.timeline.truncate(15);
                let hdr = format!(
                    "Set-Cookie: blueink_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000\r\nLocation: /\r\n",
                    sid
                );
                write_http(stream, "302 Found", "text/plain", b"Paired", &hdr);
                return;
            }
        }
        write_http(stream, "200 OK", "text/html; charset=utf-8", DESKTOP_UI_HTML.as_bytes(), "");
        return;
    }

    if req.method == "GET" && path_only == "/guest" {
        write_http(stream, "200 OK", "text/html; charset=utf-8", GUEST_WEB_HTML.as_bytes(), "");
        return;
    }

    // 6-Digit PIN Pairing Endpoint (for remote devices on Wi-Fi)
    if req.method == "POST" && path_only == "/api/pair" {
        let v: serde_json::Value = serde_json::from_str(&body_str).unwrap_or_default();
        let pin = v["pin"].as_str().unwrap_or("").trim();
        let mut st = state.lock().unwrap();
        if pin == st.pair_pin {
            let sid = random_hex(24);
            st.sessions.insert(sid.clone());
            st.timeline.insert(0, "New device paired via 6-digit PIN".into());
            st.timeline.truncate(15);
            let hdr = format!(
                "Set-Cookie: blueink_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000\r\n",
                sid
            );
            write_http(stream, "200 OK", "application/json", br#"{"ok":true}"#, &hdr);
        } else {
            write_http(stream, "401 Unauthorized", "application/json", br#"{"ok":false,"error":"Incorrect 6-digit pairing PIN"}"#, "");
        }
        return;
    }

    // Scannable QR Code SVG — ONLY visible to local PC owner (never leaked to unauthenticated Wi-Fi clients!)
    if req.method == "GET" && path_only == "/api/qr.svg" {
        let st = state.lock().unwrap();
        if !is_local {
            write_http(stream, "403 Forbidden", "text/plain", b"QR code is only shown on the host PC", "");
            return;
        }
        let pair_url = format!("http://{}:{}/?pair={}", st.lan_ip, st.port, st.pair_token);
        let code = QrCode::new(pair_url.as_bytes()).unwrap();
        let svg_xml = code
            .render::<svg::Color>()
            .min_dimensions(180, 180)
            .dark_color(svg::Color("#0f172a"))
            .light_color(svg::Color("#ffffff"))
            .build();
        write_http(stream, "200 OK", "image/svg+xml; charset=utf-8", svg_xml.as_bytes(), "");
        return;
    }

    // Gate all data/file/clipboard APIs behind local-trust OR paired session cookie
    {
        let st = state.lock().unwrap();
        if !is_authorized(is_local, &req.cookie_header, &st) {
            let unauth = serde_json::json!({
                "ok": false,
                "paired": false,
                "deviceName": st.identity.device_name,
                "error": "Pairing required. Scan the QR code on the host PC or enter its 6-digit PIN."
            });
            write_http(
                stream,
                "401 Unauthorized",
                "application/json",
                &serde_json::to_vec(&unauth).unwrap_or_default(),
                "",
            );
            return;
        }
    }

    match (req.method.as_str(), path_only) {
        ("GET", "/api/status") => {
            let sub = query_param(&req.full_path, "sub").unwrap_or_default();
            let st = state.lock().unwrap();
            let files = list_dir_entries(&st.mount.root_dir, &sub);
            let lan_url = format!("http://{}:{}/", st.lan_ip, st.port);
            let home = user_home_dir();
            let quick_folders = ["Documents", "Desktop", "Downloads"]
                .iter()
                .filter_map(|name| {
                    let p = home.join(name);
                    p.is_dir().then(|| serde_json::json!({ "label": name, "path": p.to_string_lossy() }))
                })
                .collect::<Vec<_>>();
            let payload = serde_json::json!({
                "ok": true,
                "paired": true,
                "isHostPc": is_local,
                "version": "0.2.0-beta",
                "stage": "Beta · Local Wi-Fi Ready",
                "deviceName": st.identity.device_name,
                "fingerprint": st.identity.fingerprint(),
                "lanUrl": lan_url,
                "pairPin": if is_local { Some(&st.pair_pin) } else { None },
                "pairedCount": st.sessions.len(),
                "webdavUrl": st.mount.webdav_endpoint,
                "sharedFolder": st.mount.root_dir.to_string_lossy(),
                "currentSub": sub,
                "quickFolders": quick_folders,
                "clipboard": st.clipboard,
                "files": files,
                "timeline": st.timeline,
            });
            write_http(stream, "200 OK", "application/json", &serde_json::to_vec(&payload).unwrap_or_default(), "");
        }
        ("POST", "/api/folder") => {
            if !is_local {
                write_http(stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Only the host PC can switch the shared folder"}"#, "");
                return;
            }
            let v: serde_json::Value = serde_json::from_str(&body_str).unwrap_or_default();
            let p = PathBuf::from(v["path"].as_str().unwrap_or("").trim());
            if !p.is_dir() {
                write_http(stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Folder does not exist on this PC"}"#, "");
                return;
            }
            let mut st = state.lock().unwrap();
            st.mount.root_dir = p.clone();
            st.timeline.insert(0, format!("Shared folder switched to {}", p.display()));
            st.timeline.truncate(15);
            write_http(stream, "200 OK", "application/json", br#"{"ok":true}"#, "");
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
            st.timeline.insert(0, format!("Clipboard synced ({} chars)", text.len()));
            st.timeline.truncate(15);
            let bytes = serde_json::to_vec(&serde_json::json!({ "ok": true, "text": st.clipboard })).unwrap_or_default();
            write_http(stream, "200 OK", "application/json", &bytes, "");
        }
        ("POST", "/api/upload") => {
            let raw_name = query_param(&req.full_path, "name").unwrap_or_else(|| "uploaded.bin".into());
            let name = safe_filename(&raw_name);
            let mut st = state.lock().unwrap();
            let inbox = st.mount.root_dir.join("BlueInk-Inbox");
            let _ = fs::create_dir_all(&inbox);
            let dest = inbox.join(&name);
            match fs::write(&dest, &req.body) {
                Ok(_) => {
                    let hash = blake3::hash(&req.body).to_hex().to_string();
                    let short_hash = &hash[..12];
                    st.timeline.insert(0, format!("Received {} ({} bytes · verified)", name, req.body.len()));
                    st.timeline.truncate(15);
                    let resp = serde_json::json!({
                        "ok": true,
                        "relativePath": format!("BlueInk-Inbox/{}", name),
                        "bytes": req.body.len(),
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
            let rel = query_param(&req.full_path, "path").unwrap_or_default();
            let st = state.lock().unwrap();
            if let Some(target) = resolve_jailed_path(&st.mount.root_dir, &rel) {
                if target.is_file() {
                    if let Ok(bytes) = fs::read(&target) {
                        let fname = safe_filename(&rel);
                        let disp = format!("Content-Disposition: attachment; filename=\"{}\"\r\n", fname);
                        write_http(stream, "200 OK", "application/octet-stream", &bytes, &disp);
                        return;
                    }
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
                    xml_escape(&e.relative_path), res_type, e.size_bytes
                ));
            }
            xml.push_str("</D:multistatus>");
            write_http(stream, "207 Multi-Status", "application/xml; charset=utf-8", xml.as_bytes(), "DAV: 1\r\n");
        }
        ("GET", p) if p.starts_with("/dav/") => {
            let rel = url_decode(p.trim_start_matches("/dav/"));
            let st = state.lock().unwrap();
            if let Some(target) = resolve_jailed_path(&st.mount.root_dir, &rel) {
                if target.is_file() {
                    if let Ok(bytes) = fs::read(&target) {
                        write_http(stream, "200 OK", "application/octet-stream", &bytes, "");
                        return;
                    }
                }
            }
            write_http(stream, "404 Not Found", "text/plain", b"Not found", "");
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
        "status" => {
            let st = build_initial_state(port, root_dir);
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "version": "0.2.0-beta",
                    "device": st.identity.device_name,
                    "lanUrl": format!("http://{}:{}/", st.lan_ip, port),
                    "sharedFolder": st.mount.root_dir.to_string_lossy(),
                }))
                .unwrap()
            );
        }
        _ => {
            let initial = build_initial_state(port, root_dir);
            let lan_ip = initial.lan_ip.clone();
            let pin = initial.pair_pin.clone();
            let shared = initial.mount.root_dir.display().to_string();
            let state = Arc::new(Mutex::new(initial));
            let bind_addr = format!("0.0.0.0:{}", port);
            let listener = TcpListener::bind(&bind_addr).expect("bind blueink daemon");

            println!("==============================================================");
            println!("  BlueInk v0.2.0-beta — Secure Local Personal Cloud");
            println!("==============================================================");
            println!("  This PC:       http://127.0.0.1:{}/", port);
            println!("  Phone / Wi-Fi: http://{}:{}/", lan_ip, port);
            println!("  6-Digit PIN:   {} (required for remote Wi-Fi devices)", pin);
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
                let peer = stream.peer_addr().ok();
                let st = Arc::clone(&state);
                thread::spawn(move || handle_client(stream, peer, st));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn safe_filename_neutralizes_traversal_and_special_chars() {
        assert_eq!(safe_filename("../../Windows/System32/evil.exe"), "evil.exe");
        assert_eq!(safe_filename("%2e%2e%2fsecret.txt"), "secret.txt");
        assert!(safe_filename("").starts_with("file_"));
        assert!(safe_filename("..").starts_with("file_"));
        assert_eq!(safe_filename("notes <v1> & final.txt"), "notes v1  final.txt");
    }

    #[test]
    fn xml_escape_prevents_webdav_injection() {
        assert_eq!(
            xml_escape("R&D <report> \"2026\" 'v1'"),
            "R&amp;D &lt;report&gt; &quot;2026&quot; &apos;v1&apos;"
        );
    }

    #[test]
    fn resolve_jailed_path_blocks_parent_escape_and_allows_nested_files() {
        let base = env::temp_dir().join(format!("blueink_jail_test_{}", unix_now()));
        let nested = base.join("docs");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&nested).unwrap();
        let file = nested.join("hello.txt");
        fs::write(&file, b"ok").unwrap();

        let ok = resolve_jailed_path(&base, "docs/hello.txt");
        assert!(ok.is_some());
        assert!(resolve_jailed_path(&base, "../outside.txt").is_none());
        assert!(resolve_jailed_path(&base, "docs/../../outside.txt").is_none());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn authorization_blocks_unpaired_remote_and_allows_paired_session() {
        let base = env::temp_dir().join(format!("blueink_auth_test_{}", unix_now()));
        fs::create_dir_all(&base).unwrap();
        let mut st = build_initial_state(0, base.clone());
        assert!(is_authorized(true, "", &st));
        assert!(!is_authorized(false, "", &st));
        assert!(!is_authorized(false, "blueink_session=forged", &st));
        st.sessions.insert("valid-tok".into());
        assert!(is_authorized(false, "blueink_session=valid-tok", &st));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn loopback_upload_blake3_and_download_roundtrip_benchmark() {
        let base = env::temp_dir().join(format!("blueink_bench_{}", random_hex(4)));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let state = Arc::new(Mutex::new(build_initial_state(0, base.clone())));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        let server_thread = thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((stream, peer)) = listener.accept() {
                    handle_client(stream, Some(peer), Arc::clone(&server_state));
                }
            }
        });

        let size: usize = 4 * 1024 * 1024; // 4 MiB round-trip
        let payload: Vec<u8> = (0..size).map(|i| ((i * 17 + 3) & 0xFF) as u8).collect();
        let expected_hash = blake3::hash(&payload).to_hex().to_string();

        // Upload 4 MiB
        let t_up = Instant::now();
        let mut up_stream = TcpStream::connect(addr).unwrap();
        let up_hdr = format!(
            "POST /api/upload?name=bench.bin HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        up_stream.write_all(up_hdr.as_bytes()).unwrap();
        up_stream.write_all(&payload).unwrap();
        up_stream.flush().unwrap();
        let mut up_resp = Vec::new();
        up_stream.read_to_end(&mut up_resp).unwrap();
        let up_ms = t_up.elapsed().as_secs_f64() * 1000.0;

        let up_text = String::from_utf8_lossy(&up_resp);
        assert!(up_text.starts_with("HTTP/1.1 200 OK"), "unexpected upload resp: {}", up_text);
        let up_body = up_text.split("\r\n\r\n").nth(1).unwrap_or("{}");
        let up_json: serde_json::Value = serde_json::from_str(up_body).unwrap();
        assert_eq!(up_json["ok"], true);
        assert_eq!(up_json["bytes"], size as u64);
        assert_eq!(up_json["blake3"], &expected_hash[..12]);

        // Download 4 MiB back
        let t_dl = Instant::now();
        let mut dl_stream = TcpStream::connect(addr).unwrap();
        let dl_req = "GET /api/download?path=BlueInk-Inbox/bench.bin HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
        dl_stream.write_all(dl_req.as_bytes()).unwrap();
        dl_stream.flush().unwrap();
        let mut dl_resp = Vec::new();
        dl_stream.read_to_end(&mut dl_resp).unwrap();
        let dl_ms = t_dl.elapsed().as_secs_f64() * 1000.0;

        server_thread.join().unwrap();
        let hdr_end = dl_resp.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let dl_body = &dl_resp[hdr_end..];
        assert_eq!(dl_body.len(), payload.len());
        assert_eq!(dl_body, payload.as_slice());

        let mib = size as f64 / (1024.0 * 1024.0);
        println!(
            "BLUEINK_DAEMON_BENCHMARK bytes={} upload_ms={:.2} upload_mbps={:.1} download_ms={:.2} download_mbps={:.1}",
            size,
            up_ms,
            mib / (up_ms / 1000.0),
            dl_ms,
            mib / (dl_ms / 1000.0)
        );

        let _ = fs::remove_dir_all(&base);
    }
}
