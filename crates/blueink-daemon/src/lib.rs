pub mod crypto_store;
pub mod discovery;
pub mod mdns;
pub mod network;
pub mod relay;
pub mod stream_io;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use blueink_core::chunker::DEFAULT_CHUNK_SIZE;
use blueink_core::{
    open_frame, parse_public_key_hex, random_anywhere_phrase, random_local_phrase,
    sanitize_anywhere_phrase, sanitize_local_phrase, seal_frame, shuffle_anywhere_phrase,
    shuffle_local_phrase, CacheEntry, DeviceIdentity, FileManifest, GhostDriveMount, LinkCandidate,
    PredictiveCacheManager, SmartSwitchRouter, TransportTier, WorkspaceCrdt,
};
use discovery::{
    prune_expired_peers, spawn_lan_discovery, DiscoveredPeer, DiscoveryConfig,
    DiscoveryDynamicState,
};
use mdns::MdnsHandle;
use network::{
    bind_http_listener, check_windows_firewall, current_os_label, format_origin,
    list_network_adapters, pick_best_lan_ip, request_windows_firewall_allow, FirewallStatus,
};
use qrcode::{render::svg, QrCode};
use rand_core::{OsRng, RngCore};
use relay::{
    relay_approve_request, relay_fetch_pending, relay_poll_frames, relay_register_room,
    relay_send_frame, AnywhereSession, AnywhereState,
};
use rust_embed::Embed;
use rustls::{ServerConnection, StreamOwned};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use stream_io::{
    read_http_head, stream_body_to_file, stream_file_response, write_http_bytes, HttpHead,
};
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

#[derive(Embed)]
#[folder = "../../apps/web/dist"]
struct WebAssets;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const PIN_MAX_FAILURES: u32 = 5;
const PIN_LOCKOUT_SECS: u64 = 60;
const SOCKET_TIMEOUT_SECS: u64 = 45;
const DEFAULT_MAX_UPLOAD_MB: u64 = 4096; // 4 GiB streaming limit
const DEFAULT_DISCOVERY_PORT: u16 = 4311;
const DEFAULT_RELAY_URL: &str = "https://api.redlineseal.com";
const MAX_MANIFEST_BYTES: u64 = 256 * 1024 * 1024;
const ANYWHERE_CHUNK_BYTES: usize = 128 * 1024; // 128 KiB keeps base64 safely under 256 KB DynamoDB cap

