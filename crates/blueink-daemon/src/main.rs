mod crypto_store;
mod discovery;
mod stream_io;

use blueink_core::chunker::DEFAULT_CHUNK_SIZE;
use blueink_core::{
    CacheEntry, DeviceIdentity, FileManifest, GhostDriveMount, LinkCandidate,
    PredictiveCacheManager, SmartSwitchRouter, TransportTier, WorkspaceCrdt,
};
use discovery::{prune_expired_peers, spawn_lan_discovery, DiscoveredPeer, DiscoveryConfig};
use qrcode::{render::svg, QrCode};
use rand_core::{OsRng, RngCore};
use rustls::{ServerConnection, StreamOwned};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
#[cfg(target_os = "windows")]
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use stream_io::{
    read_http_head, stream_body_to_file, stream_file_response, write_http_bytes, HttpHead,
};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const DESKTOP_UI_HTML: &str = include_str!("../ui/desktop.html");
const GUEST_WEB_HTML: &str = include_str!("../ui/guest.html");

const PIN_MAX_FAILURES: u32 = 5;
const PIN_LOCKOUT_SECS: u64 = 60;
const SOCKET_TIMEOUT_SECS: u64 = 30;
const DEFAULT_MAX_UPLOAD_MB: u64 = 4096; // 4 GiB streaming limit
const DEFAULT_DISCOVERY_PORT: u16 = 4311;
const MAX_MANIFEST_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB cap for in-request chunk manifests

#[derive(Debug, Serialize, Deserialize)]
struct PersistedState {
    identity_secret_hex: String,
    session_hashes: HashSet<String>,
    shared_dir: String,
    clipboard: String,
}

struct DaemonState {
    identity: DeviceIdentity,
    crdt: WorkspaceCrdt,
    mount: GhostDriveMount,
    cache_mgr: PredictiveCacheManager,
    router: SmartSwitchRouter,
    peers: Arc<Mutex<HashMap<String, DiscoveredPeer>>>,
    state_file: Option<PathBuf>,
    master_key: Option<[u8; 32]>,
    lan_ip: String,
    port: u16,
    tls_enabled: bool,
    tls_fingerprint: Option<String>,
    max_upload_bytes: u64,
    pair_pin: String,
    pair_token: String,
    session_hashes: HashSet<String>,
    failed_pin_attempts: HashMap<String, (u32, u64)>,
    clipboard: String,
    timeline: Vec<String>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|x| format!("{:02x}", x)).collect()
}

