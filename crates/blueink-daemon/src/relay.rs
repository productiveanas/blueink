use crate::stream_io::{read_http_head, write_http_bytes};
use blueink_core::{sanitize_anywhere_phrase, RelayKeypair};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ROOM_TTL_SECS: u64 = 60 * 60 * 4; // 4 hours max idle room lifetime
const MAX_FRAME_QUEUE: usize = 256;
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024; // 8 MiB per encrypted chunk frame

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random_id(bytes_len: usize) -> String {
    use rand_core::{OsRng, RngCore};
    let mut b = vec![0u8; bytes_len];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayJoinRequest {
    pub req_id: String,
    pub device_name: String,
    pub os_label: String,
    pub guest_pub_hex: String,
    pub status: String, // "pending" | "approved" | "declined"
    pub created_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayEncryptedFrame {
    pub seq: u64,
    pub from_role: String, // "host" | "guest"
    pub session_id: String,
    pub payload_b64: String, // opaque ChaCha20-Poly1305 BIR1 frame — relay NEVER decrypts
    pub sent_unix: u64,
}

struct RelayRoom {
    phrase: String,
    host_pub_hex: String,
    host_device_name: String,
    host_os_label: String,
    host_secret: String,
    pending: Vec<RelayJoinRequest>,
    approved_sessions: HashMap<String, String>, // session_id -> guest_pub_hex
    frames: VecDeque<RelayEncryptedFrame>,
    next_seq: u64,
    last_active_unix: u64,
}

#[derive(Debug, Clone)]
pub struct HoldBlobMeta {
    pub blob_id: String,
    pub encrypted_size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct HoldRecord {
    pub code: String,
    pub mode: String, // "approval" | "handsoff"
    pub status: String, // "pending" | "ready" | "claimed_final" | "burned" | "deleted"
    pub sender_device_name: String,
    pub burn_after_read: bool,
    pub max_downloads: u32,
    pub downloads: u32,
    pub total_bytes: u64,
    pub blobs: Vec<HoldBlobMeta>,
    pub encrypted_manifest_b64: String,
    pub delete_token_hash: String,
    pub created_unix: u64,
    pub expires_unix: u64,
}

#[derive(Default)]
struct RelayStore {
    rooms: HashMap<String, RelayRoom>,
    holds: HashMap<String, HoldRecord>,
    hold_dir: Option<std::path::PathBuf>,
    hold_max_bytes: u64,
}

impl RelayStore {
    fn prune(&mut self, now: u64) {
        self.rooms
            .retain(|_, r| now.saturating_sub(r.last_active_unix) <= ROOM_TTL_SECS);
        let dir_opt = self.hold_dir.clone();
        let mut remove_codes = Vec::new();
        for (code, h) in &self.holds {
            if now > h.expires_unix || h.status == "burned" || h.status == "deleted" {
                remove_codes.push(code.clone());
            }
        }
        for code in remove_codes {
            if let Some(dir) = &dir_opt {
                let _ = std::fs::remove_dir_all(dir.join(&code));
            }
            self.holds.remove(&code);
        }
    }

    fn active_hold_bytes(&self) -> u64 {
        self.holds.values().map(|h| h.total_bytes).sum()
    }
}

fn sha256_hex_str(s: &str) -> String {
    blake3::hash(s.as_bytes()).to_hex().to_string()
}

fn sanitize_hold_code(raw: &str) -> Option<String> {
    let clean: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if clean.len() >= 6 && clean.len() <= 24 {
        Some(clean)
    } else {
        None
    }
}

fn sanitize_blob_id(raw: &str) -> Option<String> {
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(64)
        .collect();
    if !clean.is_empty() {
        Some(clean)
    } else {
        None
    }
}

/// Starts the self-hostable E2E encrypted blind relay server (`blueink relay`).
/// Without `hold_dir`, runs strictly zero-disk in-memory. With `hold_dir`, also enables
/// the 24h encrypted hold backend (`/relay/hold/*`) with zero cloud dependencies.
pub fn run_relay_server(port: u16) -> Result<(), String> {
    run_relay_server_with_hold(port, None, 500)
}

pub fn run_relay_server_with_hold(
    port: u16,
    hold_dir: Option<std::path::PathBuf>,
    hold_max_mb: u64,
) -> Result<(), String> {
    let listener = TcpListener::bind(("0.0.0.0", port))
        .map_err(|e| format!("Failed to bind relay port {}: {}", port, e))?;
    let mut initial = RelayStore::default();
    if let Some(ref d) = hold_dir {
        let _ = std::fs::create_dir_all(d);
        initial.hold_dir = Some(d.clone());
        initial.hold_max_bytes = hold_max_mb.max(1) * 1024 * 1024;
    }
    let store = Arc::new(Mutex::new(initial));
    if let Some(ref d) = hold_dir {
        println!(
            "BlueInk Blind Relay listening on 0.0.0.0:{} (E2EE relay + encrypted hold at {}, cap {} MiB)",
            port,
            d.display(),
            hold_max_mb.max(1)
        );
        let st_bg = Arc::clone(&store);
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(60));
            if let Ok(mut st) = st_bg.lock() {
                st.prune(unix_now());
            }
        });
    } else {
        println!("BlueInk Blind Relay listening on 0.0.0.0:{} (zero-disk, X25519 + ChaCha20-Poly1305)", port);
    }

    for stream in listener.incoming().flatten() {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
        let st = Arc::clone(&store);
        thread::spawn(move || handle_relay_conn(stream, st));
    }
    Ok(())
}

/// Spawns a relay server with an optional temporary hold directory for tests.
#[cfg(test)]
pub fn spawn_relay_server_with_hold_for_tests(hold_dir: Option<std::path::PathBuf>, hold_max_mb: u64) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut initial = RelayStore::default();
    if let Some(d) = hold_dir {
        let _ = std::fs::create_dir_all(&d);
        initial.hold_dir = Some(d);
        initial.hold_max_bytes = hold_max_mb.max(1) * 1024 * 1024;
    }
    let store = Arc::new(Mutex::new(initial));
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let st = Arc::clone(&store);
            thread::spawn(move || handle_relay_conn(stream, st));
        }
    });
    port
}

/// Spawns a relay server on an ephemeral or chosen port in a background thread (used in tests).
#[cfg(test)]
pub fn spawn_relay_server_for_tests() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let store = Arc::new(Mutex::new(RelayStore::default()));
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let st = Arc::clone(&store);
            thread::spawn(move || handle_relay_conn(stream, st));
        }
    });
    port
}