fn default_lan_source() -> String {
    "lan".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedSpace {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub permission: String, // "view_only" | "read_download" | "drop_two_way"
    pub created_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScopedShareLink {
    pub code: String,
    pub space_id: String,
    pub rel_path: String,
    pub permission: String, // "view_only" | "read_download" | "drop_two_way"
    pub pin_hash: Option<String>,
    pub expires_unix: Option<u64>,
    pub created_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingConsentRequest {
    pub req_id: String,
    pub peer_ip: String,
    pub device_name: String,
    pub os_label: String,
    pub mode: String, // "pair" | "transfer" | "anywhere"
    pub summary: String,
    pub total_bytes: u64,
    pub file_count: usize,
    pub status: String, // "pending" | "accepted" | "declined"
    pub issued_session_token: Option<String>,
    #[serde(default = "default_lan_source")]
    pub source: String, // "lan" | "relay"
    #[serde(default)]
    pub guest_pub_hex: Option<String>,
    pub created_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedState {
    identity_secret_hex: String,
    session_hashes: HashSet<String>,
    shared_dir: String,
    clipboard: String,
    #[serde(default)]
    local_phrase: String,
    #[serde(default)]
    anywhere_phrase: String,
    #[serde(default)]
    relay_url: String,
    #[serde(default)]
    selected_adapter_ip: Option<String>,
    #[serde(default)]
    spaces: Vec<SharedSpace>,
    #[serde(default)]
    share_links: Vec<ScopedShareLink>,
}

pub struct DaemonState {
    pub identity: DeviceIdentity,
    pub crdt: WorkspaceCrdt,
    pub mount: GhostDriveMount,
    pub cache_mgr: PredictiveCacheManager,
    pub router: SmartSwitchRouter,
    pub peers: Arc<Mutex<HashMap<String, DiscoveredPeer>>>,
    pub discovery_dyn: Arc<Mutex<DiscoveryDynamicState>>,
    pub mdns: Option<MdnsHandle>,
    pub state_file: Option<PathBuf>,
    pub master_key: Option<[u8; 32]>,
    pub lan_ip: String,
    pub selected_adapter_ip: Option<String>,
    pub local_phrase: String,
    pub port: u16,
    pub is_default_http_port: bool,
    pub tls_enabled: bool,
    pub tls_fingerprint: Option<String>,
    pub sharing_paused: bool,
    pub max_upload_bytes: u64,
    pub pair_pin: String,
    pub pair_token: String,
    pub session_hashes: HashSet<String>,
    pub scoped_sessions: HashMap<String, String>, // hash(token) -> share_link.code
    pub failed_pin_attempts: HashMap<String, (u32, u64)>,
    pub spaces: Vec<SharedSpace>,
    pub share_links: Vec<ScopedShareLink>,
    pub pending_requests: Vec<PendingConsentRequest>,
    pub anywhere: AnywhereState,
    pub cached_firewall: FirewallStatus,
    pub clipboard: String,
    pub timeline: Vec<String>,
}

/// Handle returned by [`start_daemon`] so the native Tauri v2 desktop app can read
/// runtime endpoints, copy the active `.local` address, or pause sharing from the System Tray.
#[derive(Clone)]
pub struct DaemonHandle {
    pub state: Arc<Mutex<DaemonState>>,
    pub port: u16,
    pub local_api_base: String,
    pub tls_enabled: bool,
}

impl DaemonHandle {
    pub fn display_local_url(&self) -> String {
        let st = self.state.lock().unwrap();
        mdns_origin(&st)
    }

    pub fn set_sharing_paused(&self, paused: bool) {
        let mut st = self.state.lock().unwrap();
        st.sharing_paused = paused;
        if let Ok(mut d) = st.discovery_dyn.lock() {
            d.paused = paused;
        }
        st.timeline.insert(
            0,
            if paused {
                "Sharing paused from tray".into()
            } else {
                "Sharing resumed".into()
            },
        );
        st.timeline.truncate(20);
    }

    pub fn is_sharing_paused(&self) -> bool {
        self.state.lock().unwrap().sharing_paused
    }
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

fn random_short_code(len: usize) -> String {
    const ALPH: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let i = (OsRng.next_u32() as usize) % ALPH.len();
        out.push(ALPH[i] as char);
    }
    out
}

fn ct_eq(a: &str, b: &str) -> bool {
    blake3::hash(a.as_bytes()) == blake3::hash(b.as_bytes())
}

fn hash_session_token(raw_token: &str) -> String {
    blake3::hash(raw_token.as_bytes()).to_hex().to_string()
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

/// Validates and normalizes a nested relative path (used for full folder uploads).
/// Strictly rejects `..`, absolute paths, drive letters, and NUL bytes.
pub fn safe_relative_path(raw: &str) -> Option<PathBuf> {
    let decoded = url_decode(raw).replace('\\', "/");
    if decoded.contains('\0') {
        return None;
    }
    let mut out = PathBuf::new();
    for seg in decoded.split('/') {
        let s = seg.trim();
        if s.is_empty() || s == "." {
            continue;
        }
        if s == ".." || s.contains(':') {
            return None;
        }
        let cleaned: String = s
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ' | '(' | ')'))
            .collect();
        let trimmed = cleaned.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return None;
        }
        out.push(trimmed);
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

pub fn user_home_dir() -> PathBuf {
    env::var("USERPROFILE")
        .or_else(|_| env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

/// Safe default Shared Space folder — NEVER dumps raw `Documents` by default!
pub fn default_shared_dir() -> PathBuf {
    if let Ok(custom) = env::var("BLUEINK_DIR") {
        let p = PathBuf::from(custom);
        if p.is_dir() {
            return p;
        }
    }
    let dedicated = user_home_dir().join("BlueInk Shared");
    let _ = fs::create_dir_all(&dedicated);
    if dedicated.is_dir() {
        return dedicated;
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn default_state_dir() -> PathBuf {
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

pub fn tls_enabled_from_env(args: &[String]) -> bool {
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
        local_phrase: st.local_phrase.clone(),
        anywhere_phrase: st.anywhere.phrase.clone(),
        relay_url: st.anywhere.relay_url.clone(),
        selected_adapter_ip: st.selected_adapter_ip.clone(),
        spaces: st.spaces.clone(),
        share_links: st.share_links.clone(),
    };
    crypto_store::write_encrypted_state(path, &data, key);
}

fn load_persisted_state(enc_path: &Path, legacy_json_path: &Path, key: &[u8; 32]) -> Option<PersistedState> {
    if let Ok(blob) = fs::read(enc_path) {
        if let Ok(parsed) = crypto_store::open_json::<PersistedState>(&blob, key) {
            return Some(parsed);
        }
    }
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

fn resolve_jailed_write_target(root: &Path, rel: &str) -> Option<PathBuf> {
    let clean_rel = rel.trim().trim_start_matches(['/', '\\']).trim_end_matches(['/', '\\']);
    if clean_rel.is_empty() || clean_rel.contains("..") {
        return None;
    }
    let p = Path::new(clean_rel);
    if p.components().any(|c| matches!(c, Component::ParentDir | Component::Prefix(_))) {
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

fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("pdf") => "application/pdf",
        Some("mp4") | Some("m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("ogg") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("flac") => "audio/flac",
        Some("txt") | Some("log") | Some("csv") => "text/plain; charset=utf-8",
        Some("md") => "text/markdown; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") | Some("mjs") | Some("ts") | Some("tsx") | Some("jsx") => "text/plain; charset=utf-8",
        Some("rs") | Some("py") | Some("go") | Some("java") | Some("sql") | Some("toml") | Some("yaml") | Some("yml") => "text/plain; charset=utf-8",
        Some("zip") => "application/zip",
        Some("wasm") => "application/wasm",
        Some("webmanifest") => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

fn guess_asset_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("map") => "application/json; charset=utf-8",
        _ => guess_mime(path),
    }
}

fn is_thumb_supported(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif")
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
        let is_dir = meta.is_dir();
        let rel = path
            .strip_prefix(&canon_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let child_count = if is_dir {
            fs::read_dir(&path)
                .map(|r| r.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).count())
                .unwrap_or(0)
        } else {
            0
        };
        items.push(serde_json::json!({
            "name": name,
            "relativePath": rel,
            "isDir": is_dir,
            "sizeBytes": if is_dir { 0 } else { meta.len() },
            "childCount": child_count,
            "modifiedUnix": modified_unix,
            "ext": ext,
            "mimeType": if is_dir { "inode/directory" } else { guess_mime(&path) },
            "hasThumb": !is_dir && is_thumb_supported(&ext),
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
    items.into_iter().take(400).collect()
}

fn find_space<'a>(st: &'a DaemonState, space_id: Option<&str>) -> Option<&'a SharedSpace> {
    if let Some(id) = space_id {
        if !id.is_empty() {
            if let Some(sp) = st.spaces.iter().find(|s| s.id == id) {
                return Some(sp);
            }
        }
    }
    st.spaces.first()
}

fn space_root_for(st: &DaemonState, space_id: Option<&str>) -> (PathBuf, String, String) {
    if let Some(sp) = find_space(st, space_id) {
        (PathBuf::from(&sp.root_path), sp.permission.clone(), sp.id.clone())
    } else {
        (st.mount.root_dir.clone(), "drop_two_way".into(), "default".into())
    }
}

fn build_initial_state_with_store(
    port: u16,
    is_default_http_port: bool,
    fallback_root_dir: PathBuf,
    state_dir: Option<PathBuf>,
    tls_enabled: bool,
    tls_fingerprint: Option<String>,
) -> DaemonState {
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
    let (
        identity,
        session_hashes,
        root_dir,
        initial_clip,
        local_phrase,
        anywhere_phrase,
        relay_url,
        selected_adapter_ip,
        mut spaces,
        share_links,
        restored,
    ) = match loaded {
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
            let lp = if p.local_phrase.is_empty() {
                random_local_phrase()
            } else {
                sanitize_local_phrase(&p.local_phrase)
            };
            let ap = if p.anywhere_phrase.is_empty() {
                random_anywhere_phrase()
            } else {
                sanitize_anywhere_phrase(&p.anywhere_phrase)
            };
            let ru = if p.relay_url.is_empty() {
                DEFAULT_RELAY_URL.to_string()
            } else {
                p.relay_url
            };
            (
                id,
                p.session_hashes,
                dir,
                p.clipboard,
                lp,
                ap,
                ru,
                p.selected_adapter_ip,
                p.spaces,
                p.share_links,
                true,
            )
        }
        None => {
            let lp = env::var("BLUEINK_PHRASE")
                .ok()
                .map(|s| sanitize_local_phrase(&s))
                .unwrap_or_else(random_local_phrase);
            (
                DeviceIdentity::generate(&host_name),
                HashSet::new(),
                fallback_root_dir,
                String::new(),
                lp,
                random_anywhere_phrase(),
                env::var("BLUEINK_RELAY_URL").unwrap_or_else(|_| DEFAULT_RELAY_URL.to_string()),
                None,
                Vec::new(),
                Vec::new(),
                false,
            )
        }
    };

    // Ensure at least ONE safe Named Shared Space exists (never expose raw Documents automatically!)
    spaces.retain(|s| Path::new(&s.root_path).is_dir());
    if spaces.is_empty() {
        let _ = fs::create_dir_all(&root_dir);
        let default_name = root_dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("BlueInk Shared")
            .to_string();
        spaces.push(SharedSpace {
            id: "space_main".into(),
            name: default_name,
            root_path: root_dir.to_string_lossy().to_string(),
            permission: "drop_two_way".into(),
            created_unix: unix_now(),
        });
    }

    let lan_ip = pick_best_lan_ip(selected_adapter_ip.as_deref());
    let final_clip = if initial_clip.is_empty() {
        format_origin(scheme, &format!("{}.local", local_phrase), port)
    } else {
        initial_clip
    };

    let pair_pin = env::var("BLUEINK_PIN")
        .ok()
        .filter(|s| s.len() == 6 && s.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_else(random_6_digit_pin);
    let pair_token = random_hex(16);

    let now = unix_now();
    let mut crdt = WorkspaceCrdt::new();
    crdt.set("clipboard", &final_clip, now * 1000, &host_name);

    let mount = GhostDriveMount::new(
        format!("BlueInk — {}", host_name),
        PathBuf::from(&spaces[0].root_path),
        format!("{}://127.0.0.1:{}/dav/", scheme, port),
    );

    let lan_url = format_origin(scheme, &lan_ip, port);
    let router = SmartSwitchRouter::new(vec![
        LinkCandidate {
            tier: TransportTier::LocalLanQuic,
            endpoint: lan_url.clone(),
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

    let cache_mgr = PredictiveCacheManager::new(10 * 1024 * 1024 * 1024);
    let start_msg = if restored {
        format!(
            "BlueInk v{} ready as {}.local ({} space(s))",
            APP_VERSION,
            local_phrase,
            spaces.len()
        )
    } else {
        format!(
            "BlueInk v{} ready as {}.local ({})",
            APP_VERSION, local_phrase, lan_url
        )
    };

    let discovery_dyn = Arc::new(Mutex::new(DiscoveryDynamicState {
        lan_url,
        local_phrase: local_phrase.clone(),
        paused: false,
    }));

    let cached_firewall = check_windows_firewall(port);
    let st = DaemonState {
        identity,
        crdt,
        mount,
        cache_mgr,
        router,
        peers: Arc::new(Mutex::new(HashMap::new())),
        discovery_dyn,
        mdns: None,
        state_file,
        master_key,
        lan_ip,
        selected_adapter_ip,
        local_phrase,
        port,
        is_default_http_port,
        tls_enabled,
        tls_fingerprint,
        sharing_paused: false,
        max_upload_bytes: max_upload_bytes_from_env(),
        pair_pin,
        pair_token,
        session_hashes,
        scoped_sessions: HashMap::new(),
        failed_pin_attempts: HashMap::new(),
        spaces,
        share_links,
        pending_requests: Vec::new(),
        anywhere: AnywhereState::new(anywhere_phrase, relay_url),
        cached_firewall,
        clipboard: final_clip,
        timeline: vec![start_msg],
    };
    persist_state(&st);
    st
}

fn lan_origin(st: &DaemonState) -> String {
    let scheme = if st.tls_enabled { "https" } else { "http" };
    format_origin(scheme, &st.lan_ip, st.port)
}

fn mdns_origin(st: &DaemonState) -> String {
    let scheme = if st.tls_enabled { "https" } else { "http" };
    format_origin(scheme, &format!("{}.local", st.local_phrase), st.port)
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

fn extract_cookie(cookie_hdr: &str, name: &str) -> Option<String> {
    let prefix = format!("{}=", name);
    for part in cookie_hdr.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix(&prefix) {
            return Some(val.to_string());
        }
    }
    None
}

fn is_authorized(is_local: bool, cookie_hdr: &str, st: &DaemonState) -> bool {
    if is_local {
        return true;
    }
    extract_cookie(cookie_hdr, "blueink_session")
        .map(|tok| st.session_hashes.contains(&hash_session_token(&tok)))
        .unwrap_or(false)
}

fn resolve_scoped_link<'a>(cookie_hdr: &str, st: &'a DaemonState) -> Option<&'a ScopedShareLink> {
    let tok = extract_cookie(cookie_hdr, "blueink_share")?;
    let h = hash_session_token(&tok);
    let code = st.scoped_sessions.get(&h)?;
    let now = unix_now();
    st.share_links
        .iter()
        .find(|l| l.code == *code && l.expires_unix.map(|e| e > now).unwrap_or(true))
}

fn cors_headers_for(head: &HttpHead) -> String {
    let Some(origin) = head.header("origin") else {
        return String::new();
    };
    let ok = origin == "tauri://localhost"
        || origin == "http://tauri.localhost"
        || origin == "https://tauri.localhost"
        || origin.starts_with("http://localhost:")
        || origin.starts_with("http://127.0.0.1:");
    if !ok {
        return String::new();
    }
    format!(
        "Access-Control-Allow-Origin: {}\r\nAccess-Control-Allow-Credentials: true\r\nAccess-Control-Allow-Methods: GET, POST, PATCH, PUT, DELETE, HEAD, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Range, X-Requested-With\r\nVary: Origin\r\n",
        origin
    )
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

fn write_json<W: Write>(stream: &mut W, status: &str, v: &serde_json::Value, extra_hdr: &str) {
    let bytes = serde_json::to_vec(v).unwrap_or_else(|_| b"{}".to_vec());
    write_http_bytes(stream, status, "application/json; charset=utf-8", &bytes, extra_hdr);
}

fn serve_embedded_asset<W: Write>(stream: &mut W, path_only: &str, extra_hdr: &str) -> bool {
    let clean = path_only.trim_start_matches('/');
    let candidates: Vec<String> = if clean.is_empty() || clean == "guest" || clean.starts_with("s/") {
        vec!["index.html".into()]
    } else {
        vec![clean.into(), "index.html".into()]
    };
    for cand in candidates {
        // Only serve SPA fallback for extensionless routes
        if cand == "index.html" && clean.contains('.') && clean != "index.html" {
            return false;
        }
        if let Some(file) = WebAssets::get(&cand) {
            let mime = guess_asset_mime(Path::new(&cand));
            let cache_hdr = if cand.starts_with("assets/") {
                format!("Cache-Control: public, max-age=31536000, immutable\r\n{}", extra_hdr)
            } else {
                format!("Cache-Control: no-cache\r\n{}", extra_hdr)
            };
            write_http_bytes(stream, "200 OK", mime, &file.data, &cache_hdr);
            return true;
        }
    }
    false
}

fn collect_zip_dir(
    zip_w: &mut zip::ZipWriter<&mut Cursor<Vec<u8>>>,
    root: &Path,
    current: &Path,
    opts: SimpleFileOptions,
    bytes_cap: u64,
    running: &mut u64,
) -> Result<(), String> {
    let entries = fs::read_dir(current).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let rel = p
            .strip_prefix(root)
            .unwrap_or(&p)
            .to_string_lossy()
            .replace('\\', "/");
        if p.is_dir() {
            let _ = zip_w.add_directory(format!("{}/", rel), opts);
            collect_zip_dir(zip_w, root, &p, opts, bytes_cap, running)?;
        } else if p.is_file() {
            let sz = p.metadata().map(|m| m.len()).unwrap_or(0);
            if *running + sz > bytes_cap {
                return Err("Folder exceeds streaming ZIP cap (512 MiB)".into());
            }
            zip_w.start_file(&rel, opts).map_err(|e| e.to_string())?;
            let mut f = File::open(&p).map_err(|e| e.to_string())?;
            std::io::copy(&mut f, zip_w).map_err(|e| e.to_string())?;
            *running += sz;
        }
    }
    Ok(())
}

fn handle_client<S: Read + Write>(
    mut stream: S,
    peer: Option<SocketAddr>,
    state: Arc<Mutex<DaemonState>>,
) {
    let Some(head) = read_http_head(&mut stream) else {
        return;
    };
    let cors = cors_headers_for(&head);
    let peer_ip = peer
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|| "unknown".into());
    let is_local = peer.map(|a| a.ip().is_loopback()).unwrap_or(false)
        && env::var("BLUEINK_SIMULATE_REMOTE").is_err();
    let cookie_hdr = head.header("cookie").unwrap_or("").to_string();
    let range_hdr = head.header("range").map(|s| s.to_string());
    let path_only = head.full_path.split('?').next().unwrap_or("/");

    if head.method == "OPTIONS" {
        let hdr = format!(
            "DAV: 1\r\nAllow: OPTIONS, GET, HEAD, POST, PATCH, PUT, DELETE, MKCOL, PROPFIND\r\n{}",
            cors
        );
        write_http_bytes(&mut stream, "204 No Content", "text/plain", b"", &hdr);
        return;
    }

    // One-tap QR auto-pair link on `/`
    if head.method == "GET" && path_only == "/" {
        if let Some(tok) = query_param(&head.full_path, "pair") {
            let mut st = state.lock().unwrap();
            if ct_eq(&tok, &st.pair_token) {
                let sid = random_hex(24);
                st.session_hashes.insert(hash_session_token(&sid));
                st.failed_pin_attempts.remove(&peer_ip);
                st.timeline.insert(0, "New phone/device paired via QR scan".into());
                st.timeline.truncate(20);
                persist_state(&st);
                let secure = if st.tls_enabled { "; Secure" } else { "" };
                let hdr = format!(
                    "Set-Cookie: blueink_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000{}\r\nLocation: /\r\n{}",
                    sid, secure, cors
                );
                write_http_bytes(&mut stream, "302 Found", "text/plain", b"Paired", &hdr);
                return;
            }
        }
    }

    // Public zero-install health/identity probe (used by "Connect by Word")
    if head.method == "GET" && path_only == "/api/hello" {
        let st = state.lock().unwrap();
        let resp = serde_json::json!({
            "ok": true,
            "product": "BlueInk",
            "version": APP_VERSION,
            "deviceName": st.identity.device_name,
            "localPhrase": st.local_phrase,
            "osLabel": current_os_label(),
            "fingerprint": st.identity.fingerprint(),
            "lanUrl": lan_origin(&st),
            "mdnsUrl": mdns_origin(&st),
            "port": st.port,
            "sharingPaused": st.sharing_paused,
        });
        write_json(&mut stream, "200 OK", &resp, &cors);
        return;
    }

    // Public Scoped Share Link metadata & PIN unlock (`/s/:code`)
    if let Some(rest) = path_only.strip_prefix("/api/share/") {
        if let Some((code, action)) = rest.split_once('/') {
            let now = unix_now();
            if head.method == "GET" && action == "meta" {
                let st = state.lock().unwrap();
                let Some(link) = st
                    .share_links
                    .iter()
                    .find(|l| l.code == code && l.expires_unix.map(|e| e > now).unwrap_or(true))
                else {
                    write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "This share link has expired or been revoked." }), &cors);
                    return;
                };
                let space_name = st
                    .spaces
                    .iter()
                    .find(|s| s.id == link.space_id)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "Shared Item".into());
                let resp = serde_json::json!({
                    "ok": true,
                    "code": link.code,
                    "spaceName": space_name,
                    "relPath": link.rel_path,
                    "permission": link.permission,
                    "requiresPin": link.pin_hash.is_some(),
                    "expiresUnix": link.expires_unix,
                    "deviceName": st.identity.device_name,
                });
                write_json(&mut stream, "200 OK", &resp, &cors);
                return;
            }
            if head.method == "POST" && action == "unlock" {
                let body = read_small_body(&mut stream, &head, 4096);
                let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                let pin = v["pin"].as_str().unwrap_or("").trim();
                let mut st = state.lock().unwrap();
                let Some(link) = st
                    .share_links
                    .iter()
                    .find(|l| l.code == code && l.expires_unix.map(|e| e > now).unwrap_or(true))
                    .cloned()
                else {
                    write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Share link not found or expired." }), &cors);
                    return;
                };
                if let Some(ref ph) = link.pin_hash {
                    if !ct_eq(&hash_session_token(pin), ph) {
                        write_json(&mut stream, "401 Unauthorized", &serde_json::json!({ "ok": false, "error": "Incorrect PIN for this share link." }), &cors);
                        return;
                    }
                }
                let tok = random_hex(24);
                st.scoped_sessions.insert(hash_session_token(&tok), link.code.clone());
                let secure = if st.tls_enabled { "; Secure" } else { "" };
                let hdr = format!(
                    "Set-Cookie: blueink_share={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=86400{}\r\n{}",
                    tok, secure, cors
                );
                write_json(
                    &mut stream,
                    "200 OK",
                    &serde_json::json!({ "ok": true, "spaceId": link.space_id, "relPath": link.rel_path, "permission": link.permission }),
                    &hdr,
                );
                return;
            }
        }
    }

    // Zero-QR Laptop <-> Laptop & Mobile <-> Laptop Peer Pairing Consent
    if head.method == "POST" && path_only == "/api/pair/request" {
        let body = read_small_body(&mut stream, &head, 16 * 1024);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let device_name = v["deviceName"].as_str().unwrap_or("Nearby Device").trim().to_string();
        let os_label = v["osLabel"].as_str().unwrap_or("desktop").to_string();
        let mode = if v["mode"].as_str() == Some("transfer") { "transfer" } else { "pair" };
        let summary = v["summary"].as_str().unwrap_or("Wants to connect and share files").to_string();
        let total_bytes = v["totalBytes"].as_u64().unwrap_or(0);
        let file_count = v["fileCount"].as_u64().unwrap_or(0) as usize;
        let req_id = random_hex(10);

        let mut st = state.lock().unwrap();
        let now = unix_now();
        st.pending_requests.retain(|r| now.saturating_sub(r.created_unix) <= 300);
        st.pending_requests.push(PendingConsentRequest {
            req_id: req_id.clone(),
            peer_ip,
            device_name: device_name.clone(),
            os_label,
            mode: mode.into(),
            summary,
            total_bytes,
            file_count,
            status: "pending".into(),
            issued_session_token: None,
            source: "lan".into(),
            guest_pub_hex: None,
            created_unix: now,
        });
        st.timeline.insert(0, format!("{} requested to {}", device_name, if mode == "transfer" { "send files" } else { "pair" }));
        st.timeline.truncate(20);
        write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "reqId": req_id, "status": "pending" }), &cors);
        return;
    }

    if head.method == "GET" && path_only.starts_with("/api/pair/poll/") {
        let req_id = path_only.trim_start_matches("/api/pair/poll/");
        let mut st = state.lock().unwrap();
        let Some(entry) = st.pending_requests.iter_mut().find(|r| r.req_id == req_id) else {
            write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "status": "expired" }), &cors);
            return;
        };
        let status = entry.status.clone();
        if status == "accepted" {
            if let Some(tok) = entry.issued_session_token.take() {
                let secure = if st.tls_enabled { "; Secure" } else { "" };
                let hdr = format!(
                    "Set-Cookie: blueink_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000{}\r\n{}",
                    tok, secure, cors
                );
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": "accepted" }), &hdr);
                return;
            }
        }
        write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": status }), &cors);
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
            if now < locked_until {
                let wait = locked_until - now;
                let hdr = format!("Retry-After: {}\r\n{}", wait, cors);
                write_json(
                    &mut stream,
                    "429 Too Many Requests",
                    &serde_json::json!({ "ok": false, "error": format!("Too many failed attempts. Try again in {}s.", wait), "retryAfterSecs": wait }),
                    &hdr,
                );
                return;
            }
        }

        if ct_eq(pin, &st.pair_pin) {
            let sid = random_hex(24);
            st.session_hashes.insert(hash_session_token(&sid));
            st.failed_pin_attempts.remove(&peer_ip);
            st.timeline.insert(0, "New device paired via 6-digit PIN".into());
            st.timeline.truncate(20);
            persist_state(&st);
            let secure = if st.tls_enabled { "; Secure" } else { "" };
            let hdr = format!(
                "Set-Cookie: blueink_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000{}\r\n{}",
                sid, secure, cors
            );
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &hdr);
        } else {
            let entry = st.failed_pin_attempts.entry(peer_ip).or_insert((0, 0));
            entry.0 += 1;
            if entry.0 >= PIN_MAX_FAILURES {
                entry.1 = now + PIN_LOCKOUT_SECS;
                let hdr = format!("Retry-After: {}\r\n{}", PIN_LOCKOUT_SECS, cors);
                write_json(
                    &mut stream,
                    "429 Too Many Requests",
                    &serde_json::json!({ "ok": false, "error": format!("Too many attempts. Locked for {}s.", PIN_LOCKOUT_SECS), "retryAfterSecs": PIN_LOCKOUT_SECS }),
                    &hdr,
                );
            } else {
                let remaining = PIN_MAX_FAILURES - entry.0;
                write_json(
                    &mut stream,
                    "401 Unauthorized",
                    &serde_json::json!({ "ok": false, "error": format!("Incorrect PIN ({} attempt(s) left).", remaining) }),
                    &cors,
                );
            }
        }
        return;
    }

    // Host-only QR Code SVG (supports ?mode=anywhere for cross-network relay connect)
    if head.method == "GET" && path_only == "/api/qr.svg" {
        let mode = query_param(&head.full_path, "mode").unwrap_or_default();
        let st = state.lock().unwrap();
        if !is_local {
            write_http_bytes(&mut stream, "403 Forbidden", "text/plain", b"QR code is only shown on the host PC", &cors);
            return;
        }
        let pair_url = if mode == "anywhere" {
            st.anywhere.connect_url()
        } else {
            format!("{}?pair={}", lan_origin(&st), st.pair_token)
        };
        let code = QrCode::new(pair_url.as_bytes()).unwrap();
        let svg_xml = code
            .render::<svg::Color>()
            .min_dimensions(200, 200)
            .dark_color(svg::Color("#0f172a"))
            .light_color(svg::Color("#ffffff"))
            .build();
        write_http_bytes(&mut stream, "200 OK", "image/svg+xml; charset=utf-8", svg_xml.as_bytes(), &cors);
        return;
    }

    // Serve embedded Vite React UI & static assets BEFORE auth gate so login/pairing/PWA always load!
    if head.method == "GET"
        && !path_only.starts_with("/api/")
        && !path_only.starts_with("/dav")
        && serve_embedded_asset(&mut stream, path_only, &cors)
    {
        return;
    }

    // Authorization check (host PC OR paired session OR valid scoped share link session)
    let scoped_link = {
        let st = state.lock().unwrap();
        resolve_scoped_link(&cookie_hdr, &st).cloned()
    };
    let full_auth = {
        let st = state.lock().unwrap();
        is_authorized(is_local, &cookie_hdr, &st)
    };

    if !full_auth && scoped_link.is_none() {
        let st = state.lock().unwrap();
        write_json(
            &mut stream,
            "401 Unauthorized",
            &serde_json::json!({
                "ok": false,
                "paired": false,
                "deviceName": st.identity.device_name,
                "localPhrase": st.local_phrase,
                "mdnsUrl": mdns_origin(&st),
                "lanUrl": lan_origin(&st),
                "error": "Pairing required. Scan the QR code, enter the 6-digit PIN, or request access."
            }),
            &cors,
        );
        return;
    }

    // Respect paused sharing for remote devices
    if !is_local && state.lock().unwrap().sharing_paused {
        write_json(
            &mut stream,
            "503 Service Unavailable",
            &serde_json::json!({ "ok": false, "error": "Sharing is currently paused by the host device." }),
            &cors,
        );
        return;
    }

    // Restrict scoped-link guests strictly to file browsing/downloading/uploading in their allowed link
    let scoped_only = !full_auth && scoped_link.is_some();

    match (head.method.as_str(), path_only) {
        ("POST", "/api/logout") => {
            let mut st = state.lock().unwrap();
            if let Some(tok) = extract_cookie(&cookie_hdr, "blueink_session") {
                st.session_hashes.remove(&hash_session_token(&tok));
                persist_state(&st);
            }
            if let Some(tok) = extract_cookie(&cookie_hdr, "blueink_share") {
                st.scoped_sessions.remove(&hash_session_token(&tok));
            }
            let clear = format!(
                "Set-Cookie: blueink_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0\r\nSet-Cookie: blueink_share=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0\r\n{}",
                cors
            );
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &clear);
        }
        ("POST", "/api/sessions/revoke") if is_local => {
            let mut st = state.lock().unwrap();
            let count = st.session_hashes.len() + st.scoped_sessions.len();
            st.session_hashes.clear();
            st.scoped_sessions.clear();
            st.pair_token = random_hex(16);
            st.failed_pin_attempts.clear();
            st.timeline.insert(0, format!("Revoked {} active session(s) & rotated QR code", count));
            st.timeline.truncate(20);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "revoked": count }), &cors);
        }
        ("POST", "/api/pin/rotate") if is_local => {
            let mut st = state.lock().unwrap();
            st.pair_pin = random_6_digit_pin();
            st.pair_token = random_hex(16);
            st.timeline.insert(0, "Rotated 6-digit pairing PIN & QR code".into());
            st.timeline.truncate(20);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "pairPin": st.pair_pin }), &cors);
        }
        ("GET", "/api/pair/pending") if is_local => {
            let mut st = state.lock().unwrap();
            let now = unix_now();
            st.pending_requests.retain(|r| now.saturating_sub(r.created_unix) <= 300);
            let pend: Vec<_> = st
                .pending_requests
                .iter()
                .filter(|r| r.status == "pending")
                .map(|r| {
                    serde_json::json!({
                        "reqId": r.req_id,
                        "deviceName": r.device_name,
                        "osLabel": r.os_label,
                        "mode": r.mode,
                        "summary": r.summary,
                        "totalBytes": r.total_bytes,
                        "fileCount": r.file_count,
                        "createdUnix": r.created_unix,
                    })
                })
                .collect();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "pending": pend }), &cors);
        }
        ("POST", "/api/pair/respond") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let req_id = v["reqId"].as_str().unwrap_or("").to_string();
            let accept = v["accept"].as_bool().unwrap_or(false);

            let relay_info = {
                let st = state.lock().unwrap();
                let Some(entry) = st.pending_requests.iter().find(|r| r.req_id == req_id) else {
                    write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Request not found" }), &cors);
                    return;
                };
                if entry.source == "relay" {
                    Some((
                        st.anywhere.relay_url.clone(),
                        st.anywhere.phrase.clone(),
                        st.anywhere.host_secret.clone().unwrap_or_default(),
                        entry.guest_pub_hex.clone(),
                        entry.device_name.clone(),
                        entry.os_label.clone(),
                    ))
                } else {
                    None
                }
            };

            if let Some((relay_url, phrase, host_secret, guest_pub_opt, dev_name, os_label)) = relay_info {
                if !host_secret.is_empty() {
                    if let Err(err) = relay_approve_request(&relay_url, &phrase, &host_secret, &req_id, accept) {
                        write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": err }), &cors);
                        return;
                    }
                }
                let mut st = state.lock().unwrap();
                if let Some(entry) = st.pending_requests.iter_mut().find(|r| r.req_id == req_id) {
                    entry.status = if accept { "accepted".into() } else { "declined".into() };
                }
                if accept {
                    if let Some(guest_hex) = guest_pub_opt {
                        if let Some(guest_pub) = parse_public_key_hex(&guest_hex) {
                            let key = st.anywhere.keypair.derive_session_key(&guest_pub, &phrase);
                            st.anywhere.active_sessions.insert(
                                req_id.clone(),
                                AnywhereSession {
                                    key,
                                    last_guest_seq: 0,
                                    device_name: dev_name.clone(),
                                    os_label,
                                },
                            );
                        }
                    }
                    st.timeline.insert(0, format!("Accepted Anywhere connection from {}", dev_name));
                } else {
                    st.timeline.insert(0, format!("Declined Anywhere connection from {}", dev_name));
                }
                st.timeline.truncate(20);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": if accept { "accepted" } else { "declined" } }), &cors);
                return;
            }

            let mut st = state.lock().unwrap();
            let Some(entry) = st.pending_requests.iter_mut().find(|r| r.req_id == req_id) else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Request not found" }), &cors);
                return;
            };
            let dev_name = entry.device_name.clone();
            if accept {
                let tok = random_hex(24);
                entry.status = "accepted".into();
                entry.issued_session_token = Some(tok.clone());
                st.session_hashes.insert(hash_session_token(&tok));
                st.timeline.insert(0, format!("Accepted connection from {}", dev_name));
                st.timeline.truncate(20);
                persist_state(&st);
            } else {
                entry.status = "declined".into();
                st.timeline.insert(0, format!("Declined connection from {}", dev_name));
                st.timeline.truncate(20);
            }
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": if accept { "accepted" } else { "declined" } }), &cors);
        }
        ("GET", "/api/network") => {
            let port = state.lock().unwrap().port;
            let firewall = check_windows_firewall(port);
            let adapters = list_network_adapters();
            let mut st = state.lock().unwrap();
            st.cached_firewall = firewall.clone();
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({
                    "ok": true,
                    "activeIp": st.lan_ip,
                    "port": st.port,
                    "isDefaultHttpPort": st.is_default_http_port,
                    "localPhrase": st.local_phrase,
                    "mdnsUrl": mdns_origin(&st),
                    "lanUrl": lan_origin(&st),
                    "adapters": adapters,
                    "firewall": firewall,
                }),
                &cors,
            );
        }
        ("POST", "/api/network/select") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let ip = v["ip"].as_str().unwrap_or("").trim().to_string();
            let mut st = state.lock().unwrap();
            let chosen = pick_best_lan_ip(if ip.is_empty() { None } else { Some(&ip) });
            st.lan_ip = chosen.clone();
            st.selected_adapter_ip = if ip.is_empty() { None } else { Some(chosen.clone()) };
            let new_lan_url = lan_origin(&st);
            if let Ok(mut d) = st.discovery_dyn.lock() {
                d.lan_url = new_lan_url.clone();
            }
            let phrase = st.local_phrase.clone();
            if let Some(ref mut mdns) = st.mdns {
                mdns.register(&phrase, &chosen);
            }
            st.timeline.insert(0, format!("Switched Wi-Fi adapter to {}", chosen));
            st.timeline.truncate(20);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "activeIp": chosen, "lanUrl": new_lan_url, "mdnsUrl": mdns_origin(&st) }), &cors);
        }
        ("POST", "/api/network/firewall") if is_local => {
            let port = state.lock().unwrap().port;
            match request_windows_firewall_allow(port) {
                Ok(msg) => {
                    let fw = check_windows_firewall(port);
                    state.lock().unwrap().cached_firewall = fw.clone();
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "message": msg, "firewall": fw }), &cors);
                }
                Err(err) => write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": err }), &cors),
            }
        }
        ("POST", "/api/phrase/shuffle") if is_local => {
            let mut st = state.lock().unwrap();
            let next = shuffle_local_phrase(&st.local_phrase);
            st.local_phrase = next.clone();
            if let Ok(mut d) = st.discovery_dyn.lock() {
                d.local_phrase = next.clone();
            }
            let ip = st.lan_ip.clone();
            if let Some(ref mut mdns) = st.mdns {
                mdns.register(&next, &ip);
            }
            st.timeline.insert(0, format!("Changed local name to {}.local", next));
            st.timeline.truncate(20);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "localPhrase": next, "mdnsUrl": mdns_origin(&st) }), &cors);
        }
        ("POST", "/api/phrase/set") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let next = sanitize_local_phrase(v["phrase"].as_str().unwrap_or(""));
            let mut st = state.lock().unwrap();
            st.local_phrase = next.clone();
            if let Ok(mut d) = st.discovery_dyn.lock() {
                d.local_phrase = next.clone();
            }
            let ip = st.lan_ip.clone();
            if let Some(ref mut mdns) = st.mdns {
                mdns.register(&next, &ip);
            }
            st.timeline.insert(0, format!("Renamed local address to {}.local", next));
            st.timeline.truncate(20);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "localPhrase": next, "mdnsUrl": mdns_origin(&st) }), &cors);
        }
        ("POST", "/api/connect/word") => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let raw_input = v["word"].as_str().unwrap_or("").trim().to_string();
            // Two-word codes containing '-' route straight to the E2E encrypted Anywhere relay web client
            if raw_input.contains('-') {
                let code = sanitize_anywhere_phrase(&raw_input);
                let url = format!("{}?code={}", relay::DEFAULT_GUEST_CONNECT_URL, code);
                write_json(
                    &mut stream,
                    "200 OK",
                    &serde_json::json!({
                        "ok": true,
                        "method": "anywhere",
                        "word": code,
                        "url": url,
                        "mdnsUrl": url,
                        "deviceName": code,
                    }),
                    &cors,
                );
                return;
            }
            let word = sanitize_local_phrase(&raw_input);
            let now = unix_now();
            let match_peer = {
                let st = state.lock().unwrap();
                let mut map = st.peers.lock().unwrap();
                prune_expired_peers(&mut map, now);
                map.values()
                    .find(|p| p.local_phrase.eq_ignore_ascii_case(&word))
                    .cloned()
            };
            if let Some(p) = match_peer {
                write_json(
                    &mut stream,
                    "200 OK",
                    &serde_json::json!({
                        "ok": true,
                        "method": "lan_discovery",
                        "word": word,
                        "url": p.lan_url,
                        "mdnsUrl": p.mdns_url,
                        "deviceName": p.device_name,
                        "osLabel": p.os_label,
                        "fingerprint": p.fingerprint,
                    }),
                    &cors,
                );
                return;
            }
            // Fallback: resolve `<word>.local` across port 80 and :4310
            let host = format!("{}.local", word);
            for port in [80u16, 4310u16] {
                if let Ok(mut addrs) = (host.as_str(), port).to_socket_addrs() {
                    if let Some(addr) = addrs.next() {
                        if TcpStream::connect_timeout(&addr, Duration::from_millis(900)).is_ok() {
                            let url = format_origin("http", &host, port);
                            write_json(
                                &mut stream,
                                "200 OK",
                                &serde_json::json!({
                                    "ok": true,
                                    "method": "mdns_probe",
                                    "word": word,
                                    "url": url,
                                    "mdnsUrl": url,
                                    "deviceName": host,
                                }),
                                &cors,
                            );
                            return;
                        }
                    }
                }
            }
            write_json(
                &mut stream,
                "404 Not Found",
                &serde_json::json!({
                    "ok": false,
                    "error": format!("No nearby device found answering to \"{}\". Check Wi-Fi or try Anywhere Mode.", word)
                }),
                &cors,
            );
        }
        ("GET", "/api/anywhere/status") if is_local => {
            let st = state.lock().unwrap();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "anywhere": st.anywhere.public_status() }), &cors);
        }
        ("POST", "/api/anywhere/toggle") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let (enable, relay_url, phrase, pub_hex, dev_name, os_lbl) = {
                let st = state.lock().unwrap();
                let en = v["enabled"].as_bool().unwrap_or(!st.anywhere.enabled);
                (
                    en,
                    st.anywhere.relay_url.clone(),
                    st.anywhere.phrase.clone(),
                    st.anywhere.keypair.public_hex(),
                    st.identity.device_name.clone(),
                    current_os_label().to_string(),
                )
            };
            if enable {
                let reg_res = relay_register_room(&relay_url, &phrase, &pub_hex, &dev_name, &os_lbl);
                let mut st = state.lock().unwrap();
                st.anywhere.enabled = true;
                st.anywhere.active_sessions.clear();
                match reg_res {
                    Ok(secret) => {
                        st.anywhere.host_secret = Some(secret);
                        st.anywhere.connected = true;
                        st.anywhere.last_error = None;
                        let msg = format!("Anywhere Mode live on relay ({})", st.anywhere.phrase);
                        st.timeline.insert(0, msg);
                    }
                    Err(err) => {
                        st.anywhere.host_secret = None;
                        st.anywhere.connected = false;
                        st.anywhere.last_error = Some(err.clone());
                        st.timeline.insert(0, format!("Anywhere Mode relay error: {}", err));
                    }
                }
                st.timeline.truncate(20);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "anywhere": st.anywhere.public_status() }), &cors);
            } else {
                let mut st = state.lock().unwrap();
                st.anywhere.enabled = false;
                st.anywhere.connected = false;
                st.anywhere.last_error = None;
                st.anywhere.host_secret = None;
                st.anywhere.active_sessions.clear();
                st.timeline.insert(0, "Anywhere Mode turned off (Local Wi-Fi only)".into());
                st.timeline.truncate(20);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "anywhere": st.anywhere.public_status() }), &cors);
            }
        }
        ("POST", "/api/anywhere/shuffle") if is_local => {
            let (is_enabled, relay_url, next_phrase, pub_hex, dev_name, os_lbl) = {
                let mut st = state.lock().unwrap();
                let next = shuffle_anywhere_phrase(&st.anywhere.phrase);
                st.anywhere.phrase = next.clone();
                st.anywhere.active_sessions.clear();
                persist_state(&st);
                (
                    st.anywhere.enabled,
                    st.anywhere.relay_url.clone(),
                    next,
                    st.anywhere.keypair.public_hex(),
                    st.identity.device_name.clone(),
                    current_os_label().to_string(),
                )
            };
            if is_enabled {
                let reg_res = relay_register_room(&relay_url, &next_phrase, &pub_hex, &dev_name, &os_lbl);
                let mut st = state.lock().unwrap();
                match reg_res {
                    Ok(secret) => {
                        st.anywhere.host_secret = Some(secret);
                        st.anywhere.connected = true;
                        st.anywhere.last_error = None;
                    }
                    Err(err) => {
                        st.anywhere.host_secret = None;
                        st.anywhere.connected = false;
                        st.anywhere.last_error = Some(err);
                    }
                }
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "anywhere": st.anywhere.public_status() }), &cors);
            } else {
                let st = state.lock().unwrap();
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "anywhere": st.anywhere.public_status() }), &cors);
            }
        }
        ("POST", "/api/anywhere/phrase") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let (is_enabled, relay_url, phrase, pub_hex, dev_name, os_lbl) = {
                let mut st = state.lock().unwrap();
                st.anywhere.phrase = sanitize_anywhere_phrase(v["phrase"].as_str().unwrap_or(""));
                if let Some(ru) = v["relayUrl"].as_str().map(|s| s.trim()).filter(|s| s.starts_with("http")) {
                    st.anywhere.relay_url = ru.trim_end_matches('/').to_string();
                }
                st.anywhere.active_sessions.clear();
                persist_state(&st);
                (
                    st.anywhere.enabled,
                    st.anywhere.relay_url.clone(),
                    st.anywhere.phrase.clone(),
                    st.anywhere.keypair.public_hex(),
                    st.identity.device_name.clone(),
                    current_os_label().to_string(),
                )
            };
            if is_enabled {
                let reg_res = relay_register_room(&relay_url, &phrase, &pub_hex, &dev_name, &os_lbl);
                let mut st = state.lock().unwrap();
                match reg_res {
                    Ok(secret) => {
                        st.anywhere.host_secret = Some(secret);
                        st.anywhere.connected = true;
                        st.anywhere.last_error = None;
                    }
                    Err(err) => {
                        st.anywhere.host_secret = None;
                        st.anywhere.connected = false;
                        st.anywhere.last_error = Some(err);
                    }
                }
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "anywhere": st.anywhere.public_status() }), &cors);
            } else {
                let st = state.lock().unwrap();
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "anywhere": st.anywhere.public_status() }), &cors);
            }
        }
        ("GET", "/api/spaces") if !scoped_only => {
            let st = state.lock().unwrap();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "spaces": st.spaces }), &cors);
        }
        ("POST", "/api/spaces") if is_local => {
            let body = read_small_body(&mut stream, &head, 8192);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let raw_path = v["rootPath"].as_str().unwrap_or("").trim();
            let p = PathBuf::from(raw_path);
            if !p.is_dir() {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Choose an existing folder on this device." }), &cors);
                return;
            }
            let perm = match v["permission"].as_str() {
                Some("view_only") => "view_only",
                Some("read_download") => "read_download",
                _ => "drop_two_way",
            };
            let name = v["name"]
                .as_str()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Shared Space")
                        .to_string()
                });
            let sp = SharedSpace {
                id: format!("sp_{}", random_short_code(8)),
                name: name.clone(),
                root_path: fs::canonicalize(&p).unwrap_or(p).to_string_lossy().to_string(),
                permission: perm.into(),
                created_unix: unix_now(),
            };
            let mut st = state.lock().unwrap();
            st.spaces.push(sp.clone());
            st.timeline.insert(0, format!("Added Shared Space \"{}\"", name));
            st.timeline.truncate(20);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "space": sp, "spaces": st.spaces }), &cors);
        }
        ("PATCH", p) if is_local && p.starts_with("/api/spaces/") => {
            let id = p.trim_start_matches("/api/spaces/");
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut st = state.lock().unwrap();
            if let Some(sp) = st.spaces.iter_mut().find(|s| s.id == id) {
                if let Some(name) = v["name"].as_str().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    sp.name = name.to_string();
                }
                if let Some(perm) = v["permission"].as_str() {
                    if matches!(perm, "view_only" | "read_download" | "drop_two_way") {
                        sp.permission = perm.into();
                    }
                }
                let updated = sp.clone();
                persist_state(&st);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "space": updated }), &cors);
            } else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Space not found" }), &cors);
            }
        }
        ("DELETE", p) if is_local && p.starts_with("/api/spaces/") => {
            let id = p.trim_start_matches("/api/spaces/");
            let mut st = state.lock().unwrap();
            if st.spaces.len() <= 1 {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Keep at least one Shared Space." }), &cors);
                return;
            }
            st.spaces.retain(|s| s.id != id);
            st.share_links.retain(|l| l.space_id != id);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "spaces": st.spaces }), &cors);
        }
        ("GET", "/api/share-links") if is_local => {
            let st = state.lock().unwrap();
            let links: Vec<_> = st
                .share_links
                .iter()
                .map(|l| {
                    serde_json::json!({
                        "code": l.code,
                        "spaceId": l.space_id,
                        "relPath": l.rel_path,
                        "permission": l.permission,
                        "hasPin": l.pin_hash.is_some(),
                        "expiresUnix": l.expires_unix,
                        "url": format!("{}s/{}", mdns_origin(&st), l.code),
                        "ipUrl": format!("{}s/{}", lan_origin(&st), l.code),
                    })
                })
                .collect();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "links": links }), &cors);
        }
        ("POST", "/api/share-links") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let space_id = v["spaceId"].as_str().unwrap_or("space_main").to_string();
            let rel_path = v["relPath"].as_str().unwrap_or("").trim().to_string();
            let perm = match v["permission"].as_str() {
                Some("view_only") => "view_only",
                Some("drop_two_way") => "drop_two_way",
                _ => "read_download",
            };
            let pin_hash = v["pin"]
                .as_str()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(hash_session_token);
            let expires_unix = match v["expiresIn"].as_str() {
                Some("1h") => Some(unix_now() + 3600),
                Some("24h") => Some(unix_now() + 86400),
                Some("7d") => Some(unix_now() + 7 * 86400),
                _ => None,
            };
            let code = random_short_code(6);
            let mut st = state.lock().unwrap();
            let link = ScopedShareLink {
                code: code.clone(),
                space_id,
                rel_path,
                permission: perm.into(),
                pin_hash,
                expires_unix,
                created_unix: unix_now(),
            };
            st.share_links.push(link);
            let url = format!("{}s/{}", mdns_origin(&st), code);
            let ip_url = format!("{}s/{}", lan_origin(&st), code);
            st.timeline.insert(0, format!("Created share link /s/{}", code));
            st.timeline.truncate(20);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "code": code, "url": url, "ipUrl": ip_url }), &cors);
        }
        ("DELETE", p) if is_local && p.starts_with("/api/share-links/") => {
            let code = p.trim_start_matches("/api/share-links/");
            let mut st = state.lock().unwrap();
            st.share_links.retain(|l| l.code != code);
            st.scoped_sessions.retain(|_, c| c != code);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors);
        }
        ("GET", "/api/status") if !scoped_only => {
            let space_q = query_param(&head.full_path, "space");
            let sub = query_param(&head.full_path, "sub").unwrap_or_default();
            let st = state.lock().unwrap();
            let (root, perm, active_space_id) = space_root_for(&st, space_q.as_deref());
            let files = list_dir_entries(&root, &sub);
            let now = unix_now();
            let peers_list = {
                let mut map = st.peers.lock().unwrap();
                prune_expired_peers(&mut map, now);
                map.values().cloned().collect::<Vec<_>>()
            };
            let pending_count = st
                .pending_requests
                .iter()
                .filter(|r| r.status == "pending")
                .count();
            let payload = serde_json::json!({
                "ok": true,
                "paired": true,
                "isHostPc": is_local,
                "version": APP_VERSION,
                "osLabel": current_os_label(),
                "tlsEnabled": st.tls_enabled,
                "sharingPaused": st.sharing_paused,
                "maxUploadMb": st.max_upload_bytes / (1024 * 1024),
                "deviceName": st.identity.device_name,
                "fingerprint": st.identity.fingerprint(),
                "localPhrase": st.local_phrase,
                "mdnsUrl": mdns_origin(&st),
                "lanUrl": lan_origin(&st),
                "activeIp": st.lan_ip,
                "port": st.port,
                "isDefaultHttpPort": st.is_default_http_port,
                "pairPin": if is_local { Some(&st.pair_pin) } else { None },
                "pairedCount": st.session_hashes.len(),
                "pendingCount": pending_count,
                "peers": peers_list,
                "spaces": st.spaces,
                "activeSpaceId": active_space_id,
                "activeSpacePermission": perm,
                "currentSub": sub,
                "files": files,
                "clipboard": st.clipboard,
                "anywhere": if is_local { Some(st.anywhere.public_status()) } else { None },
                "firewall": if is_local { Some(st.cached_firewall.clone()) } else { None },
                "webdavUrl": st.mount.webdav_endpoint,
                "timeline": st.timeline,
            });
            write_json(&mut stream, "200 OK", &payload, &cors);
        }
        ("GET", "/api/files") => {
            let space_q = query_param(&head.full_path, "space");
            let sub = query_param(&head.full_path, "sub").unwrap_or_default();
            let st = state.lock().unwrap();
            let (root, perm, sid) = if let Some(ref link) = scoped_link {
                if scoped_only {
                    let (r, _, _) = space_root_for(&st, Some(&link.space_id));
                    (r, link.permission.clone(), link.space_id.clone())
                } else {
                    space_root_for(&st, space_q.as_deref())
                }
            } else {
                space_root_for(&st, space_q.as_deref())
            };
            let files = list_dir_entries(&root, &sub);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "spaceId": sid, "permission": perm, "currentSub": sub, "files": files }), &cors);
        }
        ("POST", "/api/upload") => {
            let space_q = query_param(&head.full_path, "space");
            let rel_q = query_param(&head.full_path, "relPath");
            let name_q = query_param(&head.full_path, "name");
            let (root, perm, max_bytes, space_id) = {
                let st = state.lock().unwrap();
                let (r, p, sid) = if scoped_only {
                    let link = scoped_link.as_ref().unwrap();
                    let (sr, _, _) = space_root_for(&st, Some(&link.space_id));
                    (sr, link.permission.clone(), link.space_id.clone())
                } else {
                    space_root_for(&st, space_q.as_deref())
                };
                (r, p, st.max_upload_bytes, sid)
            };
            if !is_local && perm != "drop_two_way" {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This Shared Space does not allow uploads." }), &cors);
                return;
            }
            let target_rel = if let Some(raw_rel) = rel_q.filter(|s| !s.trim().is_empty()) {
                let Some(safe_rel) = safe_relative_path(&raw_rel) else {
                    write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid relative file path." }), &cors);
                    return;
                };
                safe_rel
            } else {
                let fname = safe_filename(&name_q.unwrap_or_else(|| "uploaded_file.bin".into()));
                PathBuf::from("Received").join(fname)
            };
            let dest = root.join(&target_rel);
            if let Some(parent) = dest.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let display_rel = target_rel.to_string_lossy().replace('\\', "/");
            let Some(safe_dest) = resolve_jailed_write_target(&root, &display_rel) else {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Path escapes Shared Space boundary." }), &cors);
                return;
            };
            match stream_body_to_file(&mut stream, &head.initial_body, head.content_length, &safe_dest, max_bytes) {
                Ok((written, hash)) => {
                    let mut st = state.lock().unwrap();
                    record_file_access(&mut st, &display_rel, written);
                    st.timeline.insert(0, format!("Received {} ({} B · BLAKE3 verified)", display_rel, written));
                    st.timeline.truncate(20);
                    write_json(
                        &mut stream,
                        "200 OK",
                        &serde_json::json!({
                            "ok": true,
                            "spaceId": space_id,
                            "relativePath": display_rel,
                            "bytes": written,
                            "blake3": &hash[..12],
                            "blake3Full": hash,
                        }),
                        &cors,
                    );
                }
                Err(e) => {
                    write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": e }), &cors);
                }
            }
        }
        ("GET", "/api/download") => {
            let space_q = query_param(&head.full_path, "space");
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let inline = query_param(&head.full_path, "inline").as_deref() == Some("1");
            let (root, perm) = {
                let st = state.lock().unwrap();
                let (r, p, _) = if scoped_only {
                    let link = scoped_link.as_ref().unwrap();
                    let (sr, _, _) = space_root_for(&st, Some(&link.space_id));
                    (sr, link.permission.clone(), link.space_id.clone())
                } else {
                    space_root_for(&st, space_q.as_deref())
                };
                (r, p)
            };
            if !is_local && !inline && perm == "view_only" {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This space is View-Only (RAM preview only)." }), &cors);
                return;
            }
            let Some(target) = resolve_jailed_path(&root, &rel) else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"File not found", &cors);
                return;
            };
            if !target.is_file() {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"Not a file", &cors);
                return;
            }
            let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("file.bin");
            let mime = guess_mime(&target);
            let disp = if inline { "inline" } else { "attachment" };
            let extra = format!(
                "Content-Disposition: {}; filename=\"{}\"\r\n{}",
                disp,
                name.replace('"', ""),
                cors
            );
            if let Ok(meta) = target.metadata() {
                state.lock().unwrap().cache_mgr.upsert(CacheEntry {
                    path: rel.clone(),
                    size_bytes: meta.len(),
                    access_count: 1,
                    last_access_unix: unix_now(),
                    pinned: false,
                    hydrated: meta.len() <= 2 * 1024 * 1024,
                });
            }
            let _ = stream_file_response(&mut stream, &target, mime, range_hdr.as_deref(), &extra);
        }
        ("GET", "/api/download/zip") => {
            let space_q = query_param(&head.full_path, "space");
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let (root, perm) = {
                let st = state.lock().unwrap();
                let (r, p, _) = if scoped_only {
                    let link = scoped_link.as_ref().unwrap();
                    let (sr, _, _) = space_root_for(&st, Some(&link.space_id));
                    (sr, link.permission.clone(), link.space_id.clone())
                } else {
                    space_root_for(&st, space_q.as_deref())
                };
                (r, p)
            };
            if !is_local && perm == "view_only" {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Downloads disabled on View-Only spaces." }), &cors);
                return;
            }
            let Some(target) = resolve_jailed_path(&root, &rel) else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"Folder not found", &cors);
                return;
            };
            if !target.is_dir() {
                write_http_bytes(&mut stream, "400 Bad Request", "text/plain", b"Path is not a folder", &cors);
                return;
            }
            let folder_name = target
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("blueink-folder")
                .replace('"', "");
            let mut cursor = Cursor::new(Vec::<u8>::new());
            let mut zip_w = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            let mut total_bytes = 0u64;
            if let Err(err) = collect_zip_dir(&mut zip_w, &target, &target, opts, 512 * 1024 * 1024, &mut total_bytes) {
                write_json(&mut stream, "413 Payload Too Large", &serde_json::json!({ "ok": false, "error": err }), &cors);
                return;
            }
            if zip_w.finish().is_err() {
                write_http_bytes(&mut stream, "500 Internal Server Error", "text/plain", b"ZIP failed", &cors);
                return;
            }
            let bytes = cursor.into_inner();
            let hdr = format!("Content-Disposition: attachment; filename=\"{}.zip\"\r\n{}", folder_name, cors);
            write_http_bytes(&mut stream, "200 OK", "application/zip", &bytes, &hdr);
        }
        ("GET", "/api/thumb") => {
            let space_q = query_param(&head.full_path, "space");
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let root = {
                let st = state.lock().unwrap();
                let (r, _, _) = if scoped_only {
                    let link = scoped_link.as_ref().unwrap();
                    let (sr, _, _) = space_root_for(&st, Some(&link.space_id));
                    (sr, link.permission.clone(), link.space_id.clone())
                } else {
                    space_root_for(&st, space_q.as_deref())
                };
                r
            };
            let Some(target) = resolve_jailed_path(&root, &rel) else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"Not found", &cors);
                return;
            };
            let Ok(img) = image::open(&target) else {
                write_http_bytes(&mut stream, "415 Unsupported Media Type", "text/plain", b"Not an image", &cors);
                return;
            };
            let thumb = img.thumbnail(320, 320);
            let mut out = Cursor::new(Vec::new());
            if thumb.write_to(&mut out, image::ImageFormat::Jpeg).is_ok() {
                let hdr = format!("Cache-Control: private, max-age=300\r\n{}", cors);
                write_http_bytes(&mut stream, "200 OK", "image/jpeg", &out.into_inner(), &hdr);
            } else {
                write_http_bytes(&mut stream, "500 Internal Server Error", "text/plain", b"Thumbnail failed", &cors);
            }
        }
        ("DELETE", "/api/files") => {
            let space_q = query_param(&head.full_path, "space");
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let (root, perm) = {
                let st = state.lock().unwrap();
                let (r, p, _) = space_root_for(&st, space_q.as_deref());
                (r, p)
            };
            if !is_local && perm != "drop_two_way" {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Delete is disabled on this space." }), &cors);
                return;
            }
            let Some(target) = resolve_jailed_path(&root, &rel) else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "File not found" }), &cors);
                return;
            };
            let ok = if target.is_dir() {
                fs::remove_dir_all(&target).is_ok()
            } else {
                fs::remove_file(&target).is_ok()
            };
            if ok {
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors);
            } else {
                write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false, "error": "Failed to delete item" }), &cors);
            }
        }
        ("POST", "/api/clipboard") if !scoped_only => {
            let body = read_small_body(&mut stream, &head, 64 * 1024);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let text = v["text"].as_str().unwrap_or("").to_string();
            let mut st = state.lock().unwrap();
            let dev = st.identity.device_name.clone();
            st.clipboard = text.clone();
            st.crdt.set("clipboard", &text, unix_now() * 1000, &dev);
            st.timeline.insert(0, format!("Clipboard synced ({} chars)", text.chars().count()));
            st.timeline.truncate(20);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "clipboard": st.clipboard }), &cors);
        }
        ("GET", "/api/manifest") if !scoped_only => {
            let space_q = query_param(&head.full_path, "space");
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let root = {
                let st = state.lock().unwrap();
                space_root_for(&st, space_q.as_deref()).0
            };
            let Some(target) = resolve_jailed_path(&root, &rel) else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "File not found" }), &cors);
                return;
            };
            let meta = match target.metadata() {
                Ok(m) if m.is_file() => m,
                _ => {
                    write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Not a file" }), &cors);
                    return;
                }
            };
            if meta.len() > MAX_MANIFEST_BYTES {
                write_json(&mut stream, "413 Payload Too Large", &serde_json::json!({ "ok": false, "error": "File too large for in-request manifest" }), &cors);
                return;
            }
            match fs::read(&target) {
                Ok(bytes) => {
                    let manifest = FileManifest::from_bytes(&rel, &bytes, DEFAULT_CHUNK_SIZE);
                    write_json(&mut stream, "200 OK", &serde_json::to_value(&manifest).unwrap_or_default(), &cors);
                }
                Err(_) => write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false }), &cors),
            }
        }
        ("GET", "/api/chunk") if !scoped_only => {
            let space_q = query_param(&head.full_path, "space");
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let idx: u64 = query_param(&head.full_path, "index")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let root = {
                let st = state.lock().unwrap();
                space_root_for(&st, space_q.as_deref()).0
            };
            let Some(target) = resolve_jailed_path(&root, &rel) else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"File not found", &cors);
                return;
            };
            let Ok(mut f) = File::open(&target) else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"Open failed", &cors);
                return;
            };
            let offset = idx.saturating_mul(DEFAULT_CHUNK_SIZE as u64);
            if f.seek(SeekFrom::Start(offset)).is_err() {
                write_http_bytes(&mut stream, "416 Range Not Satisfiable", "text/plain", b"Invalid offset", &cors);
                return;
            }
            let mut buf = vec![0u8; DEFAULT_CHUNK_SIZE];
            let n = f.read(&mut buf).unwrap_or(0);
            buf.truncate(n);
            write_http_bytes(&mut stream, "200 OK", "application/octet-stream", &buf, &cors);
        }
        (m, p) if !scoped_only && (p == "/dav" || p.starts_with("/dav/")) => {
            handle_webdav(&mut stream, &head, m, p, range_hdr.as_deref(), &state);
        }
        _ => {
            write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Not found" }), &cors);
        }
    }
}