fn hex_to_32_bytes(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn random_hex(bytes_len: usize) -> String {
    let mut b = vec![0u8; bytes_len];
    OsRng.fill_bytes(&mut b);
    bytes_to_hex(&b)
}

fn random_6_digit_pin() -> String {
    let n = OsRng.next_u32() % 1_000_000;
    format!("{:06}", n)
}

/// Constant-time string comparison via BLAKE3 digest equality (uses `constant_time_eq`).
fn ct_eq(a: &str, b: &str) -> bool {
    blake3::hash(a.as_bytes()) == blake3::hash(b.as_bytes())
}

/// Only BLAKE3 digests of session tokens are kept in memory and persisted inside `state.enc`.
fn hash_session_token(raw_token: &str) -> String {
    blake3::hash(raw_token.as_bytes()).to_hex().to_string()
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

fn default_state_dir() -> PathBuf {
    if let Ok(custom) = env::var("BLUEINK_STATE_DIR") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    user_home_dir().join(".blueink")
}

fn max_upload_bytes_from_env() -> u64 {
    env::var("BLUEINK_MAX_UPLOAD_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&mb| mb > 0)
        .unwrap_or(DEFAULT_MAX_UPLOAD_MB)
        .saturating_mul(1024 * 1024)
}

fn tls_enabled_from_env(args: &[String]) -> bool {
    if args.iter().any(|a| a == "--tls") {
        return true;
    }
    matches!(
        env::var("BLUEINK_TLS").as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes")
    )
}

fn persist_state(st: &DaemonState) {
    let (Some(ref path), Some(ref key)) = (&st.state_file, &st.master_key) else {
        return;
    };
    let data = PersistedState {
        identity_secret_hex: bytes_to_hex(&st.identity.secret_bytes()),
        session_hashes: st.session_hashes.clone(),
        shared_dir: st.mount.root_dir.to_string_lossy().to_string(),
        clipboard: st.clipboard.clone(),
    };
    crypto_store::write_encrypted_state(path, &data, key);
}

fn load_persisted_state(enc_path: &Path, legacy_json_path: &Path, key: &[u8; 32]) -> Option<PersistedState> {
    if let Ok(blob) = fs::read(enc_path) {
        if let Ok(parsed) = crypto_store::open_json::<PersistedState>(&blob, key) {
            return Some(parsed);
        }
    }
    // Seamless one-time migration from v0.3.0-beta plaintext state.json -> encrypted state.enc
    if let Ok(raw) = fs::read(legacy_json_path) {
        if let Ok(parsed) = serde_json::from_slice::<PersistedState>(&raw) {
            let _ = fs::remove_file(legacy_json_path);
            return Some(parsed);
        }
    }
    None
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

/// Resolves a destination path that may not exist yet (for WebDAV `PUT` / `MKCOL`),
/// guaranteeing its existing parent directory is canonicalized strictly inside `root`.
fn resolve_jailed_write_target(root: &Path, rel: &str) -> Option<PathBuf> {
    let clean_rel = rel.trim().trim_start_matches(['/', '\\']).trim_end_matches(['/', '\\']);
    if clean_rel.is_empty() || clean_rel.contains("..") {
        return None;
    }
    let canon_root = fs::canonicalize(root).ok()?;
    let candidate = canon_root.join(clean_rel);
    if candidate.exists() {
        let canon_existing = fs::canonicalize(&candidate).ok()?;
        return canon_existing.starts_with(&canon_root).then_some(canon_existing);
    }
    let parent = candidate.parent()?;
    let file_name = candidate.file_name()?;
    let name_str = file_name.to_str()?;
    if name_str.is_empty() || name_str == "." || name_str == ".." {
        return None;
    }
    let canon_parent = fs::canonicalize(parent).ok()?;
    if canon_parent.starts_with(&canon_root) {
        Some(canon_parent.join(file_name))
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
    items.into_iter().take(150).collect()
}

fn build_initial_state_with_store(
    port: u16,
    fallback_root_dir: PathBuf,
    state_dir: Option<PathBuf>,
    tls_enabled: bool,
    tls_fingerprint: Option<String>,
) -> DaemonState {
    let lan_ip = detect_lan_ip();
    let host_name = env::var("COMPUTERNAME")
        .or_else(|_| env::var("HOSTNAME"))
        .unwrap_or_else(|_| "My-PC".into());

    let (state_file, master_key, loaded) = match state_dir {
        Some(ref dir) => {
            let key = crypto_store::load_or_create_master_key(dir);
            let enc_path = dir.join("state.enc");
            let legacy_path = dir.join("state.json");
            let p = load_persisted_state(&enc_path, &legacy_path, &key);
            (Some(enc_path), Some(key), p)
        }
        None => (None, None, None),
    };

    let scheme = if tls_enabled { "https" } else { "http" };
    let (identity, session_hashes, root_dir, initial_clip, restored) = match loaded {
        Some(p) => {
            let id = hex_to_32_bytes(&p.identity_secret_hex)
                .map(|secret| DeviceIdentity::from_secret_bytes(&host_name, secret))
                .unwrap_or_else(|| DeviceIdentity::generate(&host_name));
            let saved_dir = PathBuf::from(&p.shared_dir);
            let dir = if env::var("BLUEINK_DIR").is_err() && saved_dir.is_dir() {
                saved_dir
            } else {
                fallback_root_dir
            };
            (id, p.session_hashes, dir, p.clipboard, true)
        }
        None => (
            DeviceIdentity::generate(&host_name),
            HashSet::new(),
            fallback_root_dir,
            format!("{}://{}:{}/", scheme, lan_ip, port),
            false,
        ),
    };

    let pair_pin = env::var("BLUEINK_PIN")
        .ok()
        .filter(|s| s.len() == 6 && s.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_else(random_6_digit_pin);
    let pair_token = random_hex(16);

    let now = unix_now();
    let mut crdt = WorkspaceCrdt::new();
    crdt.set("clipboard", &initial_clip, now * 1000, &host_name);

    let mount = GhostDriveMount::new(
        format!("BlueInk — {}", host_name),
        root_dir,
        format!("{}://127.0.0.1:{}/dav/", scheme, port),
    );

    let router = SmartSwitchRouter::new(vec![
        LinkCandidate {
            tier: TransportTier::LocalLanQuic,
            endpoint: format!("{}://{}:{}/", scheme, lan_ip, port),
            rtt_ms: 1,
            est_mbps: 1000.0,
            available: lan_ip != "127.0.0.1",
        },
        LinkCandidate {
            tier: TransportTier::OfflineCached,
            endpoint: "local-ghost-cache".into(),
            rtt_ms: 0,
            est_mbps: 0.0,
            available: true,
        },
    ]);

    let cache_mgr = PredictiveCacheManager::new(10 * 1024 * 1024 * 1024); // 10 GiB budget

    let start_msg = if restored {
        format!(
            "BlueInk v{} ready ({} restored · encrypted state.enc)",
            APP_VERSION,
            session_hashes.len()
        )
    } else {
        format!(
            "BlueInk v{} ready on {}://{}:{}/ (6-digit PIN & QR pairing)",
            APP_VERSION, scheme, lan_ip, port
        )
    };

    let st = DaemonState {
        identity,
        crdt,
        mount,
        cache_mgr,
        router,
        peers: Arc::new(Mutex::new(HashMap::new())),
        state_file,
        master_key,
        lan_ip,
        port,
        tls_enabled,
        tls_fingerprint,
        max_upload_bytes: max_upload_bytes_from_env(),
        pair_pin,
        pair_token,
        session_hashes,
        failed_pin_attempts: HashMap::new(),
        clipboard: initial_clip,
        timeline: vec![start_msg],
    };
    persist_state(&st);
    st
}

fn record_file_access(st: &mut DaemonState, rel_path: &str, size_bytes: u64) {
    let now = unix_now();
    let count = st
        .cache_mgr
        .entries
        .iter()
        .find(|e| e.path == rel_path)
        .map(|e| e.access_count + 1)
        .unwrap_or(1);
    st.cache_mgr.upsert(CacheEntry {
        path: rel_path.to_string(),
        size_bytes,
        access_count: count,
        last_access_unix: now,
        pinned: false,
        hydrated: size_bytes <= 2 * 1024 * 1024,
    });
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
        .map(|tok| st.session_hashes.contains(&hash_session_token(&tok)))
        .unwrap_or(false)
}

fn read_small_body<R: Read>(stream: &mut R, head: &HttpHead, max_bytes: usize) -> Vec<u8> {
    let want = (head.content_length as usize).min(max_bytes);
    let mut out = Vec::with_capacity(want.min(head.initial_body.len().max(1024)));
    let take_init = head.initial_body.len().min(want);
    out.extend_from_slice(&head.initial_body[..take_init]);
    let mut buf = [0u8; 4096];
    while out.len() < want {
        let rem = (want - out.len()).min(buf.len());
        match stream.read(&mut buf[..rem]) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    out
}

fn lan_origin(st: &DaemonState) -> String {
    let scheme = if st.tls_enabled { "https" } else { "http" };
    format!("{}://{}:{}/", scheme, st.lan_ip, st.port)
}

fn handle_client<S: Read + Write>(mut stream: S, peer: Option<SocketAddr>, state: Arc<Mutex<DaemonState>>) {
    let Some(head) = read_http_head(&mut stream) else {
        return;
    };
    let peer_ip = peer
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|| "unknown".into());
    let is_local = peer.map(|a| a.ip().is_loopback()).unwrap_or(false)
        && env::var("BLUEINK_SIMULATE_REMOTE").is_err();
    let cookie_hdr = head.header("cookie").unwrap_or("").to_string();
    let range_hdr = head.header("range").map(|s| s.to_string());
    let path_only = head.full_path.split('?').next().unwrap_or("/");

    if head.method == "OPTIONS" {
        let hdr = "DAV: 1\r\nAllow: OPTIONS, GET, HEAD, POST, PUT, DELETE, MKCOL, PROPFIND\r\n";
        write_http_bytes(&mut stream, "204 No Content", "text/plain", b"", hdr);
        return;
    }

    // One-tap QR auto-pair link
    if head.method == "GET" && path_only == "/" {
        if let Some(tok) = query_param(&head.full_path, "pair") {
            let mut st = state.lock().unwrap();
            if ct_eq(&tok, &st.pair_token) {
                let sid = random_hex(24);
                st.session_hashes.insert(hash_session_token(&sid));
                st.failed_pin_attempts.remove(&peer_ip);
                st.timeline.insert(0, "New phone/device paired via QR scan".into());
                st.timeline.truncate(15);
                persist_state(&st);
                let secure = if st.tls_enabled { "; Secure" } else { "" };
                let hdr = format!(
                    "Set-Cookie: blueink_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000{}\r\nLocation: /\r\n",
                    sid, secure
                );
                write_http_bytes(&mut stream, "302 Found", "text/plain", b"Paired", &hdr);
                return;
            }
        }
        write_http_bytes(&mut stream, "200 OK", "text/html; charset=utf-8", DESKTOP_UI_HTML.as_bytes(), "");
        return;
    }

    if head.method == "GET" && path_only == "/guest" {
        write_http_bytes(&mut stream, "200 OK", "text/html; charset=utf-8", GUEST_WEB_HTML.as_bytes(), "");
        return;
    }

    // 6-Digit PIN Pairing with per-IP brute-force lockout (5 tries -> 60s 429)
    if head.method == "POST" && path_only == "/api/pair" {
        let body = read_small_body(&mut stream, &head, 4096);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let pin = v["pin"].as_str().unwrap_or("").trim();
        let now = unix_now();
        let mut st = state.lock().unwrap();

        if let Some((_, locked_until)) = st.failed_pin_attempts.get(&peer_ip).copied() {
            if locked_until > now {
                let wait = locked_until - now;
                let resp = serde_json::json!({
                    "ok": false,
                    "error": format!("Too many failed PIN attempts. Try again in {} seconds.", wait),
                    "retryAfterSecs": wait,
                });
                let hdr = format!("Retry-After: {}\r\n", wait);
                write_http_bytes(&mut stream, "429 Too Many Requests", "application/json", &serde_json::to_vec(&resp).unwrap_or_default(), &hdr);
                return;
            }
        }

        if ct_eq(pin, &st.pair_pin) {
            let sid = random_hex(24);
            st.session_hashes.insert(hash_session_token(&sid));
            st.failed_pin_attempts.remove(&peer_ip);
            st.timeline.insert(0, "New device paired via 6-digit PIN".into());
            st.timeline.truncate(15);
            persist_state(&st);
            let secure = if st.tls_enabled { "; Secure" } else { "" };
            let hdr = format!(
                "Set-Cookie: blueink_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000{}\r\n",
                sid, secure
            );
            write_http_bytes(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#, &hdr);
        } else {
            let entry = st.failed_pin_attempts.entry(peer_ip).or_insert((0, 0));
            entry.0 += 1;
            if entry.0 >= PIN_MAX_FAILURES {
                entry.1 = now + PIN_LOCKOUT_SECS;
                let resp = serde_json::json!({
                    "ok": false,
                    "error": format!("Too many failed PIN attempts. Locked for {} seconds.", PIN_LOCKOUT_SECS),
                    "retryAfterSecs": PIN_LOCKOUT_SECS,
                });
                let hdr = format!("Retry-After: {}\r\n", PIN_LOCKOUT_SECS);
                write_http_bytes(&mut stream, "429 Too Many Requests", "application/json", &serde_json::to_vec(&resp).unwrap_or_default(), &hdr);
            } else {
                let remaining = PIN_MAX_FAILURES - entry.0;
                let resp = serde_json::json!({
                    "ok": false,
                    "error": format!("Incorrect 6-digit pairing PIN ({} attempt(s) left before lockout).", remaining),
                });
                write_http_bytes(&mut stream, "401 Unauthorized", "application/json", &serde_json::to_vec(&resp).unwrap_or_default(), "");
            }
        }
        return;
    }

    // Host-only QR Code SVG
    if head.method == "GET" && path_only == "/api/qr.svg" {
        let st = state.lock().unwrap();
        if !is_local {
            write_http_bytes(&mut stream, "403 Forbidden", "text/plain", b"QR code is only shown on the host PC", "");
            return;
        }
        let pair_url = format!("{}?pair={}", lan_origin(&st), st.pair_token);
        let code = QrCode::new(pair_url.as_bytes()).unwrap();
        let svg_xml = code
            .render::<svg::Color>()
            .min_dimensions(180, 180)
            .dark_color(svg::Color("#0f172a"))
            .light_color(svg::Color("#ffffff"))
            .build();
        write_http_bytes(&mut stream, "200 OK", "image/svg+xml; charset=utf-8", svg_xml.as_bytes(), "");
        return;
    }

    // Gate all data/file/clipboard/WebDAV/delta endpoints behind host trust OR paired cookie
    {
        let st = state.lock().unwrap();
        if !is_authorized(is_local, &cookie_hdr, &st) {
            let unauth = serde_json::json!({
                "ok": false,
                "paired": false,
                "deviceName": st.identity.device_name,
                "error": "Pairing required. Scan the QR code on the host PC or enter its 6-digit PIN."
            });
            write_http_bytes(&mut stream, "401 Unauthorized", "application/json", &serde_json::to_vec(&unauth).unwrap_or_default(), "");
            return;
        }
    }

    match (head.method.as_str(), path_only) {
        ("POST", "/api/logout") => {
            let mut st = state.lock().unwrap();
            if let Some(tok) = extract_session_cookie(&cookie_hdr) {
                st.session_hashes.remove(&hash_session_token(&tok));
                st.timeline.insert(0, "Remote session signed out".into());
                st.timeline.truncate(15);
                persist_state(&st);
            }
            let clear = "Set-Cookie: blueink_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0\r\n";
            write_http_bytes(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#, clear);
        }
        ("POST", "/api/sessions/revoke") => {
            if !is_local {
                write_http_bytes(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Only the host PC can revoke paired devices"}"#, "");
                return;
            }
            let mut st = state.lock().unwrap();
            let count = st.session_hashes.len();
            st.session_hashes.clear();
            st.pair_token = random_hex(16);
            st.failed_pin_attempts.clear();
            st.timeline.insert(0, format!("Revoked {} paired session(s) & rotated QR link", count));
            st.timeline.truncate(15);
            persist_state(&st);
            let resp = serde_json::json!({ "ok": true, "revoked": count });
            write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap_or_default(), "");
        }
        ("POST", "/api/pin/rotate") => {
            if !is_local {
                write_http_bytes(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Only the host PC can rotate the pairing PIN"}"#, "");
                return;
            }
            let mut st = state.lock().unwrap();
            st.pair_pin = random_6_digit_pin();
            st.pair_token = random_hex(16);
            st.timeline.insert(0, "Generated a new 6-digit PIN & QR pairing code".into());
            st.timeline.truncate(15);
            let resp = serde_json::json!({ "ok": true, "pairPin": st.pair_pin });
            write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap_or_default(), "");
        }
        ("GET", "/api/status") => {
            let sub = query_param(&head.full_path, "sub").unwrap_or_default();
            let st = state.lock().unwrap();
            let files = list_dir_entries(&st.mount.root_dir, &sub);
            let lan_url = lan_origin(&st);
            let home = user_home_dir();
            let quick_folders = ["Documents", "Desktop", "Downloads"]
                .iter()
                .filter_map(|name| {
                    let p = home.join(name);
                    p.is_dir().then(|| serde_json::json!({ "label": name, "path": p.to_string_lossy() }))
                })
                .collect::<Vec<_>>();
            let now = unix_now();
            let peers_list = {
                let mut map = st.peers.lock().unwrap();
                prune_expired_peers(&mut map, now);
                map.values().cloned().collect::<Vec<_>>()
            };
            let cache_plan = st.cache_mgr.compute_plan(now);
            let mut hot_entries = st.cache_mgr.entries.clone();
            hot_entries.sort_by_key(|a| std::cmp::Reverse(a.access_count));
            hot_entries.truncate(5);
            let active_tier = format!("{:?}", st.router.active_tier);
            let payload = serde_json::json!({
                "ok": true,
                "paired": true,
                "isHostPc": is_local,
                "version": APP_VERSION,
                "stage": if st.tls_enabled { "v0.4 · TLS 1.3 Ready" } else { "v0.4 · Local Wi-Fi Ready" },
                "tlsEnabled": st.tls_enabled,
                "tlsFingerprint": st.tls_fingerprint,
                "activeTransport": active_tier,
                "maxUploadMb": st.max_upload_bytes / (1024 * 1024),
                "deviceName": st.identity.device_name,
                "fingerprint": st.identity.fingerprint(),
                "lanUrl": lan_url,
                "pairPin": if is_local { Some(&st.pair_pin) } else { None },
                "pairedCount": st.session_hashes.len(),
                "peers": peers_list,
                "hotFiles": hot_entries,
                "cacheUsedBytes": cache_plan.used_bytes,
                "webdavUrl": st.mount.webdav_endpoint,
                "sharedFolder": st.mount.root_dir.to_string_lossy(),
                "currentSub": sub,
                "quickFolders": quick_folders,
                "clipboard": st.clipboard,
                "files": files,
                "timeline": st.timeline,
            });
            write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&payload).unwrap_or_default(), "");
        }
        ("POST", "/api/folder") => {
            if !is_local {
                write_http_bytes(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Only the host PC can switch the shared folder"}"#, "");
                return;
            }
            let body = read_small_body(&mut stream, &head, 8192);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let p = PathBuf::from(v["path"].as_str().unwrap_or("").trim());
            if !p.is_dir() {
                write_http_bytes(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Folder does not exist on this PC"}"#, "");
                return;
            }
            let mut st = state.lock().unwrap();
            st.mount.root_dir = p.clone();
            st.timeline.insert(0, format!("Shared folder switched to {}", p.display()));
            st.timeline.truncate(15);
            persist_state(&st);
            write_http_bytes(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#, "");
        }
        ("GET", "/api/clipboard") => {
            let st = state.lock().unwrap();
            let bytes = serde_json::to_vec(&serde_json::json!({ "text": st.clipboard })).unwrap_or_default();
            write_http_bytes(&mut stream, "200 OK", "application/json", &bytes, "");
        }
        ("POST", "/api/clipboard") => {
            let body = read_small_body(&mut stream, &head, 65_536);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let text = v["text"].as_str().unwrap_or("").chars().take(16_000).collect::<String>();
            let mut st = state.lock().unwrap();
            let now = unix_now();
            let dev = st.identity.device_name.clone();
            st.clipboard = text.clone();
            st.crdt.set("clipboard", &text, now * 1000, &dev);
            st.timeline.insert(0, format!("Clipboard synced ({} chars)", text.len()));
            st.timeline.truncate(15);
            persist_state(&st);
            let bytes = serde_json::to_vec(&serde_json::json!({ "ok": true, "text": st.clipboard })).unwrap_or_default();
            write_http_bytes(&mut stream, "200 OK", "application/json", &bytes, "");
        }
        ("POST", "/api/upload") => {
            let raw_name = query_param(&head.full_path, "name").unwrap_or_else(|| "uploaded.bin".into());
            let name = safe_filename(&raw_name);
            let (dest, max_bytes) = {
                let st = state.lock().unwrap();
                let inbox = st.mount.root_dir.join("BlueInk-Inbox");
                (inbox.join(&name), st.max_upload_bytes)
            };
            match stream_body_to_file(&mut stream, &head.initial_body, head.content_length, &dest, max_bytes) {
                Ok((written, full_hash)) => {
                    let short_hash = &full_hash[..12];
                    let rel = format!("BlueInk-Inbox/{}", name);
                    let mut st = state.lock().unwrap();
                    record_file_access(&mut st, &rel, written);
                    st.timeline.insert(0, format!("Streamed {} ({} bytes · BLAKE3 {})", name, written, short_hash));
                    st.timeline.truncate(15);
                    let resp = serde_json::json!({
                        "ok": true,
                        "relativePath": rel,
                        "bytes": written,
                        "blake3": short_hash,
                        "blake3Full": full_hash,
                    });
                    write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap_or_default(), "");
                }
                Err(e) => {
                    let status = if e.contains("exceeds limit") {
                        "413 Payload Too Large"
                    } else {
                        "400 Bad Request"
                    };
                    let resp = serde_json::json!({ "ok": false, "error": e });
                    write_http_bytes(&mut stream, status, "application/json", &serde_json::to_vec(&resp).unwrap_or_default(), "");
                }
            }
        }
        ("GET", "/api/download") => {
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let target_info = {
                let mut st = state.lock().unwrap();
                resolve_jailed_path(&st.mount.root_dir, &rel).and_then(|t| {
                    if t.is_file() {
                        let len = fs::metadata(&t).ok()?.len();
                        record_file_access(&mut st, &rel, len);
                        Some(t)
                    } else {
                        None
                    }
                })
            };
            if let Some(target) = target_info {
                let fname = safe_filename(&rel);
                let disp = format!("Content-Disposition: attachment; filename=\"{}\"\r\n", fname);
                let _ = stream_file_response(&mut stream, &target, "application/octet-stream", range_hdr.as_deref(), &disp);
            } else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"File not found", "");
            }
        }
        ("GET", "/api/manifest") => {
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let target = {
                let mut st = state.lock().unwrap();
                resolve_jailed_path(&st.mount.root_dir, &rel).and_then(|t| {
                    let len = fs::metadata(&t).ok()?.len();
                    if t.is_file() && len <= MAX_MANIFEST_BYTES {
                        record_file_access(&mut st, &rel, len);
                        Some(t)
                    } else {
                        None
                    }
                })
            };
            match target.and_then(|t| fs::read(t).ok()) {
                Some(bytes) => {
                    let manifest = FileManifest::from_bytes(rel, &bytes, DEFAULT_CHUNK_SIZE);
                    write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&manifest).unwrap_or_default(), "");
                }
                None => {
                    write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"File not found or exceeds 256 MiB manifest limit"}"#, "");
                }
            }
        }
        ("GET", "/api/chunk") => {
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let idx = query_param(&head.full_path, "index")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let target = {
                let st = state.lock().unwrap();
                resolve_jailed_path(&st.mount.root_dir, &rel).filter(|t| t.is_file())
            };
            let Some(path) = target else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"File not found", "");
                return;
            };
            let Ok(mut file) = File::open(&path) else {
                write_http_bytes(&mut stream, "500 Internal Server Error", "text/plain", b"Read failed", "");
                return;
            };
            let offset = idx.saturating_mul(DEFAULT_CHUNK_SIZE as u64);
            let Ok(meta) = file.metadata() else {
                write_http_bytes(&mut stream, "500 Internal Server Error", "text/plain", b"Metadata failed", "");
                return;
            };
            if offset >= meta.len() {
                write_http_bytes(&mut stream, "416 Range Not Satisfiable", "text/plain", b"Chunk index out of range", "");
                return;
            }
            let _ = file.seek(SeekFrom::Start(offset));
            let want = (meta.len() - offset).min(DEFAULT_CHUNK_SIZE as u64) as usize;
            let mut chunk = vec![0u8; want];
            if file.read_exact(&mut chunk).is_err() {
                write_http_bytes(&mut stream, "500 Internal Server Error", "text/plain", b"Chunk read error", "");
                return;
            }
            let hash = blake3::hash(&chunk).to_hex().to_string();
            let hdr = format!("X-Chunk-Blake3: {}\r\nX-Chunk-Index: {}\r\n", hash, idx);
            write_http_bytes(&mut stream, "200 OK", "application/octet-stream", &chunk, &hdr);
        }
        ("PROPFIND", p) if p.starts_with("/dav") => {
            let st = state.lock().unwrap();
            let entries = st.mount.list_metadata();
            let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">");
            xml.push_str("<D:response><D:href>/dav/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
            for e in entries.iter().take(120) {
                let res_type = if e.is_dir { "<D:collection/>" } else { "" };
                xml.push_str(&format!(
                    "<D:response><D:href>/dav/{}</D:href><D:propstat><D:prop><D:resourcetype>{}</D:resourcetype><D:getcontentlength>{}</D:getcontentlength></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                    xml_escape(&e.relative_path), res_type, e.size_bytes
                ));
            }
            xml.push_str("</D:multistatus>");
            write_http_bytes(&mut stream, "207 Multi-Status", "application/xml; charset=utf-8", xml.as_bytes(), "DAV: 1\r\n");
        }
        ("HEAD", p) if p.starts_with("/dav/") => {
            let rel = url_decode(p.trim_start_matches("/dav/"));
            let st = state.lock().unwrap();
            if let Some(target) = resolve_jailed_path(&st.mount.root_dir, &rel).filter(|t| t.is_file()) {
                let len = fs::metadata(target).map(|m| m.len()).unwrap_or(0);
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                    len
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.flush();
            } else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"", "");
            }
        }
        ("GET", p) if p.starts_with("/dav/") => {
            let rel = url_decode(p.trim_start_matches("/dav/"));
            let target = {
                let mut st = state.lock().unwrap();
                resolve_jailed_path(&st.mount.root_dir, &rel).and_then(|t| {
                    if t.is_file() {
                        let len = fs::metadata(&t).ok()?.len();
                        record_file_access(&mut st, &rel, len);
                        Some(t)
                    } else {
                        None
                    }
                })
            };
            if let Some(t) = target {
                let _ = stream_file_response(&mut stream, &t, "application/octet-stream", range_hdr.as_deref(), "");
            } else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"Not found", "");
            }
        }
        ("PUT", p) if p.starts_with("/dav/") => {
            let rel = url_decode(p.trim_start_matches("/dav/"));
            let (dest, max_bytes) = {
                let st = state.lock().unwrap();
                (resolve_jailed_write_target(&st.mount.root_dir, &rel), st.max_upload_bytes)
            };
            let Some(target) = dest else {
                write_http_bytes(&mut stream, "403 Forbidden", "text/plain", b"Invalid WebDAV target path", "");
                return;
            };
            let existed = target.exists();
            match stream_body_to_file(&mut stream, &head.initial_body, head.content_length, &target, max_bytes) {
                Ok((written, hash)) => {
                    let mut st = state.lock().unwrap();
                    record_file_access(&mut st, &rel, written);
                    st.timeline.insert(0, format!("WebDAV PUT {} ({} bytes · BLAKE3 {})", rel, written, &hash[..12]));
                    st.timeline.truncate(15);
                    let status = if existed { "204 No Content" } else { "201 Created" };
                    let hdr = format!("ETag: \"{}\"\r\n", &hash[..16]);
                    write_http_bytes(&mut stream, status, "text/plain", b"", &hdr);
                }
                Err(e) => {
                    write_http_bytes(&mut stream, "400 Bad Request", "text/plain", e.as_bytes(), "");
                }
            }
        }
        ("MKCOL", p) if p.starts_with("/dav/") => {
            let rel = url_decode(p.trim_start_matches("/dav/"));
            let target = {
                let st = state.lock().unwrap();
                resolve_jailed_write_target(&st.mount.root_dir, &rel)
            };
            let Some(dir) = target else {
                write_http_bytes(&mut stream, "403 Forbidden", "text/plain", b"Invalid directory path", "");
                return;
            };
            if dir.exists() {
                write_http_bytes(&mut stream, "405 Method Not Allowed", "text/plain", b"Already exists", "");
                return;
            }
            match fs::create_dir(&dir) {
                Ok(_) => write_http_bytes(&mut stream, "201 Created", "text/plain", b"", ""),
                Err(_) => write_http_bytes(&mut stream, "409 Conflict", "text/plain", b"Parent directory missing", ""),
            }
        }
        ("DELETE", p) if p.starts_with("/dav/") => {
            let rel = url_decode(p.trim_start_matches("/dav/"));
            let (canon_root, target) = {
                let st = state.lock().unwrap();
                (
                    fs::canonicalize(&st.mount.root_dir).ok(),
                    resolve_jailed_path(&st.mount.root_dir, &rel),
                )
            };
            let (Some(root), Some(t)) = (canon_root, target) else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"Not found", "");
                return;
            };
            if t == root {
                write_http_bytes(&mut stream, "403 Forbidden", "text/plain", b"Cannot delete shared root", "");
                return;
            }
            let res = if t.is_dir() { fs::remove_dir(&t) } else { fs::remove_file(&t) };
            match res {
                Ok(_) => write_http_bytes(&mut stream, "204 No Content", "text/plain", b"", ""),
                Err(_) => write_http_bytes(&mut stream, "409 Conflict", "text/plain", b"Cannot delete (directory may not be empty)", ""),
            }
        }
        _ => {
            write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"error":"not_found"}"#, "");
        }
    }
}