fn read_body(stream: &mut TcpStream, initial: &[u8], content_length: u64, max: usize) -> Vec<u8> {
    use std::io::Read;
    let want = (content_length as usize).min(max);
    let mut out = Vec::with_capacity(want.min(64 * 1024));
    let take = initial.len().min(want);
    out.extend_from_slice(&initial[..take]);
    let mut buf = [0u8; 8192];
    while out.len() < want {
        let rem = (want - out.len()).min(buf.len());
        match stream.read(&mut buf[..rem]) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    out
}

fn query_val(full_path: &str, key: &str) -> Option<String> {
    let qs = full_path.split('?').nth(1)?;
    for pair in qs.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn handle_relay_conn(mut stream: TcpStream, store: Arc<Mutex<RelayStore>>) {
    let Some(head) = read_http_head(&mut stream) else {
        return;
    };
    let cors = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, PUT, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, X-Relay-Secret, X-Delete-Token\r\n";
    if head.method == "OPTIONS" {
        write_http_bytes(&mut stream, "204 No Content", "text/plain", b"", cors);
        return;
    }

    let path = head.full_path.split('?').next().unwrap_or("/");
    if head.method == "GET" && (path == "/relay/health" || path == "/healthz") {
        let st = store.lock().unwrap();
        let body = serde_json::json!({
            "ok": true,
            "service": "blueink-blind-relay",
            "version": crate::APP_VERSION,
            "mode": "zero-disk-memory-only",
            "activeRooms": st.rooms.len(),
        });
        write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&body).unwrap(), cors);
        return;
    }

    if head.method == "POST" && path == "/relay/room" {
        let body = read_body(&mut stream, &head.initial_body, head.content_length, 16 * 1024);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let phrase = sanitize_anywhere_phrase(v["phrase"].as_str().unwrap_or(""));
        let host_pub_hex = v["hostPubKeyHex"].as_str().unwrap_or("").trim().to_string();
        if host_pub_hex.len() != 64 {
            write_http_bytes(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Valid X25519 hostPubKeyHex required"}"#, cors);
            return;
        }
        let host_secret = random_id(16);
        let now = unix_now();
        let mut st = store.lock().unwrap();
        st.prune(now);
        st.rooms.insert(
            phrase.clone(),
            RelayRoom {
                phrase: phrase.clone(),
                host_pub_hex,
                host_device_name: v["deviceName"].as_str().unwrap_or("BlueInk Host").to_string(),
                host_os_label: v["osLabel"].as_str().unwrap_or("desktop").to_string(),
                host_secret: host_secret.clone(),
                pending: Vec::new(),
                approved_sessions: HashMap::new(),
                frames: VecDeque::new(),
                next_seq: 1,
                last_active_unix: now,
            },
        );
        let resp = serde_json::json!({ "ok": true, "phrase": phrase, "hostSecret": host_secret });
        write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
        return;
    }

    if path == "/relay/hold/create" && head.method == "POST" {
        let body = read_body(&mut stream, &head.initial_body, head.content_length, 256 * 1024);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let mut st = store.lock().unwrap();
        let Some(hold_dir) = st.hold_dir.clone() else {
            write_http_bytes(&mut stream, "501 Not Implemented", "application/json", br#"{"ok":false,"fallbackLocal":true,"error":"Encrypted hold is disabled on this relay. Start with --hold-dir <path>."}"#, cors);
            return;
        };
        let now = unix_now();
        st.prune(now);
        let mode = if v["mode"].as_str() == Some("handsoff") { "handsoff" } else { "approval" };
        let burn = v["burnAfterRead"].as_bool().unwrap_or(false);
        let max_downloads = if burn { 1 } else { v["maxDownloads"].as_u64().unwrap_or(3).clamp(1, 10) as u32 };
        let ttl_secs = v["ttlSeconds"].as_u64().unwrap_or(86400).clamp(300, 86400);
        let mut blobs = Vec::new();
        let mut total_bytes = 0u64;
        if let Some(arr) = v["blobs"].as_array() {
            for b in arr.iter().take(50) {
                let Some(bid) = b["blobId"].as_str().and_then(sanitize_blob_id) else {
                    write_http_bytes(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Invalid blobId"}"#, cors);
                    return;
                };
                let sz = b["encryptedSizeBytes"].as_u64().unwrap_or(0);
                total_bytes = total_bytes.saturating_add(sz);
                blobs.push(HoldBlobMeta { blob_id: bid, encrypted_size_bytes: sz });
            }
        }
        if st.active_hold_bytes().saturating_add(total_bytes) > st.hold_max_bytes {
            write_http_bytes(&mut stream, "429 Too Many Requests", "application/json", br#"{"ok":false,"fallbackLocal":true,"error":"Relay hold storage limit reached."}"#, cors);
            return;
        }
        let code = random_id(5);
        let delete_token = random_id(24);
        let _ = std::fs::create_dir_all(hold_dir.join(&code));
        let host_hdr = head.header("host").unwrap_or("127.0.0.1");
        let base_url = format!("http://{}", host_hdr);
        let uploads: Vec<_> = blobs
            .iter()
            .map(|b| {
                serde_json::json!({
                    "blobId": b.blob_id,
                    "contentLength": b.encrypted_size_bytes,
                    "putUrl": format!("{}/relay/hold/{}/blob/{}?token={}", base_url, code, b.blob_id, delete_token),
                })
            })
            .collect();
        let expires_unix = now + ttl_secs;
        let rec = HoldRecord {
            code: code.clone(),
            mode: mode.into(),
            status: if blobs.is_empty() { "ready".into() } else { "pending".into() },
            sender_device_name: v["senderDeviceName"].as_str().unwrap_or("BlueInk Device").chars().take(80).collect(),
            burn_after_read: burn,
            max_downloads,
            downloads: 0,
            total_bytes,
            blobs,
            encrypted_manifest_b64: v["encryptedManifestB64"].as_str().unwrap_or("").to_string(),
            delete_token_hash: sha256_hex_str(&delete_token),
            created_unix: now,
            expires_unix,
        };
        st.holds.insert(code.clone(), rec);
        let resp = serde_json::json!({
            "ok": true,
            "code": code,
            "deleteToken": delete_token,
            "mode": mode,
            "storageBackend": "self_hosted",
            "expiresUnix": expires_unix,
            "maxDownloads": max_downloads,
            "uploads": uploads,
        });
        write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
        return;
    }

    if let Some(rest) = path.strip_prefix("/relay/hold/") {
        let parts: Vec<&str> = rest.split('/').collect();
        let Some(code) = parts.first().and_then(|c| sanitize_hold_code(c)) else {
            write_http_bytes(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Invalid hold code"}"#, cors);
            return;
        };
        if parts.len() == 1 && head.method == "DELETE" {
            let tok = head
                .header("x-delete-token")
                .map(|s| s.to_string())
                .or_else(|| query_val(&head.full_path, "deleteToken"))
                .unwrap_or_default();
            let mut st = store.lock().unwrap();
            let Some(rec) = st.holds.get(&code) else {
                write_http_bytes(&mut stream, "200 OK", "application/json", br#"{"ok":true,"deleted":false}"#, cors);
                return;
            };
            if rec.delete_token_hash != sha256_hex_str(&tok) {
                write_http_bytes(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Invalid delete token"}"#, cors);
                return;
            }
            if let Some(dir) = st.hold_dir.clone() {
                let _ = std::fs::remove_dir_all(dir.join(&code));
            }
            st.holds.remove(&code);
            write_http_bytes(&mut stream, "200 OK", "application/json", br#"{"ok":true,"deleted":true}"#, cors);
            return;
        }
        if parts.len() == 3 && parts[1] == "blob" {
            let Some(blob_id) = sanitize_blob_id(parts[2]) else {
                write_http_bytes(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Invalid blobId"}"#, cors);
                return;
            };
            if head.method == "PUT" {
                let tok = head
                    .header("x-delete-token")
                    .map(|s| s.to_string())
                    .or_else(|| query_val(&head.full_path, "token"))
                    .unwrap_or_default();
                let (dest_path, expected_len) = {
                    let st = store.lock().unwrap();
                    let Some(dir) = st.hold_dir.clone() else {
                        write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Hold disabled"}"#, cors);
                        return;
                    };
                    let Some(rec) = st.holds.get(&code) else {
                        write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Hold not found"}"#, cors);
                        return;
                    };
                    if rec.delete_token_hash != sha256_hex_str(&tok) {
                        write_http_bytes(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Forbidden"}"#, cors);
                        return;
                    }
                    let Some(b) = rec.blobs.iter().find(|x| x.blob_id == blob_id) else {
                        write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Blob not registered"}"#, cors);
                        return;
                    };
                    (dir.join(&code).join(&blob_id), b.encrypted_size_bytes)
                };
                if head.content_length != expected_len {
                    write_http_bytes(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Content-Length mismatch"}"#, cors);
                    return;
                }
                match crate::stream_io::stream_body_to_file(&mut stream, &head.initial_body, expected_len, &dest_path, expected_len + 1) {
                    Ok((n, _)) if n == expected_len => {
                        let resp = serde_json::json!({ "ok": true, "blobId": blob_id, "bytes": n });
                        write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
                    }
                    _ => {
                        let _ = std::fs::remove_file(&dest_path);
                        write_http_bytes(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Upload failed"}"#, cors);
                    }
                }
                return;
            }
            if head.method == "GET" {
                let file_path = {
                    let st = store.lock().unwrap();
                    let Some(dir) = st.hold_dir.clone() else {
                        write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Hold disabled"}"#, cors);
                        return;
                    };
                    let Some(rec) = st.holds.get(&code) else {
                        write_http_bytes(&mut stream, "410 Gone", "application/json", br#"{"ok":false,"error":"Hold expired or deleted"}"#, cors);
                        return;
                    };
                    if unix_now() > rec.expires_unix || rec.status == "burned" || rec.status == "deleted" {
                        write_http_bytes(&mut stream, "410 Gone", "application/json", br#"{"ok":false,"error":"Hold expired or burned"}"#, cors);
                        return;
                    }
                    dir.join(&code).join(&blob_id)
                };
                if !file_path.exists() {
                    write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Blob not found"}"#, cors);
                    return;
                }
                let _ = crate::stream_io::stream_file_response(&mut stream, &file_path, "application/octet-stream", None, "GET");
                return;
            }
        }
        if parts.len() == 2 {
            match (head.method.as_str(), parts[1]) {
                ("POST", "complete") => {
                    let tok = head.header("x-delete-token").unwrap_or("").to_string();
                    let body = read_body(&mut stream, &head.initial_body, head.content_length, 256 * 1024);
                    let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                    let mut st = store.lock().unwrap();
                    let Some(rec) = st.holds.get_mut(&code) else {
                        write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Hold not found"}"#, cors);
                        return;
                    };
                    if rec.delete_token_hash != sha256_hex_str(&tok) {
                        write_http_bytes(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Forbidden"}"#, cors);
                        return;
                    }
                    rec.status = "ready".into();
                    if let Some(m) = v["encryptedManifestB64"].as_str() {
                        if !m.is_empty() {
                            rec.encrypted_manifest_b64 = m.to_string();
                        }
                    }
                    let resp = serde_json::json!({ "ok": true, "code": code, "status": "ready", "expiresUnix": rec.expires_unix });
                    write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
                    return;
                }
                ("GET", "meta") => {
                    let st = store.lock().unwrap();
                    let Some(rec) = st.holds.get(&code) else {
                        write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Not found"}"#, cors);
                        return;
                    };
                    if rec.status == "burned" || rec.status == "deleted" || rec.status == "claimed_final" || unix_now() > rec.expires_unix {
                        write_http_bytes(&mut stream, "410 Gone", "application/json", br#"{"ok":false,"status":"burned","error":"Expired or already picked up"}"#, cors);
                        return;
                    }
                    let resp = serde_json::json!({
                        "ok": true,
                        "code": code,
                        "status": rec.status,
                        "mode": rec.mode,
                        "senderDeviceName": rec.sender_device_name,
                        "burnAfterRead": rec.burn_after_read,
                        "expiresUnix": rec.expires_unix,
                        "downloadsRemaining": rec.max_downloads.saturating_sub(rec.downloads),
                        "blobCount": rec.blobs.len(),
                        "encryptedManifestB64": if rec.mode == "handsoff" { rec.encrypted_manifest_b64.as_str() } else { "" },
                    });
                    write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
                    return;
                }
                ("POST", "claim") => {
                    let host_hdr = head.header("host").unwrap_or("127.0.0.1").to_string();
                    let body = read_body(&mut stream, &head.initial_body, head.content_length, 32 * 1024);
                    let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                    let wanted: Option<Vec<String>> = v["blobIds"].as_array().map(|a| {
                        a.iter().filter_map(|x| x.as_str().and_then(sanitize_blob_id)).collect()
                    });
                    let mut st = store.lock().unwrap();
                    let Some(rec) = st.holds.get_mut(&code) else {
                        write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Not found"}"#, cors);
                        return;
                    };
                    if unix_now() > rec.expires_unix || rec.status != "ready" || rec.downloads >= rec.max_downloads {
                        write_http_bytes(&mut stream, "410 Gone", "application/json", br#"{"ok":false,"error":"Pickup limit reached or expired"}"#, cors);
                        return;
                    }
                    rec.downloads += 1;
                    let is_final = rec.downloads >= rec.max_downloads;
                    if is_final {
                        rec.status = "claimed_final".into();
                    }
                    let downloads: Vec<_> = rec
                        .blobs
                        .iter()
                        .filter(|b| wanted.as_ref().map(|w| w.is_empty() || w.contains(&b.blob_id)).unwrap_or(true))
                        .map(|b| {
                            serde_json::json!({
                                "blobId": b.blob_id,
                                "encryptedSizeBytes": b.encrypted_size_bytes,
                                "getUrl": format!("http://{}/relay/hold/{}/blob/{}", host_hdr, code, b.blob_id),
                            })
                        })
                        .collect();
                    let resp = serde_json::json!({
                        "ok": true,
                        "code": code,
                        "downloadsRemaining": rec.max_downloads.saturating_sub(rec.downloads),
                        "finalDownload": is_final,
                        "downloads": downloads,
                    });
                    write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
                    return;
                }
                ("POST", "ack") => {
                    let mut st = store.lock().unwrap();
                    let dir_opt = st.hold_dir.clone();
                    let mut deleted = false;
                    if let Some(rec) = st.holds.get_mut(&code) {
                        if rec.status == "claimed_final" || rec.downloads >= rec.max_downloads {
                            rec.status = "burned".into();
                            rec.encrypted_manifest_b64.clear();
                            if let Some(dir) = dir_opt {
                                let _ = std::fs::remove_dir_all(dir.join(&code));
                            }
                            deleted = true;
                        }
                    }
                    let resp = serde_json::json!({ "ok": true, "deleted": deleted });
                    write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
                    return;
                }
                _ => {}
            }
        }
        write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Unknown hold route"}"#, cors);
        return;
    }

    if let Some(rest) = path.strip_prefix("/relay/room/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() < 2 {
            write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Not found"}"#, cors);
            return;
        }
        let phrase = sanitize_anywhere_phrase(parts[0]);
        let action = parts[1];

        match (head.method.as_str(), action) {
            ("POST", "join") => {
                let body = read_body(&mut stream, &head.initial_body, head.content_length, 16 * 1024);
                let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                let guest_pub_hex = v["guestPubKeyHex"].as_str().unwrap_or("").trim().to_string();
                if guest_pub_hex.len() != 64 {
                    write_http_bytes(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Valid X25519 guestPubKeyHex required"}"#, cors);
                    return;
                }
                let mut st = store.lock().unwrap();
                let Some(room) = st.rooms.get_mut(&phrase) else {
                    write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Room not found. Check the two-word phrase."}"#, cors);
                    return;
                };
                let req_id = random_id(10);
                room.pending.push(RelayJoinRequest {
                    req_id: req_id.clone(),
                    device_name: v["deviceName"].as_str().unwrap_or("Guest Device").to_string(),
                    os_label: v["osLabel"].as_str().unwrap_or("mobile").to_string(),
                    guest_pub_hex,
                    status: "pending".into(),
                    created_unix: unix_now(),
                });
                room.last_active_unix = unix_now();
                let resp = serde_json::json!({
                    "ok": true,
                    "reqId": req_id,
                    "hostPubKeyHex": room.host_pub_hex,
                    "hostDeviceName": room.host_device_name,
                    "hostOsLabel": room.host_os_label,
                });
                write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
            }
            ("GET", "pending") => {
                let secret = head.header("x-relay-secret").unwrap_or("").to_string();
                let st = store.lock().unwrap();
                let Some(room) = st.rooms.get(&phrase) else {
                    write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Room not found"}"#, cors);
                    return;
                };
                if room.host_secret != secret {
                    write_http_bytes(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Forbidden"}"#, cors);
                    return;
                }
                let pend: Vec<_> = room.pending.iter().filter(|r| r.status == "pending").cloned().collect();
                let resp = serde_json::json!({ "ok": true, "pending": pend });
                write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
            }
            ("POST", "approve") => {
                let secret = head.header("x-relay-secret").unwrap_or("").to_string();
                let body = read_body(&mut stream, &head.initial_body, head.content_length, 8192);
                let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                let req_id = v["reqId"].as_str().unwrap_or("");
                let accept = v["accept"].as_bool().unwrap_or(false);
                let mut st = store.lock().unwrap();
                let Some(room) = st.rooms.get_mut(&phrase) else {
                    write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Room not found"}"#, cors);
                    return;
                };
                if room.host_secret != secret {
                    write_http_bytes(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Forbidden"}"#, cors);
                    return;
                }
                let Some(entry) = room.pending.iter_mut().find(|r| r.req_id == req_id) else {
                    write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Join request not found"}"#, cors);
                    return;
                };
                entry.status = if accept { "approved".into() } else { "declined".into() };
                let guest_pub = entry.guest_pub_hex.clone();
                if accept {
                    room.approved_sessions.insert(req_id.to_string(), guest_pub.clone());
                }
                room.last_active_unix = unix_now();
                let resp = serde_json::json!({
                    "ok": true,
                    "status": entry.status,
                    "sessionId": req_id,
                    "guestPubKeyHex": if accept { Some(guest_pub) } else { None },
                });
                write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
            }
            ("POST", "send") => {
                let body = read_body(&mut stream, &head.initial_body, head.content_length, MAX_FRAME_BYTES);
                let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                let session_id = v["sessionId"].as_str().unwrap_or("").to_string();
                let from_role = v["fromRole"].as_str().unwrap_or("guest").to_string();
                let payload_b64 = v["payloadB64"].as_str().unwrap_or("").to_string();
                if payload_b64.is_empty() || payload_b64.len() > MAX_FRAME_BYTES {
                    write_http_bytes(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"Invalid encrypted frame"}"#, cors);
                    return;
                }
                let mut st = store.lock().unwrap();
                let Some(room) = st.rooms.get_mut(&phrase) else {
                    write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Room not found"}"#, cors);
                    return;
                };
                if !room.approved_sessions.contains_key(&session_id) {
                    write_http_bytes(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"Session not approved"}"#, cors);
                    return;
                }
                let seq = room.next_seq;
                room.next_seq += 1;
                if room.frames.len() >= MAX_FRAME_QUEUE {
                    room.frames.pop_front();
                }
                room.frames.push_back(RelayEncryptedFrame {
                    seq,
                    from_role,
                    session_id,
                    payload_b64,
                    sent_unix: unix_now(),
                });
                room.last_active_unix = unix_now();
                let resp = serde_json::json!({ "ok": true, "seq": seq, "room": room.phrase });
                write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
            }
            ("GET", "poll") => {
                let session_id = query_val(&head.full_path, "sessionId").unwrap_or_default();
                let want_from = query_val(&head.full_path, "from").unwrap_or_else(|| "host".into());
                let since: u64 = query_val(&head.full_path, "since")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                let st = store.lock().unwrap();
                let Some(room) = st.rooms.get(&phrase) else {
                    write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Room not found"}"#, cors);
                    return;
                };
                let status = room
                    .pending
                    .iter()
                    .find(|r| r.req_id == session_id)
                    .map(|r| r.status.as_str())
                    .unwrap_or("unknown");
                let frames: Vec<_> = room
                    .frames
                    .iter()
                    .filter(|f| f.session_id == session_id && f.from_role == want_from && f.seq > since)
                    .cloned()
                    .collect();
                let resp = serde_json::json!({ "ok": true, "status": status, "frames": frames });
                write_http_bytes(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&resp).unwrap(), cors);
            }
            _ => {
                write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Unknown relay route"}"#, cors);
            }
        }
        return;
    }

    write_http_bytes(&mut stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"Not found"}"#, cors);
}

pub const DEFAULT_GUEST_CONNECT_URL: &str = "https://blueink.redlineseal.com";

pub fn guest_connect_base_url() -> String {
    std::env::var("BLUEINK_WEB_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .unwrap_or_else(|| DEFAULT_GUEST_CONNECT_URL.to_string())
}

/// Active end-to-end encrypted Anywhere session keyed by relay `session_id`.
#[derive(Debug, Clone)]
pub struct AnywhereSession {
    pub key: [u8; 32],
    pub last_guest_seq: u64,
    pub device_name: String,
    pub os_label: String,
    pub phrase: String,
}

/// Holds daemon-side state for opt-in Anywhere Mode (E2E encrypted blind relay).
pub struct AnywhereState {
    pub enabled: bool,
    pub connected: bool,
    pub last_error: Option<String>,
    pub phrase: String,
    pub relay_url: String,
    pub keypair: RelayKeypair,
    pub host_secret: Option<String>,
    pub active_sessions: HashMap<String, AnywhereSession>,
}

impl AnywhereState {
    pub fn new(phrase: String, relay_url: String) -> Self {
        Self {
            enabled: false,
            connected: false,
            last_error: None,
            phrase,
            relay_url,
            keypair: RelayKeypair::generate(),
            host_secret: None,
            active_sessions: HashMap::new(),
        }
    }

    pub fn connect_url(&self) -> String {
        format!("{}?code={}", guest_connect_base_url(), self.phrase)
    }

    pub fn public_status(&self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.enabled,
            "connected": self.connected,
            "lastError": self.last_error,
            "phrase": self.phrase,
            "relayUrl": self.relay_url,
            "connectUrl": self.connect_url(),
            "hostPubKeyHex": self.keypair.public_hex(),
            "activeSessions": self.active_sessions.len(),
            "encryption": "X25519 + ChaCha20-Poly1305 (zero-disk relay)",
        })
    }
}

pub(crate) fn parse_http_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let (is_tls, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("Unsupported relay URL scheme: {}", url));
    };
    let (host_port, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>().map_err(|_| "Invalid port in relay URL".to_string())?,
        ),
        None => (host_port.to_string(), if is_tls { 443 } else { 80 }),
    };
    Ok((is_tls, host, port, path.to_string()))
}

/// Cached pure-Rust `rustls` client config (`ring` + `webpki-roots`) so relay calls never
/// rebuild the root cert store or crypto provider on every request.
fn shared_tls_client_config() -> Result<Arc<rustls::ClientConfig>, String> {
    static CFG: OnceLock<Result<Arc<rustls::ClientConfig>, String>> = OnceLock::new();
    CFG.get_or_init(|| {
        let mut root_store = rustls::RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[allow(deprecated)] // Pure-Rust `ring` avoids C/cmake cross-compile requirements on Android/ARM64.
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("TLS protocol init failed: {}", e))?
            .with_root_certificates(root_store)
            .with_no_client_auth();
        Ok(Arc::new(cfg))
    })
    .clone()
}

enum PooledIo {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl std::io::Read for PooledIo {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            PooledIo::Plain(s) => s.read(buf),
            PooledIo::Tls(s) => s.read(buf),
        }
    }
}

impl std::io::Write for PooledIo {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            PooledIo::Plain(s) => s.write(buf),
            PooledIo::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            PooledIo::Plain(s) => s.flush(),
            PooledIo::Tls(s) => s.flush(),
        }
    }
}

struct PooledConn {
    io: PooledIo,
    leftover: Vec<u8>,
}

type RelayConnPoolMap = Mutex<HashMap<(String, u16, bool), Vec<PooledConn>>>;

fn relay_conn_pool() -> &'static RelayConnPoolMap {
    static POOL: OnceLock<RelayConnPoolMap> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn open_relay_conn(host: &str, port: u16, is_tls: bool) -> Result<PooledConn, String> {
    use std::net::ToSocketAddrs;
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS lookup failed for {}: {}", host, e))?
        .next()
        .ok_or_else(|| format!("No address resolved for {}", host))?;
    let connect_timeout = if is_tls { Duration::from_secs(6) } else { Duration::from_millis(2500) };
    let io_timeout = if is_tls { Duration::from_secs(10) } else { Duration::from_secs(6) };
    let tcp = TcpStream::connect_timeout(&addr, connect_timeout)
        .map_err(|e| format!("Could not connect to {}: {}", host, e))?;
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(io_timeout));
    let _ = tcp.set_write_timeout(Some(io_timeout));
    let io = if is_tls {
        let cfg = shared_tls_client_config()?;
        let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
            .map_err(|_| format!("Invalid TLS host name: {}", host))?;
        let conn = rustls::ClientConnection::new(cfg, server_name)
            .map_err(|e| format!("TLS init failed for {}: {}", host, e))?;
        PooledIo::Tls(Box::new(rustls::StreamOwned::new(conn, tcp)))
    } else {
        PooledIo::Plain(tcp)
    };
    Ok(PooledConn {
        io,
        leftover: Vec::new(),
    })
}

fn read_exact_buffered(conn: &mut PooledConn, needed: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut out = Vec::with_capacity(needed);
    if !conn.leftover.is_empty() {
        let take = needed.min(conn.leftover.len());
        out.extend_from_slice(&conn.leftover[..take]);
        conn.leftover.drain(..take);
    }
    let mut buf = [0u8; 8192];
    while out.len() < needed {
        let want = (needed - out.len()).min(buf.len());
        let n = conn.io.read(&mut buf[..want]).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Connection closed prematurely".into());
        }
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

fn read_line_buffered(conn: &mut PooledConn) -> Result<Vec<u8>, String> {
    use std::io::Read;
    loop {
        if let Some(pos) = conn.leftover.iter().position(|&b| b == b'\n') {
            let line = conn.leftover[..=pos].to_vec();
            conn.leftover.drain(..=pos);
            return Ok(line);
        }
        let mut buf = [0u8; 4096];
        let n = conn.io.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("EOF reading relay line".into());
        }
        conn.leftover.extend_from_slice(&buf[..n]);
        if conn.leftover.len() > 256 * 1024 {
            return Err("Relay line too long".into());
        }
    }
}

fn read_chunked_keepalive(conn: &mut PooledConn) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let line = read_line_buffered(conn)?;
        let line_str = String::from_utf8_lossy(&line);
        let size_hex = line_str.trim().split(';').next().unwrap_or("");
        let chunk_len = usize::from_str_radix(size_hex, 16)
            .map_err(|_| "Invalid chunk size from relay".to_string())?;
        if chunk_len == 0 {
            // Drain trailer lines until blank CRLF
            loop {
                let tr = read_line_buffered(conn)?;
                if tr == b"\r\n" || tr == b"\n" {
                    break;
                }
            }
            break;
        }
        let data = read_exact_buffered(conn, chunk_len)?;
        out.extend_from_slice(&data);
        let _ = read_line_buffered(conn)?; // trailing CRLF
    }
    Ok(out)
}

pub fn extract_set_cookie(headers: &str, cookie_name: &str) -> Option<String> {
    let prefix = format!("{}=", cookie_name);
    for line in headers.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case("set-cookie") {
            continue;
        }
        let first = v.split(';').next().unwrap_or("").trim();
        if let Some(val) = first.strip_prefix(&prefix) {
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn perform_http_raw_once(
    conn: &mut PooledConn,
    req_bytes: &[u8],
    body_bytes: &[u8],
) -> Result<(u16, String, Vec<u8>, bool), String> {
    use std::io::{Read, Write};
    conn.io.write_all(req_bytes).map_err(|e| format!("write error: {}", e))?;
    if !body_bytes.is_empty() {
        conn.io.write_all(body_bytes).map_err(|e| format!("body write error: {}", e))?;
    }
    conn.io.flush().map_err(|e| format!("flush error: {}", e))?;

    // Read headers until \r\n\r\n
    let mut buf = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = conn.leftover.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        let n = conn.io.read(&mut buf).map_err(|e| format!("read error: {}", e))?;
        if n == 0 {
            return Err("Empty or truncated response".into());
        }
        conn.leftover.extend_from_slice(&buf[..n]);
        if conn.leftover.len() > 128 * 1024 {
            return Err("Response headers too large".into());
        }
    };
    let headers_str = String::from_utf8_lossy(&conn.leftover[..header_end]).to_string();
    conn.leftover.drain(..header_end + 4);

    let status_code = headers_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    let lower = headers_str.to_ascii_lowercase();
    let is_chunked = lower.contains("transfer-encoding: chunked");
    let conn_close = lower.contains("connection: close");
    let content_len = headers_str
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        });

    let (body, keep_alive) = if is_chunked {
        (read_chunked_keepalive(conn)?, !conn_close)
    } else if let Some(len) = content_len {
        (read_exact_buffered(conn, len)?, !conn_close)
    } else {
        let mut rest = std::mem::take(&mut conn.leftover);
        let _ = conn.io.read_to_end(&mut rest);
        (rest, false)
    };

    Ok((status_code, headers_str, body, keep_alive))
}

/// Persistent HTTP/1.1 Keep-Alive raw client supporting custom headers (Cookie, X-BlueInk-Device-Token, etc.)
/// and returning response headers alongside raw body bytes.
pub fn http_request_raw(
    method: &str,
    url: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<(u16, String, Vec<u8>), String> {
    let (is_tls, host, port, path) = parse_http_url(url)?;
    let body_bytes = body.unwrap_or(&[]);
    let host_hdr = if (is_tls && port == 443) || (!is_tls && port == 80) {
        host.clone()
    } else {
        format!("{}:{}", host, port)
    };
    let mut extras = String::new();
    let mut has_content_type = false;
    let mut has_accept = false;
    for (k, v) in extra_headers {
        if k.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        if k.eq_ignore_ascii_case("accept") {
            has_accept = true;
        }
        extras.push_str(&format!("{}: {}\r\n", k, v));
    }
    let accept_hdr = if has_accept { "" } else { "Accept: */*\r\n" };
    let ct_hdr = if has_content_type || body_bytes.is_empty() {
        ""
    } else {
        "Content-Type: application/json\r\n"
    };
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: BlueInk/2.1.3\r\n{}{}{}Content-Length: {}\r\nConnection: keep-alive\r\n\r\n",
        method, path, host_hdr, accept_hdr, ct_hdr, extras, body_bytes.len()
    );
    let pool_key = (host.clone(), port, is_tls);

    let pooled = {
        relay_conn_pool()
            .lock()
            .ok()
            .and_then(|mut map| map.get_mut(&pool_key).and_then(|v| v.pop()))
    };
    if let Some(mut conn) = pooled {
        if let Ok((status, resp_hdrs, resp_body, keep)) = perform_http_raw_once(&mut conn, req.as_bytes(), body_bytes) {
            if keep {
                if let Ok(mut map) = relay_conn_pool().lock() {
                    let list = map.entry(pool_key).or_default();
                    if list.len() < 4 {
                        list.push(conn);
                    }
                }
            }
            return Ok((status, resp_hdrs, resp_body));
        }
    }

    let mut conn = open_relay_conn(&host, port, is_tls)?;
    let (status, resp_hdrs, resp_body, keep) = perform_http_raw_once(&mut conn, req.as_bytes(), body_bytes)?;
    if keep {
        if let Ok(mut map) = relay_conn_pool().lock() {
            let list = map.entry(pool_key).or_default();
            if list.len() < 4 {
                list.push(conn);
            }
        }
    }
    Ok((status, resp_hdrs, resp_body))
}

/// Persistent HTTP/1.1 Keep-Alive JSON client returning `(status_code, raw_response_headers, json_body)`.
pub fn http_json_request_with_headers(
    method: &str,
    url: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&serde_json::Value>,
) -> Result<(u16, String, serde_json::Value), String> {
    let body_bytes = match body {
        Some(v) => serde_json::to_vec(v).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    let mut hdrs: Vec<(&str, &str)> = Vec::with_capacity(extra_headers.len() + 2);
    hdrs.push(("Accept", "application/json"));
    hdrs.push(("Content-Type", "application/json"));
    hdrs.extend_from_slice(extra_headers);
    let (status_code, resp_hdrs, resp_body) = http_request_raw(
        method,
        url,
        &hdrs,
        if body_bytes.is_empty() { None } else { Some(&body_bytes) },
    )?;
    let json = serde_json::from_slice::<serde_json::Value>(&resp_body)
        .unwrap_or_else(|_| serde_json::json!({ "ok": false, "error": format!("HTTP {}", status_code) }));
    Ok((status_code, resp_hdrs, json))
}

/// Persistent HTTP/1.1 Keep-Alive JSON client using cached pure-Rust `rustls` (`ring`)
/// + `webpki-roots` so RSA/ECDSA cloud certs verify cleanly across Windows, macOS, Linux,
///   and Android with zero OpenSSL dependency and zero repeated TCP+TLS handshakes.
pub fn http_json_request(
    method: &str,
    url: &str,
    secret: Option<&str>,
    body: Option<&serde_json::Value>,
) -> Result<(u16, serde_json::Value), String> {
    let hdrs: Vec<(&str, &str)> = secret
        .map(|s| vec![("X-Relay-Secret", s)])
        .unwrap_or_default();
    let (status, _resp_hdrs, json) = http_json_request_with_headers(method, url, &hdrs, body)?;
    Ok((status, json))
}

pub fn relay_register_room(
    relay_url: &str,
    phrase: &str,
    host_pub_hex: &str,
    device_name: &str,
    os_label: &str,
) -> Result<String, String> {
    let url = format!("{}/relay/room", relay_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "phrase": phrase,
        "hostPubKeyHex": host_pub_hex,
        "deviceName": device_name,
        "osLabel": os_label,
    });
    let (code, json) = http_json_request("POST", &url, None, Some(&body))?;
    if code >= 400 || json["ok"].as_bool() != Some(true) {
        return Err(json["error"].as_str().unwrap_or("Relay rejected room").to_string());
    }
    json["hostSecret"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "Relay did not return hostSecret".to_string())
}

pub fn relay_fetch_pending(
    relay_url: &str,
    phrase: &str,
    host_secret: &str,
) -> Result<Vec<RelayJoinRequest>, String> {
    let url = format!("{}/relay/room/{}/pending", relay_url.trim_end_matches('/'), phrase);
    let (code, json) = http_json_request("GET", &url, Some(host_secret), None)?;
    if code >= 400 || json["ok"].as_bool() != Some(true) {
        return Err(json["error"].as_str().unwrap_or("Relay pending error").to_string());
    }
    let arr = json["pending"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for item in arr {
        if let Ok(req) = serde_json::from_value::<RelayJoinRequest>(item) {
            out.push(req);
        }
    }
    Ok(out)
}

pub fn relay_approve_request(
    relay_url: &str,
    phrase: &str,
    host_secret: &str,
    req_id: &str,
    accept: bool,
) -> Result<Option<String>, String> {
    let url = format!("{}/relay/room/{}/approve", relay_url.trim_end_matches('/'), phrase);
    let body = serde_json::json!({
        "reqId": req_id,
        "accept": accept,
    });
    let (code, json) = http_json_request("POST", &url, Some(host_secret), Some(&body))?;
    if code >= 400 || json["ok"].as_bool() != Some(true) {
        return Err(json["error"].as_str().unwrap_or("Relay approve error").to_string());
    }
    Ok(json["guestPubKeyHex"].as_str().map(|s| s.to_string()))
}

pub fn relay_poll_frames(
    relay_url: &str,
    phrase: &str,
    session_id: &str,
    since: u64,
) -> Result<Vec<RelayEncryptedFrame>, String> {
    let url = format!(
        "{}/relay/room/{}/poll?sessionId={}&from=guest&since={}",
        relay_url.trim_end_matches('/'),
        phrase,
        session_id,
        since
    );
    let mut last_err = String::new();
    for attempt in 0..3 {
        let (code, json) = http_json_request("GET", &url, None, None)?;
        if code == 429 && attempt < 2 {
            thread::sleep(Duration::from_millis(1500));
            last_err = json["error"].as_str().unwrap_or("Relay busy").to_string();
            continue;
        }
        if code >= 400 || json["ok"].as_bool() != Some(true) {
            return Err(json["error"].as_str().unwrap_or("Relay poll error").to_string());
        }
        let arr = json["frames"].as_array().cloned().unwrap_or_default();
        let mut out = Vec::new();
        for item in arr {
            if let Ok(fr) = serde_json::from_value::<RelayEncryptedFrame>(item) {
                out.push(fr);
            }
        }
        return Ok(out);
    }
    Err(if last_err.is_empty() { "Relay poll error".to_string() } else { last_err })
}

pub fn relay_ping_nearby(
    relay_url: &str,
    phrase: &str,
    host_secret: &str,
    device_name: &str,
    os_label: &str,
) -> Result<(), String> {
    let url = format!("{}/relay/nearby/ping", relay_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "phrase": phrase,
        "deviceName": device_name,
        "osLabel": os_label,
    });
    let (code, json) = http_json_request("POST", &url, Some(host_secret), Some(&body))?;
    if code >= 400 || json["ok"].as_bool() != Some(true) {
        return Err(json["error"].as_str().unwrap_or("Nearby ping failed").to_string());
    }
    Ok(())
}

pub fn relay_delete_nearby(
    relay_url: &str,
    phrase: &str,
    host_secret: &str,
) -> Result<(), String> {
    let url = format!("{}/relay/nearby/ping", relay_url.trim_end_matches('/'));
    let body = serde_json::json!({ "phrase": phrase });
    let (code, json) = http_json_request("DELETE", &url, Some(host_secret), Some(&body))?;
    if code >= 400 || json["ok"].as_bool() != Some(true) {
        return Err(json["error"].as_str().unwrap_or("Nearby delete failed").to_string());
    }
    Ok(())
}

pub fn relay_send_frame(
    relay_url: &str,
    phrase: &str,
    session_id: &str,
    payload_b64: &str,
) -> Result<u64, String> {
    let url = format!("{}/relay/room/{}/send", relay_url.trim_end_matches('/'), phrase);
    let body = serde_json::json!({
        "sessionId": session_id,
        "fromRole": "host",
        "payloadB64": payload_b64,
    });
    let mut last_err = String::new();
    for attempt in 0..3 {
        let (code, json) = http_json_request("POST", &url, None, Some(&body))?;
        if code == 429 && attempt < 2 {
            thread::sleep(Duration::from_millis(1500));
            last_err = json["error"].as_str().unwrap_or("Relay busy").to_string();
            continue;
        }
        if code >= 400 || json["ok"].as_bool() != Some(true) {
            return Err(json["error"].as_str().unwrap_or("Relay send error").to_string());
        }
        return Ok(json["seq"].as_u64().unwrap_or(0));
    }
    Err(if last_err.is_empty() { "Relay send error".to_string() } else { last_err })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    use blueink_core::{open_frame, parse_public_key_hex, seal_frame};
    use std::io::{Read, Write};

    fn http_req(port: u16, method: &str, path: &str, body: Option<&str>, secret: Option<&str>) -> serde_json::Value {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let b = body.unwrap_or("");
        let sec_hdr = secret
            .map(|h| format!("X-Relay-Secret: {}\r\n", h))
            .unwrap_or_default();
        let req = format!(
            "{} {} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
            method,
            path,
            sec_hdr,
            b.len(),
            b
        );
        s.write_all(req.as_bytes()).unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        let sp = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        serde_json::from_slice(&out[sp..]).unwrap()
    }

    #[test]
    fn blind_relay_forwards_only_e2ee_ciphertext_after_host_approval() {
        let port = spawn_relay_server_for_tests();
        let host = RelayKeypair::generate();
        let guest = RelayKeypair::generate();
        let phrase = "imonline-mango";

        let create = http_req(
            port,
            "POST",
            "/relay/room",
            Some(&serde_json::json!({
                "phrase": phrase,
                "hostPubKeyHex": host.public_hex(),
                "deviceName": "Anas-Laptop",
                "osLabel": "windows"
            }).to_string()),
            None,
        );
        assert_eq!(create["ok"], true);
        let host_secret = create["hostSecret"].as_str().unwrap().to_string();

        let join = http_req(
            port,
            "POST",
            &format!("/relay/room/{}/join", phrase),
            Some(&serde_json::json!({
                "guestPubKeyHex": guest.public_hex(),
                "deviceName": "iPhone",
                "osLabel": "mobile"
            }).to_string()),
            None,
        );
        assert_eq!(join["ok"], true);
        let req_id = join["reqId"].as_str().unwrap().to_string();

        // Approve explicitly like AirDrop/LocalSend consent
        let pending = http_req(port, "GET", &format!("/relay/room/{}/pending", phrase), None, Some(&host_secret));
        assert_eq!(pending["pending"].as_array().unwrap().len(), 1);

        let approved = http_req(
            port,
            "POST",
            &format!("/relay/room/{}/approve", phrase),
            Some(&serde_json::json!({ "reqId": req_id, "accept": true }).to_string()),
            Some(&host_secret),
        );
        assert_eq!(approved["status"], "approved");

        let host_key = host.derive_session_key(&guest.public_bytes(), phrase);
        let guest_pub_from_host = parse_public_key_hex(approved["guestPubKeyHex"].as_str().unwrap()).unwrap();
        let host_key2 = host.derive_session_key(&guest_pub_from_host, phrase);
        let guest_key = guest.derive_session_key(&host.public_bytes(), phrase);
        assert_eq!(host_key, host_key2);
        assert_eq!(host_key, guest_key);

        let secret_msg = b"TOP-SECRET-FILE-PAYLOAD.pdf";
        let frame = seal_frame(&guest_key, secret_msg).unwrap();
        let b64 = B64.encode(&frame);
        let send = http_req(
            port,
            "POST",
            &format!("/relay/room/{}/send", phrase),
            Some(&serde_json::json!({
                "sessionId": req_id,
                "fromRole": "guest",
                "payloadB64": b64
            }).to_string()),
            None,
        );
        assert_eq!(send["ok"], true);

        let polled = http_req(
            port,
            "GET",
            &format!("/relay/room/{}/poll?sessionId={}&from=guest&since=0", phrase, req_id),
            None,
            None,
        );
        let got_b64 = polled["frames"][0]["payload_b64"].as_str().unwrap();
        assert!(!got_b64.contains("TOP-SECRET"));
        let decoded = B64.decode(got_b64).unwrap();
        let plain = open_frame(&host_key, &decoded).unwrap();
        assert_eq!(plain, secret_msg);
    }

    #[test]
    fn self_hosted_relay_hold_enforces_exact_size_burn_and_revoke() {
        let tmp = std::env::temp_dir().join(format!("blueink_relay_hold_test_{}", unix_now()));
        let _ = std::fs::remove_dir_all(&tmp);
        let port = spawn_relay_server_with_hold_for_tests(Some(tmp.clone()), 5);

        let cr = http_req(
            port,
            "POST",
            "/relay/hold/create",
            Some(&serde_json::json!({
                "mode": "handsoff",
                "burnAfterRead": true,
                "senderDeviceName": "Self-Hosted PC",
                "encryptedManifestB64": "bWFuaWZlc3Q=",
                "blobs": [{ "blobId": "b1", "encryptedSizeBytes": 12 }]
            }).to_string()),
            None,
        );
        assert_eq!(cr["ok"], true);
        let code = cr["code"].as_str().unwrap().to_string();
        let tok = cr["deleteToken"].as_str().unwrap().to_string();

        // Upload 12 encrypted bytes
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "PUT /relay/hold/{}/blob/b1?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 12\r\nConnection: close\r\n\r\n0123456789ab",
            code, tok
        );
        s.write_all(req.as_bytes()).unwrap();
        let mut up_out = Vec::new();
        s.read_to_end(&mut up_out).unwrap();
        assert!(String::from_utf8_lossy(&up_out).starts_with("HTTP/1.1 200"));

        let comp = http_req(
            port,
            "POST",
            &format!("/relay/hold/{}/complete", code),
            Some("{}"),
            None,
        );
        // Missing header rejected
        assert_eq!(comp["ok"], false);

        let mut s2 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let creq = format!(
            "POST /relay/hold/{}/complete HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Delete-Token: {}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
            code, tok
        );
        s2.write_all(creq.as_bytes()).unwrap();
        let mut cout = Vec::new();
        s2.read_to_end(&mut cout).unwrap();
        assert!(String::from_utf8_lossy(&cout).starts_with("HTTP/1.1 200"));

        let claim1 = http_req(port, "POST", &format!("/relay/hold/{}/claim", code), Some("{}"), None);
        assert_eq!(claim1["ok"], true);
        assert_eq!(claim1["finalDownload"], true);

        let claim2 = http_req(port, "POST", &format!("/relay/hold/{}/claim", code), Some("{}"), None);
        assert_eq!(claim2["ok"], false);

        let ack = http_req(port, "POST", &format!("/relay/hold/{}/ack", code), Some("{}"), None);
        assert_eq!(ack["deleted"], true);
        assert!(!tmp.join(&code).exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