fn handle_webdav<S: Read + Write>(
    stream: &mut S,
    head: &HttpHead,
    method: &str,
    path_only: &str,
    range_hdr: Option<&str>,
    state: &Arc<Mutex<DaemonState>>,
) {
    let rel = url_decode(path_only.trim_start_matches("/dav").trim_start_matches('/'));
    let (root, max_bytes) = {
        let st = state.lock().unwrap();
        (space_root_for(&st, None).0, st.max_upload_bytes)
    };
    match method {
        "PROPFIND" => {
            let Some(target) = resolve_jailed_path(&root, &rel) else {
                write_http_bytes(stream, "404 Not Found", "text/plain", b"Not found", "");
                return;
            };
            let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">");
            let push_entry = |xml: &mut String, href: &str, name: &str, is_dir: bool, size: u64| {
                let res_type = if is_dir { "<D:resourcetype><D:collection/></D:resourcetype>" } else { "<D:resourcetype/>" };
                xml.push_str(&format!(
                    "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:displayname>{}</D:displayname>{}<D:getcontentlength>{}</D:getcontentlength></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                    xml_escape(href),
                    xml_escape(name),
                    res_type,
                    size
                ));
            };
            if target.is_dir() {
                push_entry(&mut xml, path_only, &rel, true, 0);
                if let Ok(rd) = fs::read_dir(&target) {
                    for entry in rd.flatten() {
                        let name = entry.file_name().to_string_lossy().to_string();
                        if name.starts_with('.') { continue; }
                        let Ok(m) = entry.metadata() else { continue };
                        let base = path_only.trim_end_matches('/');
                        let href = format!("{}/{}", base, name);
                        push_entry(&mut xml, &href, &name, m.is_dir(), if m.is_dir() { 0 } else { m.len() });
                    }
                }
            } else if let Ok(m) = target.metadata() {
                let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                push_entry(&mut xml, path_only, name, false, m.len());
            }
            xml.push_str("</D:multistatus>");
            write_http_bytes(stream, "207 Multi-Status", "application/xml; charset=utf-8", xml.as_bytes(), "DAV: 1\r\n");
        }
        "MKCOL" => {
            let Some(target) = resolve_jailed_write_target(&root, &rel) else {
                write_http_bytes(stream, "403 Forbidden", "text/plain", b"Invalid WebDAV path", "");
                return;
            };
            match fs::create_dir_all(&target) {
                Ok(_) => write_http_bytes(stream, "201 Created", "text/plain", b"Created", ""),
                Err(_) => write_http_bytes(stream, "409 Conflict", "text/plain", b"Could not create directory", ""),
            }
        }
        "PUT" => {
            let Some(target) = resolve_jailed_write_target(&root, &rel) else {
                write_http_bytes(stream, "403 Forbidden", "text/plain", b"Invalid WebDAV path", "");
                return;
            };
            match stream_body_to_file(stream, &head.initial_body, head.content_length, &target, max_bytes) {
                Ok((written, _)) => {
                    record_file_access(&mut state.lock().unwrap(), &rel, written);
                    write_http_bytes(stream, "201 Created", "text/plain", b"Stored", "");
                }
                Err(e) => write_http_bytes(stream, "400 Bad Request", "text/plain", e.as_bytes(), ""),
            }
        }
        "GET" | "HEAD" => {
            let Some(target) = resolve_jailed_path(&root, &rel) else {
                write_http_bytes(stream, "404 Not Found", "text/plain", b"Not found", "");
                return;
            };
            if !target.is_file() {
                write_http_bytes(stream, "404 Not Found", "text/plain", b"Not a file", "");
                return;
            }
            let _ = stream_file_response(stream, &target, guess_mime(&target), range_hdr, "DAV: 1\r\n");
        }
        "DELETE" => {
            let Some(target) = resolve_jailed_path(&root, &rel) else {
                write_http_bytes(stream, "404 Not Found", "text/plain", b"Not found", "");
                return;
            };
            let ok = if target.is_dir() { fs::remove_dir_all(&target).is_ok() } else { fs::remove_file(&target).is_ok() };
            if ok {
                write_http_bytes(stream, "204 No Content", "text/plain", b"", "");
            } else {
                write_http_bytes(stream, "500 Internal Server Error", "text/plain", b"Delete failed", "");
            }
        }
        _ => write_http_bytes(stream, "405 Method Not Allowed", "text/plain", b"Method not allowed", ""),
    }
}