fn serve_tcp_connection(stream: TcpStream, peer: Option<SocketAddr>, state: Arc<Mutex<DaemonState>>, tls_cfg: Option<Arc<rustls::ServerConfig>>) {
    let timeout = Some(Duration::from_secs(SOCKET_TIMEOUT_SECS));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    match tls_cfg {
        Some(cfg) => {
            if let Ok(conn) = ServerConnection::new(cfg) {
                let tls_stream = StreamOwned::new(conn, stream);
                handle_client(tls_stream, peer, state);
            }
        }
        None => handle_client(stream, peer, state),
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("serve");
    let port: u16 = env::var("BLUEINK_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4310);
    let discovery_port: u16 = env::var("BLUEINK_DISCOVERY_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_DISCOVERY_PORT);
    let use_tls = tls_enabled_from_env(&args);
    let root_dir = default_shared_dir();
    let state_dir = default_state_dir();

    match cmd {
        "status" => {
            let st = build_initial_state_with_store(port, root_dir, Some(state_dir), use_tls, None);
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "version": APP_VERSION,
                    "tlsEnabled": use_tls,
                    "device": st.identity.device_name,
                    "fingerprint": st.identity.fingerprint(),
                    "pairedCount": st.session_hashes.len(),
                    "lanUrl": lan_origin(&st),
                    "sharedFolder": st.mount.root_dir.to_string_lossy(),
                }))
                .unwrap()
            );
        }
        _ => {
            let mut initial = build_initial_state_with_store(port, root_dir, Some(state_dir.clone()), use_tls, None);
            let tls_cfg = if use_tls {
                match crypto_store::build_tls_server_config(&initial.identity, &initial.lan_ip) {
                    Ok((cfg, _, fp)) => {
                        initial.tls_fingerprint = Some(fp);
                        Some(cfg)
                    }
                    Err(err) => {
                        eprintln!("Failed to initialize TLS 1.3: {}", err);
                        std::process::exit(1);
                    }
                }
            } else {
                None
            };

            let scheme = if use_tls { "https" } else { "http" };
            let lan_url = lan_origin(&initial);
            let pin = initial.pair_pin.clone();
            let shared = initial.mount.root_dir.display().to_string();
            let restored_count = initial.session_hashes.len();
            let tls_fp_display = initial.tls_fingerprint.clone().unwrap_or_else(|| "off (set BLUEINK_TLS=1)".into());
            let peers_ref = Arc::clone(&initial.peers);
            let self_fp = initial.identity.fingerprint();
            let id_secret = initial.identity.secret_bytes();
            let dev_name = initial.identity.device_name.clone();

            let state = Arc::new(Mutex::new(initial));
            let bind_addr = format!("0.0.0.0:{}", port);
            let listener = TcpListener::bind(&bind_addr).expect("bind blueink daemon");

            // Non-fatal UDP LAN discovery using Ed25519-signed beacons
            spawn_lan_discovery(DiscoveryConfig {
                self_fingerprint: self_fp,
                peers_store: peers_ref,
                udp_port: discovery_port,
                identity_secret: id_secret,
                device_name: dev_name,
                lan_url: lan_url.clone(),
                tls: use_tls,
                http_port: port,
                version: APP_VERSION,
            });

            println!("==============================================================");
            println!("  BlueInk v{} — Local-First Personal Cloud", APP_VERSION);
            println!("==============================================================");
            println!("  This PC:       {}://127.0.0.1:{}/", scheme, port);
            println!("  Phone / Wi-Fi: {}", lan_url);
            println!("  TLS 1.3:       {}", tls_fp_display);
            println!("  6-Digit PIN:   {} (5 tries / 60s lockout)", pin);
            println!("  Shared Folder: {}", shared);
            println!("  Encrypted DB:  {} ({} paired)", state_dir.join("state.enc").display(), restored_count);
            println!("  WebDAV Drive:  net use Z: {}://127.0.0.1:{}/dav/", scheme, port);
            println!("  UDP Discovery: port {} (Ed25519 beacons)", discovery_port);
            println!("==============================================================");

            if env::var("BLUEINK_NO_OPEN").is_err() {
                #[cfg(target_os = "windows")]
                {
                    let _ = Command::new("cmd")
                        .args(["/C", "start", "", &format!("{}://127.0.0.1:{}/", scheme, port)])
                        .spawn();
                }
            }

            for stream in listener.incoming().flatten() {
                let peer = stream.peer_addr().ok();
                let st = Arc::clone(&state);
                let cfg = tls_cfg.clone();
                thread::spawn(move || serve_tcp_connection(stream, peer, st, cfg));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::sign_beacon;
    use std::time::Instant;

    #[test]
    fn constant_time_eq_matches_only_exact_strings() {
        assert!(ct_eq("123456", "123456"));
        assert!(!ct_eq("123456", "123457"));
        assert!(!ct_eq("123456", "12345"));
    }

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
        let base = env::temp_dir().join(format!("blueink_jail_test_{}", random_hex(4)));
        let nested = base.join("docs");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("hello.txt"), b"ok").unwrap();

        assert!(resolve_jailed_path(&base, "docs/hello.txt").is_some());
        assert!(resolve_jailed_path(&base, "../outside.txt").is_none());
        assert!(resolve_jailed_path(&base, "docs/../../outside.txt").is_none());
        assert!(resolve_jailed_write_target(&base, "docs/new_file.bin").is_some());
        assert!(resolve_jailed_write_target(&base, "../escape.bin").is_none());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn authorization_blocks_unpaired_remote_and_allows_paired_session() {
        let base = env::temp_dir().join(format!("blueink_auth_test_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let mut st = build_initial_state_with_store(0, base.clone(), None, false, None);
        assert!(is_authorized(true, "", &st));
        assert!(!is_authorized(false, "", &st));
        assert!(!is_authorized(false, "blueink_session=forged", &st));
        st.session_hashes.insert(hash_session_token("valid-tok"));
        assert!(is_authorized(false, "blueink_session=valid-tok", &st));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn encrypted_state_roundtrip_and_tamper_rejection() {
        let root = env::temp_dir().join(format!("blueink_enc_root_{}", random_hex(4)));
        let store = env::temp_dir().join(format!("blueink_enc_store_{}", random_hex(4)));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&store);
        fs::create_dir_all(&root).unwrap();

        let mut first = build_initial_state_with_store(0, root.clone(), Some(store.clone()), false, None);
        let fp = first.identity.fingerprint();
        first.session_hashes.insert(hash_session_token("phone-secret-token"));
        first.clipboard = "encrypted-clip".into();
        persist_state(&first);

        let enc_path = store.join("state.enc");
        let raw_blob = fs::read(&enc_path).unwrap();
        assert!(raw_blob.starts_with(b"BIENC1"));
        let raw_lossy = String::from_utf8_lossy(&raw_blob);
        assert!(!raw_lossy.contains("encrypted-clip"));
        assert!(!raw_lossy.contains("phone-secret-token"));

        let mut reloaded = build_initial_state_with_store(0, root.clone(), Some(store.clone()), false, None);
        assert_eq!(reloaded.identity.fingerprint(), fp);
        assert_eq!(reloaded.clipboard, "encrypted-clip");
        assert!(is_authorized(false, "blueink_session=phone-secret-token", &reloaded));

        // Flip 1 byte in ciphertext -> ChaCha20-Poly1305 rejects tampered file
        let mut tampered = raw_blob.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        let key = first.master_key.unwrap();
        assert!(crypto_store::open_json::<PersistedState>(&tampered, &key).is_err());

        // Revoke persists cleanly
        reloaded.session_hashes.clear();
        persist_state(&reloaded);
        let after_revoke = build_initial_state_with_store(0, root.clone(), Some(store.clone()), false, None);
        assert!(!is_authorized(false, "blueink_session=phone-secret-token", &after_revoke));

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn pin_lockout_blocks_after_five_failures_with_429() {
        let base = env::temp_dir().join(format!("blueink_lockout_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let mut init = build_initial_state_with_store(0, base.clone(), None, false, None);
        init.pair_pin = "246810".into();
        let state = Arc::new(Mutex::new(init));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_state = Arc::clone(&state);
        let srv = thread::spawn(move || {
            for _ in 0..6 {
                if let Ok((stream, peer)) = listener.accept() {
                    serve_tcp_connection(stream, Some(peer), Arc::clone(&srv_state), None);
                }
            }
        });

        let send_pin = |pin: &str| -> String {
            let mut s = TcpStream::connect(addr).unwrap();
            let body = format!("{{\"pin\":\"{}\"}}", pin);
            let req = format!(
                "POST /api/pair HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            s.write_all(req.as_bytes()).unwrap();
            let mut resp = String::new();
            s.read_to_string(&mut resp).unwrap();
            resp
        };

        for _ in 0..4 {
            assert!(send_pin("000000").starts_with("HTTP/1.1 401 Unauthorized"));
        }
        let fifth = send_pin("000000");
        assert!(fifth.starts_with("HTTP/1.1 429 Too Many Requests"));
        assert!(fifth.contains("Retry-After: 60"));
        assert!(send_pin("246810").starts_with("HTTP/1.1 429 Too Many Requests"));

        srv.join().unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn tls13_pure_rust_handshake_and_https_status() {
        let base = env::temp_dir().join(format!("blueink_tls_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let mut init = build_initial_state_with_store(0, base.clone(), None, true, None);
        let (tls_cfg, cert_der, fp) = crypto_store::build_tls_server_config(&init.identity, "127.0.0.1").unwrap();
        init.tls_fingerprint = Some(fp.clone());
        let state = Arc::new(Mutex::new(init));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_state = Arc::clone(&state);
        let srv_cfg = Arc::clone(&tls_cfg);
        let srv = thread::spawn(move || {
            if let Ok((stream, peer)) = listener.accept() {
                serve_tcp_connection(stream, Some(peer), srv_state, Some(srv_cfg));
            }
        });

        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert_der).unwrap();
        let client_cfg = Arc::new(
            rustls::ClientConfig::builder_with_provider(Arc::new(rustls_pure::provider()))
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        );
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let conn = rustls::ClientConnection::new(client_cfg, server_name).unwrap();
        let tcp = TcpStream::connect(addr).unwrap();
        let mut tls_client = StreamOwned::new(conn, tcp);
        tls_client
            .write_all(b"GET /api/status HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .unwrap();
        tls_client.flush().unwrap();
        let mut resp = String::new();
        let _ = tls_client.read_to_string(&mut resp);
        srv.join().unwrap();

        assert!(resp.starts_with("HTTP/1.1 200 OK"), "unexpected HTTPS response: {}", resp);
        assert!(resp.contains("\"tlsEnabled\":true"));
        assert!(resp.contains(&fp));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn streaming_download_supports_http_range_206_and_416() {
        let base = env::temp_dir().join(format!("blueink_range_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let payload: Vec<u8> = (0..1024).map(|i| (i & 0xFF) as u8).collect();
        fs::write(base.join("sample.bin"), &payload).unwrap();

        let state = Arc::new(Mutex::new(build_initial_state_with_store(0, base.clone(), None, false, None)));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_state = Arc::clone(&state);
        let srv = thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((stream, peer)) = listener.accept() {
                    serve_tcp_connection(stream, Some(peer), Arc::clone(&srv_state), None);
                }
            }
        });

        let mut s1 = TcpStream::connect(addr).unwrap();
        s1.write_all(b"GET /api/download?path=sample.bin HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=100-199\r\nConnection: close\r\n\r\n").unwrap();
        let mut r1 = Vec::new();
        s1.read_to_end(&mut r1).unwrap();
        let split1 = r1.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let hdr1 = String::from_utf8_lossy(&r1[..split1]);
        assert!(hdr1.starts_with("HTTP/1.1 206 Partial Content"));
        assert!(hdr1.contains("Content-Range: bytes 100-199/1024"));
        assert_eq!(&r1[split1..], &payload[100..200]);

        let mut s2 = TcpStream::connect(addr).unwrap();
        s2.write_all(b"GET /api/download?path=sample.bin HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=5000-6000\r\nConnection: close\r\n\r\n").unwrap();
        let mut r2 = String::new();
        s2.read_to_string(&mut r2).unwrap();
        assert!(r2.starts_with("HTTP/1.1 416 Range Not Satisfiable"));

        srv.join().unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn webdav_read_write_put_mkcol_head_delete_cycle() {
        let base = env::temp_dir().join(format!("blueink_dav_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let state = Arc::new(Mutex::new(build_initial_state_with_store(0, base.clone(), None, false, None)));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_state = Arc::clone(&state);
        let srv = thread::spawn(move || {
            for _ in 0..6 {
                if let Ok((stream, peer)) = listener.accept() {
                    serve_tcp_connection(stream, Some(peer), Arc::clone(&srv_state), None);
                }
            }
        });

        let send = |req: &[u8]| -> Vec<u8> {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(req).unwrap();
            let mut out = Vec::new();
            s.read_to_end(&mut out).unwrap();
            out
        };

        let mk = String::from_utf8_lossy(&send(b"MKCOL /dav/team HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")).to_string();
        assert!(mk.starts_with("HTTP/1.1 201 Created"));

        let body = b"hello webdav rw";
        let put_req = format!(
            "PUT /dav/team/doc.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            String::from_utf8_lossy(body)
        );
        assert!(String::from_utf8_lossy(&send(put_req.as_bytes())).starts_with("HTTP/1.1 201 Created"));

        let head_r = String::from_utf8_lossy(&send(b"HEAD /dav/team/doc.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")).to_string();
        assert!(head_r.starts_with("HTTP/1.1 200 OK"));
        assert!(head_r.contains("Content-Length: 15"));

        let get_r = send(b"GET /dav/team/doc.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        let split = get_r.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        assert_eq!(&get_r[split..], body);

        let escape_r = String::from_utf8_lossy(&send(b"PUT /dav/../evil.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx")).to_string();
        assert!(escape_r.starts_with("HTTP/1.1 403 Forbidden"));

        let del_r = String::from_utf8_lossy(&send(b"DELETE /dav/team/doc.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")).to_string();
        assert!(del_r.starts_with("HTTP/1.1 204 No Content"));

        srv.join().unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn delta_chunk_manifest_and_chunk_fetch_verify_blake3() {
        let base = env::temp_dir().join(format!("blueink_delta_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let payload: Vec<u8> = (0..100_000).map(|i| ((i * 29) & 0xFF) as u8).collect();
        fs::write(base.join("blob.bin"), &payload).unwrap();

        let state = Arc::new(Mutex::new(build_initial_state_with_store(0, base.clone(), None, false, None)));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_state = Arc::clone(&state);
        let srv = thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((stream, peer)) = listener.accept() {
                    serve_tcp_connection(stream, Some(peer), Arc::clone(&srv_state), None);
                }
            }
        });

        let mut s1 = TcpStream::connect(addr).unwrap();
        s1.write_all(b"GET /api/manifest?path=blob.bin HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut r1 = Vec::new();
        s1.read_to_end(&mut r1).unwrap();
        let sp1 = r1.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let manifest: FileManifest = serde_json::from_slice(&r1[sp1..]).unwrap();
        assert_eq!(manifest.chunks.len(), 2);

        let mut s2 = TcpStream::connect(addr).unwrap();
        s2.write_all(b"GET /api/chunk?path=blob.bin&index=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut r2 = Vec::new();
        s2.read_to_end(&mut r2).unwrap();
        let sp2 = r2.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        assert!(manifest.verify_chunk(1, &r2[sp2..]));

        srv.join().unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn lan_discovery_beacon_verifies_ed25519_and_rejects_tampering() {
        let id = DeviceIdentity::generate("Office-PC");
        let now = unix_now();
        let mut beacon = sign_beacon(&id, "https://192.168.1.10:4310/", true, 4310, APP_VERSION, now);
        assert!(discovery::verify_beacon(&beacon, now));
        beacon.lan_url = "https://10.0.0.99:4310/".into();
        assert!(!discovery::verify_beacon(&beacon, now));
        // Expired beacon (> 60s skew) rejected
        let old = sign_beacon(&id, "https://192.168.1.10:4310/", true, 4310, APP_VERSION, now.saturating_sub(120));
        assert!(!discovery::verify_beacon(&old, now));
    }

    #[test]
    fn loopback_upload_blake3_and_download_roundtrip_benchmark() {
        let base = env::temp_dir().join(format!("blueink_bench_{}", random_hex(4)));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let state = Arc::new(Mutex::new(build_initial_state_with_store(0, base.clone(), None, false, None)));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        let server_thread = thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((stream, peer)) = listener.accept() {
                    serve_tcp_connection(stream, Some(peer), Arc::clone(&server_state), None);
                }
            }
        });

        let size: usize = 4 * 1024 * 1024; // 4 MiB streaming round-trip
        let payload: Vec<u8> = (0..size).map(|i| ((i * 17 + 3) & 0xFF) as u8).collect();
        let expected_hash = blake3::hash(&payload).to_hex().to_string();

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