fn serve_tcp_connection(
    stream: TcpStream,
    peer: Option<SocketAddr>,
    state: Arc<Mutex<DaemonState>>,
    tls_config: Option<Arc<rustls::ServerConfig>>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(SOCKET_TIMEOUT_SECS)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(SOCKET_TIMEOUT_SECS)));
    match tls_config {
        Some(cfg) => {
            if let Ok(conn) = ServerConnection::new(cfg) {
                let tls_stream = StreamOwned::new(conn, stream);
                handle_client(tls_stream, peer, state);
            }
        }
        None => handle_client(stream, peer, state),
    }
}

fn handle_anywhere_rpc(
    state: &Arc<Mutex<DaemonState>>,
    req: &serde_json::Value,
) -> serde_json::Value {
    let op = req["op"].as_str().unwrap_or("");
    let id = req["id"].clone();
    match op {
        "list" => {
            let space_q = req["spaceId"].as_str().filter(|s| !s.is_empty());
            let sub = req["sub"].as_str().unwrap_or("");
            let st = state.lock().unwrap();
            let (root, perm, active_space_id) = space_root_for(&st, space_q);
            let files = list_dir_entries(&root, sub);
            let spaces: Vec<_> = st
                .spaces
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "id": s.id,
                        "name": s.name,
                        "permission": s.permission,
                    })
                })
                .collect();
            serde_json::json!({
                "op": "list_ok",
                "ok": true,
                "id": id,
                "deviceName": st.identity.device_name,
                "spaces": spaces,
                "activeSpaceId": active_space_id,
                "permission": perm,
                "currentSub": sub,
                "files": files,
            })
        }
        "download" => {
            let space_q = req["spaceId"].as_str().filter(|s| !s.is_empty());
            let rel = req["path"].as_str().unwrap_or("");
            let inline = req["inline"].as_bool().unwrap_or(false);
            let offset = req["offset"].as_u64().unwrap_or(0);
            let want_len = (req["length"].as_u64().unwrap_or(ANYWHERE_CHUNK_BYTES as u64) as usize)
                .clamp(1, ANYWHERE_CHUNK_BYTES);
            let (root, perm) = {
                let st = state.lock().unwrap();
                let (r, p, _) = space_root_for(&st, space_q);
                (r, p)
            };
            if !inline && perm == "view_only" {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "This Shared Space is View-Only.",
                });
            }
            let Some(target) = resolve_jailed_path(&root, rel) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "File not found." });
            };
            if !target.is_file() {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Not a file." });
            }
            let Ok(mut f) = File::open(&target) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Could not open file." });
            };
            let total_size = f.metadata().map(|m| m.len()).unwrap_or(0);
            if offset > total_size {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Offset past EOF." });
            }
            let _ = f.seek(SeekFrom::Start(offset));
            let mut buf = vec![0u8; want_len];
            let read_n = f.read(&mut buf).unwrap_or(0);
            buf.truncate(read_n);
            let eof = offset + (read_n as u64) >= total_size;
            let name = target
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file.bin")
                .to_string();
            serde_json::json!({
                "op": "download_chunk",
                "ok": true,
                "id": id,
                "offset": offset,
                "readBytes": read_n,
                "totalSize": total_size,
                "eof": eof,
                "name": name,
                "mime": guess_mime(&target),
                "dataB64": B64.encode(&buf),
            })
        }
        "upload_chunk" => {
            let space_q = req["spaceId"].as_str().filter(|s| !s.is_empty());
            let raw_rel = req["relPath"].as_str().unwrap_or("").trim();
            let offset = req["offset"].as_u64().unwrap_or(0);
            let is_final = req["final"].as_bool().unwrap_or(false);
            let data_b64 = req["dataB64"].as_str().unwrap_or("");
            let (root, perm, max_bytes) = {
                let st = state.lock().unwrap();
                let (r, p, _) = space_root_for(&st, space_q);
                (r, p, st.max_upload_bytes)
            };
            if perm != "drop_two_way" {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "This Shared Space does not allow uploads.",
                });
            }
            let Some(safe_rel) = safe_relative_path(raw_rel) else {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "Invalid relative file path.",
                });
            };
            let Ok(bytes) = B64.decode(data_b64) else {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "Invalid base64 upload chunk.",
                });
            };
            if offset.saturating_add(bytes.len() as u64) > max_bytes {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "Upload exceeds host size limit.",
                });
            }
            let display_rel = safe_rel.to_string_lossy().replace('\\', "/");
            let dest = root.join(&safe_rel);
            if let Some(parent) = dest.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let Some(safe_dest) = resolve_jailed_write_target(&root, &display_rel) else {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "Path escapes Shared Space boundary.",
                });
            };
            let open_res = if offset == 0 {
                fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(&safe_dest)
            } else {
                fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(false)
                    .open(&safe_dest)
            };
            let Ok(mut f) = open_res else {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "Could not write uploaded file.",
                });
            };
            if f.seek(SeekFrom::Start(offset)).is_err() || f.write_all(&bytes).is_err() {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "Failed to persist upload chunk.",
                });
            }
            let written = offset + bytes.len() as u64;
            if is_final {
                let mut st = state.lock().unwrap();
                record_file_access(&mut st, &display_rel, written);
                st.timeline.insert(0, format!("Received {} via Anywhere Mode ({} B)", display_rel, written));
                st.timeline.truncate(20);
            }
            serde_json::json!({
                "op": "upload_ok",
                "ok": true,
                "id": id,
                "relativePath": display_rel,
                "writtenBytes": written,
                "done": is_final,
            })
        }
        "clipboard_get" => {
            let clip = state.lock().unwrap().clipboard.clone();
            serde_json::json!({ "op": "clipboard_ok", "ok": true, "id": id, "text": clip })
        }
        "clipboard_set" => {
            let text = req["text"].as_str().unwrap_or("").chars().take(64 * 1024).collect::<String>();
            let mut st = state.lock().unwrap();
            let now_ms = unix_now() * 1000;
            let host = st.identity.device_name.clone();
            st.crdt.set("clipboard", &text, now_ms, &host);
            st.clipboard = text.clone();
            persist_state(&st);
            serde_json::json!({ "op": "clipboard_ok", "ok": true, "id": id, "text": text })
        }
        _ => serde_json::json!({
            "op": "error",
            "ok": false,
            "id": id,
            "error": format!("Unsupported Anywhere RPC op: {}", op),
        }),
    }
}

fn anywhere_worker_tick(state: &Arc<Mutex<DaemonState>>, poll_pending_now: bool) -> bool {
    let snapshot = {
        let st = state.lock().unwrap();
        if !st.anywhere.enabled {
            return false;
        }
        let Some(secret) = st.anywhere.host_secret.clone() else {
            return false;
        };
        let sessions: Vec<(String, [u8; 32], u64)> = st
            .anywhere
            .active_sessions
            .iter()
            .map(|(sid, s)| (sid.clone(), s.key, s.last_guest_seq))
            .collect();
        (st.anywhere.relay_url.clone(), st.anywhere.phrase.clone(), secret, sessions)
    };

    let (relay_url, phrase, host_secret, sessions) = snapshot;
    let mut did_activity = false;

    if poll_pending_now {
        match relay_fetch_pending(&relay_url, &phrase, &host_secret) {
            Ok(pend) => {
                let mut st = state.lock().unwrap();
                st.anywhere.connected = true;
                st.anywhere.last_error = None;
                let now = unix_now();
                for req in pend {
                    if !st.pending_requests.iter().any(|r| r.req_id == req.req_id) {
                        st.pending_requests.push(PendingConsentRequest {
                            req_id: req.req_id,
                            peer_ip: "Anywhere Relay".into(),
                            device_name: req.device_name.clone(),
                            os_label: req.os_label,
                            mode: "anywhere".into(),
                            summary: "Via Anywhere encrypted relay (X25519 + ChaCha20)".into(),
                            total_bytes: 0,
                            file_count: 0,
                            status: "pending".into(),
                            issued_session_token: None,
                            source: "relay".into(),
                            guest_pub_hex: Some(req.guest_pub_hex),
                            created_unix: now,
                        });
                        st.timeline.insert(0, format!("{} wants to connect via Anywhere Mode", req.device_name));
                        st.timeline.truncate(20);
                        did_activity = true;
                    }
                }
            }
            Err(err) => {
                let mut st = state.lock().unwrap();
                st.anywhere.last_error = Some(err);
            }
        }
    }

    for (session_id, key, since) in sessions {
        let Ok(frames) = relay_poll_frames(&relay_url, &phrase, &session_id, since) else {
            continue;
        };
        if frames.is_empty() {
            continue;
        }
        did_activity = true;
        let mut max_seq = since;
        for frame in frames {
            if frame.seq > max_seq {
                max_seq = frame.seq;
            }
            let Ok(raw_ct) = B64.decode(&frame.payload_b64) else {
                continue;
            };
            let Ok(plain) = open_frame(&key, &raw_ct) else {
                continue;
            };
            let Ok(rpc_req) = serde_json::from_slice::<serde_json::Value>(&plain) else {
                continue;
            };
            let rpc_resp = handle_anywhere_rpc(state, &rpc_req);
            if let Ok(resp_bytes) = serde_json::to_vec(&rpc_resp) {
                if let Ok(sealed) = seal_frame(&key, &resp_bytes) {
                    let _ = relay_send_frame(&relay_url, &phrase, &session_id, &B64.encode(&sealed));
                }
            }
        }
        let mut st = state.lock().unwrap();
        if let Some(sess) = st.anywhere.active_sessions.get_mut(&session_id) {
            if max_seq > sess.last_guest_seq {
                sess.last_guest_seq = max_seq;
            }
        }
    }

    did_activity
}

pub fn spawn_anywhere_worker(state: Arc<Mutex<DaemonState>>) {
    thread::spawn(move || {
        let mut tick: u64 = 0;
        loop {
            let enabled = state.lock().unwrap().anywhere.enabled;
            if !enabled {
                thread::sleep(Duration::from_millis(1200));
                continue;
            }
            let poll_pending = tick % 2 == 0;
            let active = anywhere_worker_tick(&state, poll_pending);
            tick = tick.wrapping_add(1);
            if active {
                thread::sleep(Duration::from_millis(350));
            } else {
                thread::sleep(Duration::from_millis(1500));
            }
        }
    });
}

/// Starts the full BlueInk daemon (multi-NIC Wi-Fi engine, mDNS `<phrase>.local`,
/// Ed25519 UDP discovery, Named Shared Spaces, folder ZIPs, thumbnails, WebDAV, and embedded PWA)
/// in a background thread and returns a [`DaemonHandle`] for Tauri v2 or CLI.
pub fn start_daemon(preferred_port: Option<u16>, enable_tls: bool, open_browser: bool) -> Result<DaemonHandle, String> {
    let (listener, bound_port, is_default_http) = bind_http_listener(preferred_port)?;
    let state_dir = default_state_dir();
    let root_dir = default_shared_dir();

    let (tls_config, tls_fingerprint) = if enable_tls {
        let lan_ip = pick_best_lan_ip(None);
        let host = env::var("COMPUTERNAME")
            .or_else(|_| env::var("HOSTNAME"))
            .unwrap_or_else(|_| "blueink".into());
        let key = crypto_store::load_or_create_master_key(&state_dir);
        let enc_path = state_dir.join("state.enc");
        let id = load_persisted_state(&enc_path, &state_dir.join("state.json"), &key)
            .and_then(|p| hex_to_32_bytes(&p.identity_secret_hex))
            .map(|s| DeviceIdentity::from_secret_bytes(&host, s))
            .unwrap_or_else(|| DeviceIdentity::generate(&host));
        match crypto_store::build_tls_server_config(&id, &lan_ip) {
            Ok((cfg, _cert_der, fp)) => (Some(cfg), Some(fp)),
            Err(e) => return Err(format!("TLS init failed: {}", e)),
        }
    } else {
        (None, None)
    };

    let mut initial = build_initial_state_with_store(
        bound_port,
        is_default_http,
        root_dir,
        Some(state_dir),
        enable_tls,
        tls_fingerprint,
    );

    let peers_arc = Arc::clone(&initial.peers);
    let dyn_arc = Arc::clone(&initial.discovery_dyn);
    let mdns = MdnsHandle::start(
        &initial.local_phrase,
        &initial.lan_ip,
        bound_port,
        enable_tls,
        &initial.identity.device_name,
        &initial.identity.fingerprint(),
        &initial.identity.public_key_hex(),
        current_os_label(),
        APP_VERSION,
        Arc::clone(&peers_arc),
    );
    initial.mdns = Some(mdns);

    let disc_cfg = DiscoveryConfig {
        identity: initial.identity.clone(),
        dynamic: dyn_arc,
        os_label: current_os_label().into(),
        tls: enable_tls,
        port: bound_port,
        version: APP_VERSION.into(),
        discovery_port: DEFAULT_DISCOVERY_PORT,
    };
    spawn_lan_discovery(disc_cfg, peers_arc);

    let scheme = if enable_tls { "https" } else { "http" };
    let local_api_base = format_origin(scheme, "127.0.0.1", bound_port)
        .trim_end_matches('/')
        .to_string();
    let state = Arc::new(Mutex::new(initial));

    if open_browser {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("cmd")
                .creation_flags(0x0800_0000)
                .args(["/C", "start", "", &format!("{}/", local_api_base)])
                .spawn();
        }
    }

    spawn_anywhere_worker(Arc::clone(&state));

    let srv_state = Arc::clone(&state);
    thread::spawn(move || {
        for incoming in listener.incoming().flatten() {
            let peer = incoming.peer_addr().ok();
            let st = Arc::clone(&srv_state);
            let tcfg = tls_config.clone();
            thread::spawn(move || serve_tcp_connection(incoming, peer, st, tcfg));
        }
    });

    Ok(DaemonHandle {
        state,
        port: bound_port,
        local_api_base,
        tls_enabled: enable_tls,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn safe_relative_path_allows_nested_folders_and_blocks_traversal() {
        assert_eq!(
            safe_relative_path("Photos/2026/trip.jpg"),
            Some(PathBuf::from("Photos").join("2026").join("trip.jpg"))
        );
        assert!(safe_relative_path("../secret.txt").is_none());
        assert!(safe_relative_path("a/../../etc/passwd").is_none());
        assert!(safe_relative_path("C:/Windows/System32").is_none());
    }

    #[test]
    fn nested_folder_upload_zip_download_and_webdav_work_cleanly() {
        let base = env::temp_dir().join(format!("blueink_v1_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_state = Arc::clone(&state);
        let srv = thread::spawn(move || {
            for _ in 0..3 {
                if let Ok((s, p)) = listener.accept() {
                    serve_tcp_connection(s, Some(p), Arc::clone(&srv_state), None);
                }
            }
        });

        let payload = b"nested folder file content";
        let mut s1 = TcpStream::connect(addr).unwrap();
        let req1 = format!(
            "POST /api/upload?relPath=ProjectA/sub/readme.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        s1.write_all(req1.as_bytes()).unwrap();
        s1.write_all(payload).unwrap();
        let mut r1 = Vec::new();
        s1.read_to_end(&mut r1).unwrap();
        assert!(String::from_utf8_lossy(&r1).starts_with("HTTP/1.1 200 OK"));
        assert!(base.join("ProjectA/sub/readme.txt").exists());

        // Download folder as ZIP
        let mut s2 = TcpStream::connect(addr).unwrap();
        s2.write_all(b"GET /api/download/zip?path=ProjectA HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut r2 = Vec::new();
        s2.read_to_end(&mut r2).unwrap();
        let hdr2 = String::from_utf8_lossy(&r2);
        assert!(hdr2.starts_with("HTTP/1.1 200 OK"));
        assert!(hdr2.contains("application/zip"));

        // Block path traversal on WebDAV PUT
        let mut s3 = TcpStream::connect(addr).unwrap();
        s3.write_all(b"PUT /dav/../evil.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx").unwrap();
        let mut r3 = Vec::new();
        s3.read_to_end(&mut r3).unwrap();
        assert!(String::from_utf8_lossy(&r3).starts_with("HTTP/1.1 403 Forbidden"));

        srv.join().unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn peer_consent_pairing_issues_session_only_after_host_accept() {
        let base = env::temp_dir().join(format!("blueink_consent_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_state = Arc::clone(&state);
        let srv = thread::spawn(move || {
            for _ in 0..3 {
                if let Ok((s, p)) = listener.accept() {
                    serve_tcp_connection(s, Some(p), Arc::clone(&srv_state), None);
                }
            }
        });

        let body = r#"{"deviceName":"Studio-Mac","osLabel":"macos","mode":"pair"}"#;
        let mut s1 = TcpStream::connect(addr).unwrap();
        s1.write_all(format!("POST /api/pair/request HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).as_bytes()).unwrap();
        let mut r1 = Vec::new();
        s1.read_to_end(&mut r1).unwrap();
        let sp1 = r1.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let j1: serde_json::Value = serde_json::from_slice(&r1[sp1..]).unwrap();
        let req_id = j1["reqId"].as_str().unwrap().to_string();

        let resp_body = serde_json::json!({ "reqId": req_id, "accept": true }).to_string();
        let mut s2 = TcpStream::connect(addr).unwrap();
        s2.write_all(format!("POST /api/pair/respond HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", resp_body.len(), resp_body).as_bytes()).unwrap();
        let mut r2 = Vec::new();
        s2.read_to_end(&mut r2).unwrap();
        assert!(String::from_utf8_lossy(&r2).contains("accepted"));

        let mut s3 = TcpStream::connect(addr).unwrap();
        s3.write_all(format!("GET /api/pair/poll/{} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n", req_id).as_bytes()).unwrap();
        let mut r3 = Vec::new();
        s3.read_to_end(&mut r3).unwrap();
        let t3 = String::from_utf8_lossy(&r3);
        assert!(t3.contains("Set-Cookie: blueink_session="));

        srv.join().unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn anywhere_worker_handles_encrypted_list_upload_and_download() {
        let relay_port = relay::spawn_relay_server_for_tests();
        let relay_url = format!("http://127.0.0.1:{}", relay_port);
        let phrase = "catchthis-meadow";

        let base = env::temp_dir().join(format!("blueink_aw_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("hello.txt"), b"hello over anywhere relay!").unwrap();

        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));

        let host_pub_hex = {
            let mut st = state.lock().unwrap();
            st.anywhere.phrase = phrase.into();
            st.anywhere.relay_url = relay_url.clone();
            st.anywhere.enabled = true;
            st.anywhere.keypair.public_hex()
        };

        let host_secret = relay_register_room(&relay_url, phrase, &host_pub_hex, "Test-PC", "windows").unwrap();
        state.lock().unwrap().anywhere.host_secret = Some(host_secret.clone());

        // Guest joins relay with ephemeral X25519 keypair
        let guest = blueink_core::RelayKeypair::generate();
        let (_, join_resp) = relay::http_json_request(
            "POST",
            &format!("{}/relay/room/{}/join", relay_url, phrase),
            None,
            Some(&serde_json::json!({
                "guestPubKeyHex": guest.public_hex(),
                "deviceName": "Phone-4G",
                "osLabel": "mobile",
            })),
        )
        .unwrap();
        let req_id = join_resp["reqId"].as_str().unwrap().to_string();
        let host_pub_bytes = parse_public_key_hex(join_resp["hostPubKeyHex"].as_str().unwrap()).unwrap();
        let guest_key = guest.derive_session_key(&host_pub_bytes, phrase);

        // Worker discovers pending request
        assert!(anywhere_worker_tick(&state, true));
        assert_eq!(state.lock().unwrap().pending_requests.len(), 1);

        // Host approves via relay & stores session key
        let guest_hex_ack = relay_approve_request(&relay_url, phrase, &host_secret, &req_id, true)
            .unwrap()
            .unwrap();
        let host_key = state
            .lock()
            .unwrap()
            .anywhere
            .keypair
            .derive_session_key(&parse_public_key_hex(&guest_hex_ack).unwrap(), phrase);
        assert_eq!(host_key, guest_key);
        state.lock().unwrap().anywhere.active_sessions.insert(
            req_id.clone(),
            AnywhereSession {
                key: host_key,
                last_guest_seq: 0,
                device_name: "Phone-4G".into(),
                os_label: "mobile".into(),
            },
        );

        let send_guest = |payload: serde_json::Value| {
            let ct = seal_frame(&guest_key, &serde_json::to_vec(&payload).unwrap()).unwrap();
            let _ = relay::http_json_request(
                "POST",
                &format!("{}/relay/room/{}/send", relay_url, phrase),
                None,
                Some(&serde_json::json!({
                    "sessionId": req_id,
                    "fromRole": "guest",
                    "payloadB64": B64.encode(&ct),
                })),
            )
            .unwrap();
        };

        let mut guest_since = 0u64;
        let mut poll_host = || {
            let (_, r) = relay::http_json_request(
                "GET",
                &format!(
                    "{}/relay/room/{}/poll?sessionId={}&from=host&since={}",
                    relay_url, phrase, req_id, guest_since
                ),
                None,
                None,
            )
            .unwrap();
            let fr = r["frames"].as_array().unwrap().last().unwrap();
            guest_since = fr["seq"].as_u64().unwrap();
            let plain = open_frame(&guest_key, &B64.decode(fr["payload_b64"].as_str().unwrap()).unwrap()).unwrap();
            serde_json::from_slice::<serde_json::Value>(&plain).unwrap()
        };

        // 1. Encrypted LIST
        send_guest(serde_json::json!({ "op": "list", "id": 1 }));
        assert!(anywhere_worker_tick(&state, false));
        let list_res = poll_host();
        assert_eq!(list_res["ok"], true);
        assert_eq!(list_res["files"][0]["name"], "hello.txt");

        // 2. Encrypted DOWNLOAD
        send_guest(serde_json::json!({ "op": "download", "id": 2, "path": "hello.txt", "offset": 0, "length": 1024 }));
        assert!(anywhere_worker_tick(&state, false));
        let dl_res = poll_host();
        assert_eq!(dl_res["ok"], true);
        assert_eq!(B64.decode(dl_res["dataB64"].as_str().unwrap()).unwrap(), b"hello over anywhere relay!");

        // 3. Encrypted UPLOAD
        send_guest(serde_json::json!({
            "op": "upload_chunk",
            "id": 3,
            "relPath": "Received/note.txt",
            "offset": 0,
            "dataB64": B64.encode(b"uploaded from 4G phone"),
            "final": true
        }));
        assert!(anywhere_worker_tick(&state, false));
        let up_res = poll_host();
        assert_eq!(up_res["ok"], true);
        assert_eq!(fs::read(base.join("Received/note.txt")).unwrap(), b"uploaded from 4G phone");

        let _ = fs::remove_dir_all(&base);
    }
}
