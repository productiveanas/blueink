#![recursion_limit = "256"]

pub mod autosync;
pub mod ble_proximity;
pub mod cli_commands;
pub mod crypto_store;
pub mod discovery;
pub mod hooks;
pub mod mdns;
pub mod network;
pub mod outbox;
pub mod relay;
pub mod stream_io;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use blueink_core::chunker::DEFAULT_CHUNK_SIZE;
use blueink_core::{
    derive_verification_code, open_frame, parse_public_key_hex, random_anywhere_phrase,
    random_local_phrase, sanitize_anywhere_phrase, sanitize_local_phrase, seal_frame,
    shuffle_anywhere_phrase, shuffle_local_phrase, CacheEntry, DeviceIdentity, FileManifest,
    GhostDriveMount, LinkCandidate, PredictiveCacheManager, SmartSwitchRouter, TransportTier,
    WorkspaceCrdt,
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
    relay_approve_request, relay_delete_nearby, relay_fetch_pending, relay_ping_nearby,
    relay_poll_frames, relay_register_room, relay_send_frame, AnywhereSession, AnywhereState,
};
use rust_embed::Embed;
use rustls::{ServerConnection, StreamOwned};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use stream_io::{
    read_http_head, stream_body_to_file, stream_body_to_file_with_progress, stream_file_response,
    stream_file_response_with_progress, write_http_bytes, HttpHead,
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
const ANYWHERE_CHUNK_BYTES: usize = 128 * 1024; // 128 KiB keeps base64 safely under 256 KB relay item cap
const STATE_SCHEMA_VERSION: u32 = 3;
const DEVICE_ONLINE_TTL_SECS: u64 = 90;
const MAX_CLIPBOARD_IMAGE_BYTES: usize = 10 * 1024 * 1024; // 10 MiB max clipboard screenshot/image
const MAX_CLIPBOARD_IMAGES_STORED: usize = 20;

fn default_lan_source() -> String {
    "lan".into()
}

fn default_clipboard_kind() -> String {
    "text".into()
}

fn default_true() -> bool {
    true
}

const PART_SUFFIX: &str = ".blueink.part";
const PART_PRUNE_AGE_SECS: u64 = 24 * 60 * 60;
const MAX_RTC_INBOX: usize = 128;

fn part_path_for(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_os_string();
    s.push(PART_SUFFIX);
    PathBuf::from(s)
}

fn prune_stale_part_files(dir: &Path, now_unix: u64) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(PART_SUFFIX) {
            continue;
        }
        let modified = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if now_unix.saturating_sub(modified) >= PART_PRUNE_AGE_SECS {
            let _ = fs::remove_file(p);
        }
    }
}

fn blake3_hex_of_file(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardEntry {
    pub id: String,
    #[serde(default = "default_clipboard_kind")]
    pub kind: String, // "text" | "image" | "burn"
    pub text: String,
    #[serde(default)]
    pub image_id: Option<String>,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub burn_id: Option<String>,
    #[serde(default)]
    pub expires_unix: Option<u64>,
    #[serde(default)]
    pub burned: bool,
    pub sender_name: String,
    pub created_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub os_label: String,
    pub transport: String, // "lan" | "relay"
    #[serde(default)]
    pub guest_pub_hex: Option<String>,
    #[serde(default)]
    pub session_token_hash: Option<String>,
    #[serde(default)]
    pub relay_session_id: Option<String>,
    #[serde(default)]
    pub verification_code: Option<String>,
    #[serde(default)]
    pub allow_clipboard: bool,
    #[serde(default)]
    pub auto_open_links: bool,
    #[serde(default)]
    pub allowed_folder_ids: Vec<String>,
    pub paired_unix: u64,
    pub last_seen_unix: u64,
}

pub fn dedupe_paired_devices(devices: &mut Vec<PairedDevice>) {
    let mut merged: Vec<PairedDevice> = Vec::with_capacity(devices.len());
    for incoming in devices.drain(..) {
        let in_pub = incoming
            .guest_pub_hex
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| s.len() >= 16);
        let in_name = incoming.name.trim().to_ascii_lowercase();
        let in_os = incoming.os_label.trim().to_ascii_lowercase();
        let in_tr = incoming.transport.trim().to_ascii_lowercase();

        let existing_idx = merged.iter().position(|e| {
            let e_pub = e
                .guest_pub_hex
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| s.len() >= 16);
            if let (Some(a), Some(b)) = (&e_pub, &in_pub) {
                if a == b {
                    return true;
                }
            }
            e.name.trim().to_ascii_lowercase() == in_name
                && e.os_label.trim().to_ascii_lowercase() == in_os
                && e.transport.trim().to_ascii_lowercase() == in_tr
        });

        if let Some(idx) = existing_idx {
            let target = &mut merged[idx];
            if incoming.last_seen_unix >= target.last_seen_unix {
                target.last_seen_unix = incoming.last_seen_unix;
                if incoming.relay_session_id.is_some() {
                    target.relay_session_id = incoming.relay_session_id;
                }
                if incoming.session_token_hash.is_some() {
                    target.session_token_hash = incoming.session_token_hash;
                }
            }
            if target.guest_pub_hex.is_none() && incoming.guest_pub_hex.is_some() {
                target.guest_pub_hex = incoming.guest_pub_hex;
            }
            target.allow_clipboard = target.allow_clipboard || incoming.allow_clipboard;
            for fid in incoming.allowed_folder_ids {
                if !target.allowed_folder_ids.contains(&fid) {
                    target.allowed_folder_ids.push(fid);
                }
            }
            if incoming.paired_unix < target.paired_unix {
                target.paired_unix = incoming.paired_unix;
            }
        } else {
            merged.push(incoming);
        }
    }
    *devices = merged;
}

fn push_clipboard_entry(st: &mut DaemonState, text: &str, sender_name: &str) {
    let trimmed = text.trim();
    st.clipboard = text.to_string();
    st.clipboard_seq = st.clipboard_seq.wrapping_add(1);
    let now = unix_now();
    if !trimmed.is_empty() {
        let same_as_top = st
            .clipboard_history
            .first()
            .map(|e| e.kind == "text" && e.text == text)
            .unwrap_or(false);
        if !same_as_top {
            st.clipboard_history.insert(
                0,
                ClipboardEntry {
                    id: format!("clip_{}", random_short_code(8)),
                    kind: "text".into(),
                    text: text.to_string(),
                    image_id: None,
                    mime: None,
                    size_bytes: None,
                    file_name: None,
                    burn_id: None,
                    expires_unix: None,
                    burned: false,
                    sender_name: sender_name.to_string(),
                    created_unix: now,
                },
            );
            st.clipboard_history.truncate(25);
        }
    }
}

fn sniff_clipboard_image_type(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(("image/png", "png"));
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    None
}

fn sanitize_image_id(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 64 {
        return None;
    }
    if !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    Some(s.to_string())
}

fn clipboard_images_dir(st: &DaemonState) -> PathBuf {
    st.state_file
        .as_ref()
        .and_then(|p| p.parent())
        .map(|d| d.join("clipboard"))
        .unwrap_or_else(|| st.received_dir.join(".blueink-clipboard"))
}

fn find_clipboard_image_path(dir: &Path, image_id: &str) -> Option<(PathBuf, &'static str)> {
    let clean = sanitize_image_id(image_id)?;
    for (ext, mime) in [
        ("png", "image/png"),
        ("jpg", "image/jpeg"),
        ("webp", "image/webp"),
    ] {
        let p = dir.join(format!("{}.{}", clean, ext));
        if p.is_file() {
            return Some((p, mime));
        }
    }
    None
}

fn save_clipboard_image(
    st: &mut DaemonState,
    bytes: &[u8],
    sender_name: &str,
    raw_file_name: Option<&str>,
) -> Result<ClipboardEntry, String> {
    if bytes.is_empty() {
        return Err("Empty image payload.".into());
    }
    if bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
        return Err("Clipboard image exceeds 10 MB limit.".into());
    }
    let Some((mime, ext)) = sniff_clipboard_image_type(bytes) else {
        return Err("Only PNG, JPEG, or WebP clipboard images are supported.".into());
    };
    let dir = clipboard_images_dir(st);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create clipboard folder: {}", e))?;

    let image_id = format!("img_{}", random_short_code(10));
    let dest = dir.join(format!("{}.{}", image_id, ext));
    fs::write(&dest, bytes).map_err(|e| format!("Failed to save clipboard image: {}", e))?;

    let fname = raw_file_name
        .map(safe_filename)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("clipboard.{}", ext));

    let entry = ClipboardEntry {
        id: format!("clip_{}", random_short_code(8)),
        kind: "image".into(),
        text: String::new(),
        image_id: Some(image_id.clone()),
        mime: Some(mime.to_string()),
        size_bytes: Some(bytes.len() as u64),
        file_name: Some(fname.clone()),
        burn_id: None,
        expires_unix: None,
        burned: false,
        sender_name: sender_name.to_string(),
        created_unix: unix_now(),
    };
    st.clipboard_history.insert(0, entry.clone());
    st.clipboard_seq = st.clipboard_seq.wrapping_add(1);

    // FIFO prune: retain at most MAX_CLIPBOARD_IMAGES_STORED image entries and remove old files
    let mut seen_imgs = 0usize;
    let mut dropped_ids = Vec::new();
    st.clipboard_history.retain(|item| {
        if item.kind == "image" {
            seen_imgs += 1;
            if seen_imgs > MAX_CLIPBOARD_IMAGES_STORED {
                if let Some(ref old_id) = item.image_id {
                    dropped_ids.push(old_id.clone());
                }
                return false;
            }
        }
        true
    });
    for old_id in dropped_ids {
        if let Some((old_path, _)) = find_clipboard_image_path(&dir, &old_id) {
            let _ = fs::remove_file(old_path);
        }
    }
    st.clipboard_history.truncate(25);
    Ok(entry)
}

#[derive(Debug, Clone)]
pub struct PendingClipboardImageUpload {
    pub upload_id: String,
    pub mime: String,
    pub file_name: String,
    pub sender_name: String,
    pub total_size: u64,
    pub chunks: HashMap<u64, Vec<u8>>,
    pub created_unix: u64,
}

impl PairedDevice {
    pub fn public_json(&self, now: u64) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "name": self.name,
            "osLabel": self.os_label,
            "transport": self.transport,
            "verificationCode": self.verification_code,
            "allowClipboard": self.allow_clipboard,
            "autoOpenLinks": self.auto_open_links,
            "allowedFolderIds": self.allowed_folder_ids,
            "pairedUnix": self.paired_unix,
            "lastSeenUnix": self.last_seen_unix,
            "online": now.saturating_sub(self.last_seen_unix) <= DEVICE_ONLINE_TTL_SECS,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferRecord {
    pub id: String,
    pub direction: String, // "sent" | "received"
    pub device_id: String,
    pub device_name: String,
    pub file_name: String,
    pub saved_path: String,
    pub size_bytes: u64,
    pub status: String, // "pending" | "completed"
    pub created_unix: u64,
}

fn default_share_mode() -> String {
    "share".into()
}

pub const BURN_DEFAULT_TTL_SECS: u64 = 5 * 60; // 5 minutes

/// Strict URL guard for Cross-OS Instant Handoff ("Open Link on Device").
/// Allows ONLY `https://` and `http://` URLs with a non-empty host and zero whitespace/control chars.
pub fn validate_handoff_url(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 2048 {
        return Err("Enter a valid http:// or https:// URL (max 2,048 characters).".into());
    }
    if s.chars().any(|c| c.is_whitespace() || (c as u32) < 0x20 || (c as u32) == 0x7f) {
        return Err("URL must not contain spaces or control characters.".into());
    }
    let rest = if let Some(r) = s.strip_prefix("https://").or_else(|| s.strip_prefix("HTTPS://")) {
        r
    } else if let Some(r) = s.strip_prefix("http://").or_else(|| s.strip_prefix("HTTP://")) {
        r
    } else if s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://") {
        &s[8..]
    } else if s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://") {
        &s[7..]
    } else {
        return Err("Only http:// and https:// links are allowed.".into());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("URL must include a valid host name.".into());
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .trim();
    if host.is_empty() {
        return Err("URL must include a valid host name.".into());
    }
    Ok(s.to_string())
}

#[derive(Debug, Clone)]
pub struct BurnSecret {
    pub id: String,
    pub text: String,
    pub sender_name: String,
    pub created_unix: u64,
    pub expires_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandoffItem {
    pub id: String,
    pub url: String,
    pub device_id: String,
    pub sender_name: String,
    pub auto_open: bool,
    pub created_unix: u64,
}

#[derive(Debug, Clone)]
pub struct DropBoxSession {
    pub code: String,
    pub key: [u8; 32],
    pub last_guest_seq: u64,
    pub unlocked: bool,
    pub created_unix: u64,
}

#[derive(Debug, Clone, Default)]
pub struct DaemonStartConfig {
    pub preferred_port: Option<u16>,
    pub enable_tls: bool,
    pub open_browser: bool,
    pub state_dir: Option<PathBuf>,
    pub received_dir: Option<PathBuf>,
    pub device_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OutboundOffer {
    pub offer_id: String,
    pub device_id: String,
    pub file_name: String,
    pub file_path: PathBuf,
    pub size_bytes: u64,
    pub mime: String,
    pub created_unix: u64,
    pub status: String, // "pending" | "delivered" | "burned"
    pub burn_after_read: bool,
    pub delete_file_on_burn: bool,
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
    #[serde(default = "default_share_mode")]
    pub mode: String, // "share" | "drop_box"
    #[serde(default)]
    pub burn_after_read: bool,
    #[serde(default)]
    pub consumed: bool,
    #[serde(default)]
    pub max_upload_bytes: Option<u64>,
    #[serde(default)]
    pub received_bytes: u64,
    #[serde(default)]
    pub relay_phrase: Option<String>,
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
    #[serde(default)]
    pub room_phrase: Option<String>,
    #[serde(default)]
    pub verification_code: Option<String>,
    #[serde(default)]
    pub caller_lan_url: Option<String>,
    pub created_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanPeerSession {
    pub lan_url: String,
    pub device_name: String,
    #[serde(default)]
    pub req_id: String,
    pub status: String, // "pending" | "accepted" | "declined"
    #[serde(default)]
    pub session_token: Option<String>,
    pub updated_unix: u64,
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
    #[serde(default)]
    state_schema_version: u32,
    #[serde(default)]
    paired_devices: Vec<PairedDevice>,
    #[serde(default)]
    transfer_history: Vec<TransferRecord>,
    #[serde(default)]
    clipboard_history: Vec<ClipboardEntry>,
    #[serde(default)]
    tap_token: String,
    #[serde(default)]
    tap_enabled: bool,
    #[serde(default = "default_true")]
    nearby_visible: bool,
    #[serde(default)]
    hooks: Vec<hooks::AutomationHook>,
    #[serde(default)]
    sync_rules: Vec<autosync::SyncRule>,
    #[serde(default)]
    lan_peers: HashMap<String, LanPeerSession>,
    #[serde(default)]
    outbox_packages: Vec<outbox::OutboxPackage>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTransfer {
    pub id: String,
    pub file_name: String,
    pub direction: String, // "incoming" | "outgoing"
    pub device_name: String,
    pub bytes_done: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub transport: String, // "lan_turbo" | "p2p" | "relay" | "drop_box" | "http"
    pub started_ms: u64,
    pub updated_ms: u64,
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[allow(clippy::too_many_arguments)]
fn upsert_active_transfer(
    state: &Arc<Mutex<DaemonState>>,
    id: &str,
    file_name: &str,
    direction: &str,
    device_name: &str,
    bytes_done: u64,
    total_bytes: u64,
    transport: &str,
) {
    let now_ms = unix_now_ms();
    let mut st = state.lock().unwrap();
    st.active_transfers.retain(|_, t| now_ms.saturating_sub(t.updated_ms) < 30_000);
    let entry = st
        .active_transfers
        .entry(id.to_string())
        .or_insert_with(|| ActiveTransfer {
            id: id.to_string(),
            file_name: file_name.to_string(),
            direction: direction.to_string(),
            device_name: device_name.to_string(),
            bytes_done: 0,
            total_bytes,
            speed_bps: 0,
            transport: transport.to_string(),
            started_ms: now_ms,
            updated_ms: now_ms,
        });
    if !file_name.is_empty() {
        entry.file_name = file_name.to_string();
    }
    if total_bytes > 0 {
        entry.total_bytes = total_bytes;
    }
    if !device_name.is_empty() {
        entry.device_name = device_name.to_string();
    }
    entry.transport = transport.to_string();
    entry.bytes_done = entry.bytes_done.max(bytes_done);
    let elapsed_ms = now_ms.saturating_sub(entry.started_ms).max(100);
    entry.speed_bps = entry.bytes_done.saturating_mul(1000) / elapsed_ms;
    entry.updated_ms = now_ms;
}

fn handle_device_online_outbox(st: &mut DaemonState, dev_id: &str, dev_name: &str, now: u64, force_recheck: bool) -> bool {
    let staged_dir = st.received_dir.join(".blueink-outbox");
    let mut alerted = 0usize;
    let mut auto_sent = 0usize;
    let mut changed = false;
    let sender_name = st.identity.device_name.clone();
    let mut new_offers: Vec<OutboundOffer> = Vec::new();
    let mut new_history: Vec<TransferRecord> = Vec::new();
    let mut new_handoffs: Vec<HandoffItem> = Vec::new();

    for pkg in &mut st.outbox_packages {
        if pkg.target_device_id.as_deref() != Some(dev_id) || pkg.status != "waiting" {
            continue;
        }
        if !force_recheck && now.saturating_sub(pkg.last_notified_unix) <= 60 {
            continue;
        }
        if pkg.storage_mode == "local" && pkg.release_policy == "auto_deliver" {
            outbox::refresh_outbox_integrity(pkg);
            let mut pkg_sent = 0usize;
            for it in &mut pkg.items {
                if it.status == "sent" || it.status == "skipped" || it.status == "missing" {
                    continue;
                }
                match it.kind.as_str() {
                    "url" => {
                        if let Some(ref u) = it.url {
                            new_handoffs.push(HandoffItem {
                                id: format!("ho_{}", random_short_code(8)),
                                url: u.clone(),
                                device_id: dev_id.to_string(),
                                sender_name: sender_name.clone(),
                                auto_open: false,
                                created_unix: now,
                            });
                            it.status = "sent".into();
                            pkg_sent += 1;
                        }
                    }
                    "file" | "folder" => {
                        if let Some(ref sp) = it.source_path {
                            let pb = PathBuf::from(sp);
                            if !pb.exists() {
                                it.status = "missing".into();
                                continue;
                            }
                            let (offer_path, offer_name, offer_size, offer_mime, is_temp) = if pb.is_dir() {
                                let oid = format!("off_{}", random_short_code(10));
                                let zn = format!("{}.zip", safe_filename(&it.name));
                                let zp = staged_dir.join(format!("{}_{}", oid, zn));
                                let _ = fs::create_dir_all(&staged_dir);
                                match create_folder_zip_file(&pb, &zp) {
                                    Ok(sz) => (zp, zn, sz, "application/zip".into(), true),
                                    Err(_) => {
                                        it.status = "missing".into();
                                        continue;
                                    }
                                }
                            } else {
                                let sz = pb.metadata().map(|m| m.len()).unwrap_or(it.size_bytes);
                                let mime = guess_mime(&pb).to_string();
                                (pb, it.name.clone(), sz, mime, false)
                            };
                            let offer_id = format!("off_{}", random_short_code(10));
                            new_offers.push(OutboundOffer {
                                offer_id: offer_id.clone(),
                                device_id: dev_id.to_string(),
                                file_name: offer_name.clone(),
                                file_path: offer_path,
                                size_bytes: offer_size,
                                mime: offer_mime,
                                created_unix: now,
                                status: "pending".into(),
                                burn_after_read: pkg.burn_after_read,
                                delete_file_on_burn: is_temp,
                            });
                            new_history.push(TransferRecord {
                                id: offer_id,
                                direction: "sent".into(),
                                device_id: dev_id.to_string(),
                                device_name: dev_name.to_string(),
                                file_name: offer_name,
                                saved_path: sp.clone(),
                                size_bytes: offer_size,
                                status: "pending".into(),
                                created_unix: now,
                            });
                            it.status = "sent".into();
                            pkg_sent += 1;
                        }
                    }
                    _ => {}
                }
            }
            if pkg_sent > 0 {
                pkg.status = "completed".into();
                pkg.last_notified_unix = now;
                auto_sent += pkg_sent;
                changed = true;
            }
        } else {
            pkg.status = "ready_for_approval".into();
            pkg.last_notified_unix = now;
            alerted += pkg.items.iter().filter(|i| i.status != "sent" && i.status != "skipped").count();
            changed = true;
        }
    }
    if !new_offers.is_empty() {
        st.outbound_offers.extend(new_offers);
    }
    for h in new_history.into_iter().rev() {
        st.transfer_history.insert(0, h);
    }
    st.transfer_history.truncate(120);
    for ho in new_handoffs.into_iter().rev() {
        st.outbound_handoffs.insert(0, ho);
    }
    if auto_sent > 0 {
        st.notification_seq = st.notification_seq.wrapping_add(1);
        st.last_notification = Some((
            "Sending queued items".into(),
            format!("Delivering {} item(s) to {}", auto_sent, dev_name),
        ));
    } else if alerted > 0 {
        st.notification_seq = st.notification_seq.wrapping_add(1);
        st.last_notification = Some((
            format!("{} is back online", dev_name),
            format!("{} queued item(s) ready — tap to choose what to send", alerted),
        ));
    }
    changed
}

fn finish_active_transfer(state: &Arc<Mutex<DaemonState>>, id: &str) {
    let mut st = state.lock().unwrap();
    st.active_transfers.remove(id);
}

fn is_precompressed_ext(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v"
            | "jpg" | "jpeg" | "png" | "webp" | "heic" | "heif" | "gif" | "avif"
            | "mp3" | "aac" | "m4a" | "ogg" | "opus" | "flac"
            | "zip" | "gz" | "bz2" | "xz" | "zst" | "7z" | "rar"
            | "pdf" | "apk" | "dmg" | "deb" | "rpm" | "woff" | "woff2"
    )
}

fn smart_zip_options(path: &Path) -> SimpleFileOptions {
    if is_precompressed_ext(path) {
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
    } else {
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(1))
    }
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
    pub received_dir: PathBuf,
    pub paired_devices: Vec<PairedDevice>,
    pub lan_peers: HashMap<String, LanPeerSession>,
    pub outbound_offers: Vec<OutboundOffer>,
    pub transfer_history: Vec<TransferRecord>,
    pub notification_seq: u64,
    pub last_notification: Option<(String, String)>,
    pub clipboard: String,
    pub clipboard_seq: u64,
    pub clipboard_history: Vec<ClipboardEntry>,
    pub pending_clip_uploads: HashMap<String, PendingClipboardImageUpload>,
    pub tap_token: String,
    pub tap_enabled: bool,
    pub tap_host_secret: Option<String>,
    pub tap_connected: bool,
    pub tap_last_error: Option<String>,
    pub nearby_visible: bool,
    pub last_nearby_ping_unix: u64,
    pub rtc_inbox: VecDeque<serde_json::Value>,
    pub burn_secrets: HashMap<String, BurnSecret>,
    pub outbound_handoffs: Vec<HandoffItem>,
    pub incoming_handoffs: Vec<HandoffItem>,
    pub drop_relay_secrets: HashMap<String, String>,
    pub drop_sessions: HashMap<String, DropBoxSession>,
    pub active_transfers: HashMap<String, ActiveTransfer>,
    pub turbo_handles: HashMap<String, TurboFileHandle>,
    pub hooks: Vec<hooks::AutomationHook>,
    pub sync_rules: Vec<autosync::SyncRule>,
    pub outbox_packages: Vec<outbox::OutboxPackage>,
    pub pickup_sessions: HashMap<String, PickupRelaySession>,
    pub ble: ble_proximity::BleState,
    pub timeline: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PickupRelaySession {
    pub package_id: String,
    pub pickup_code: String,
    pub key: [u8; 32],
    pub last_guest_seq: u64,
    pub device_name: String,
    pub os_label: String,
    pub verification_code: String,
    pub guest_pub_hex: String,
    pub created_unix: u64,
}

type TurboFileHandle = (Arc<Mutex<File>>, u64);

fn tap_link_json(st: &DaemonState) -> serde_json::Value {
    serde_json::json!({
        "enabled": st.tap_enabled,
        "connected": st.tap_connected,
        "token": st.tap_token,
        "url": format!("{}?code={}", relay::guest_connect_base_url(), st.tap_token),
        "lastError": st.tap_last_error,
    })
}

/// Re-scans physical Wi-Fi / USB-tether / Ethernet adapters and updates daemon state,
/// discovery beacon URL, and mDNS announcement immediately if the active IP changed.
pub fn refresh_network_if_changed(state: &Arc<Mutex<DaemonState>>) -> Option<String> {
    let preferred = state.lock().unwrap().selected_adapter_ip.clone();
    let best_ip = pick_best_lan_ip(preferred.as_deref());
    let mut st = state.lock().unwrap();
    if best_ip == st.lan_ip {
        return None;
    }
    let old_ip = st.lan_ip.clone();
    st.lan_ip = best_ip.clone();
    let new_lan_url = lan_origin(&st);
    if let Ok(mut d) = st.discovery_dyn.lock() {
        d.lan_url = new_lan_url;
    }
    let phrase = st.local_phrase.clone();
    if let Some(ref mut mdns) = st.mdns {
        mdns.register(&phrase, &best_ip);
    }
    st.timeline
        .insert(0, format!("Network updated: {} → {}", old_ip, best_ip));
    st.timeline.truncate(20);
    Some(best_ip)
}

/// Strict SSRF guard for 1-click "Nearby on this Wi-Fi" peer pairing.
/// Permits only `http://`/`https://` targeting RFC1918 private LAN IPs, `127.0.0.1`, `localhost`, or `*.local`.
pub fn is_safe_lan_peer_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let rest = if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
        return false;
    }
    let host = authority
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(authority)
        .trim()
        .to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    if host == "localhost" || host == "127.0.0.1" || host.ends_with(".local") {
        return true;
    }
    let Ok(ip) = host.parse::<std::net::Ipv4Addr>() else {
        return false;
    };
    let o = ip.octets();
    o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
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

    pub fn push_local_clipboard_text(&self, text: &str) -> [u8; 32] {
        let hash: [u8; 32] = blake3::hash(text.as_bytes()).into();
        let mut st = self.state.lock().unwrap();
        let sender = st.identity.device_name.clone();
        push_clipboard_entry(&mut st, text, &sender);
        st.crdt.set("clipboard", text, unix_now() * 1000, &sender);
        st.timeline
            .insert(0, format!("Clipboard auto-synced ({} chars)", text.chars().count()));
        st.timeline.truncate(20);
        persist_state(&st);
        hash
    }

    pub fn push_local_clipboard_image(&self, img_bytes: &[u8], file_name: &str) -> Result<[u8; 32], String> {
        let hash: [u8; 32] = blake3::hash(img_bytes).into();
        let mut st = self.state.lock().unwrap();
        let sender = st.identity.device_name.clone();
        save_clipboard_image(&mut st, img_bytes, &sender, Some(file_name))?;
        st.timeline.insert(0, "Screenshot auto-synced to clipboard".into());
        st.timeline.truncate(20);
        persist_state(&st);
        Ok(hash)
    }

    pub fn latest_clipboard_hash(&self) -> Option<[u8; 32]> {
        let st = self.state.lock().unwrap();
        if let Some(top) = st.clipboard_history.first() {
            if top.kind == "image" {
                if let Some(ref img_id) = top.image_id {
                    if let Some((path, _)) = find_clipboard_image_path(&clipboard_images_dir(&st), img_id) {
                        if let Ok(bytes) = fs::read(path) {
                            return Some(blake3::hash(&bytes).into());
                        }
                    }
                }
            } else if !top.text.is_empty() {
                return Some(blake3::hash(top.text.as_bytes()).into());
            }
        }
        if !st.clipboard.is_empty() {
            return Some(blake3::hash(st.clipboard.as_bytes()).into());
        }
        None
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

/// Safe default folder for incoming files sent from connected devices.
/// Kept completely separate from user folders like Downloads or Documents.
pub fn default_received_dir() -> PathBuf {
    if let Ok(custom) = env::var("BLUEINK_RECEIVED_DIR") {
        let p = PathBuf::from(custom);
        let _ = fs::create_dir_all(&p);
        if p.is_dir() {
            return p;
        }
    }
    let dir = user_home_dir().join("BlueInk Received");
    let _ = fs::create_dir_all(&dir);
    if dir.is_dir() {
        return dir;
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Safe default internal folder when no custom directory is supplied.
pub fn default_shared_dir() -> PathBuf {
    if let Ok(custom) = env::var("BLUEINK_DIR") {
        let p = PathBuf::from(custom);
        if p.is_dir() {
            return p;
        }
    }
    default_received_dir()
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
        state_schema_version: STATE_SCHEMA_VERSION,
        paired_devices: st.paired_devices.clone(),
        transfer_history: st.transfer_history.iter().take(120).cloned().collect(),
        clipboard_history: st.clipboard_history.iter().take(25).cloned().collect(),
        tap_token: st.tap_token.clone(),
        tap_enabled: st.tap_enabled,
        nearby_visible: st.nearby_visible,
        hooks: st.hooks.clone(),
        sync_rules: st.sync_rules.clone(),
        lan_peers: st.lan_peers.clone(),
        outbox_packages: st.outbox_packages.iter().take(120).cloned().collect(),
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
        mut paired_devices,
        transfer_history,
        clipboard_history,
        raw_tap_token,
        tap_enabled,
        nearby_visible,
        hooks_loaded,
        sync_rules_loaded,
        lan_peers_loaded,
        mut outbox_loaded,
        restored,
    ) = match loaded {
        Some(p) => {
            let id = hex_to_32_bytes(&p.identity_secret_hex)
                .map(|secret| DeviceIdentity::from_secret_bytes(&host_name, secret))
                .unwrap_or_else(|| DeviceIdentity::generate(&host_name));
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
            // Schema v2 migration: clear only legacy (< 2) auto-exposed Downloads / Documents folders
            // and anonymous session hashes. Upgrading v2 -> v3 preserves user folders & dedupes devices.
            if p.state_schema_version < 2 {
                (
                    id,
                    HashSet::new(),
                    fallback_root_dir,
                    String::new(),
                    lp,
                    ap,
                    ru,
                    p.selected_adapter_ip,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    p.tap_token,
                    false,
                    true,
                    p.hooks,
                    p.sync_rules,
                    p.lan_peers,
                    Vec::new(),
                    true,
                )
            } else {
                (
                    id,
                    p.session_hashes,
                    fallback_root_dir,
                    p.clipboard,
                    lp,
                    ap,
                    ru,
                    p.selected_adapter_ip,
                    p.spaces,
                    p.share_links,
                    p.paired_devices,
                    p.transfer_history,
                    p.clipboard_history,
                    p.tap_token,
                    p.tap_enabled,
                    p.nearby_visible,
                    p.hooks,
                    p.sync_rules,
                    p.lan_peers,
                    p.outbox_packages,
                    true,
                )
            }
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
                Vec::new(),
                Vec::new(),
                Vec::new(),
                String::new(),
                false,
                true,
                Vec::new(),
                Vec::new(),
                HashMap::new(),
                Vec::new(),
                false,
            )
        }
    };

    let tap_token = if raw_tap_token.trim().starts_with("tap-") && raw_tap_token.trim().len() >= 10 {
        raw_tap_token.trim().to_string()
    } else {
        format!("tap-{}", random_short_code(10))
    };

    // Deduplicate any legacy duplicate devices on startup/load
    dedupe_paired_devices(&mut paired_devices);
    outbox::prune_expired_outbox(&mut outbox_loaded);
    for pkg in &mut outbox_loaded {
        outbox::refresh_outbox_integrity(pkg);
    }

    // Keep only folders that still exist on disk — ZERO folders are auto-exposed by default!
    spaces.retain(|s| Path::new(&s.root_path).is_dir());
    let received_dir = if env::var("BLUEINK_DIR").is_ok() {
        let _ = fs::create_dir_all(&root_dir);
        root_dir.clone()
    } else {
        default_received_dir()
    };
    prune_stale_part_files(&received_dir, unix_now());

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
        received_dir.clone(),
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
        relay_code: None,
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
        received_dir,
        paired_devices,
        lan_peers: lan_peers_loaded,
        outbound_offers: Vec::new(),
        transfer_history,
        notification_seq: 0,
        last_notification: None,
        clipboard: final_clip,
        clipboard_seq: 1,
        clipboard_history,
        pending_clip_uploads: HashMap::new(),
        tap_token,
        tap_enabled,
        tap_host_secret: None,
        tap_connected: false,
        tap_last_error: None,
        nearby_visible,
        last_nearby_ping_unix: 0,
        rtc_inbox: VecDeque::new(),
        burn_secrets: HashMap::new(),
        outbound_handoffs: Vec::new(),
        incoming_handoffs: Vec::new(),
        drop_relay_secrets: HashMap::new(),
        drop_sessions: HashMap::new(),
        active_transfers: HashMap::new(),
        turbo_handles: HashMap::new(),
        hooks: hooks_loaded,
        sync_rules: sync_rules_loaded,
        outbox_packages: outbox_loaded,
        pickup_sessions: HashMap::new(),
        ble: ble_proximity::BleState::default(),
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

fn extract_auth_token(head: &HttpHead, cookie_hdr: &str) -> Option<String> {
    if let Some(tok) = head.header("x-blueink-device-token") {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    extract_cookie(cookie_hdr, "blueink_session")
}

fn is_authorized(is_local: bool, head: &HttpHead, cookie_hdr: &str, st: &DaemonState) -> bool {
    if is_local {
        return true;
    }
    extract_auth_token(head, cookie_hdr)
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
        .find(|l| l.code == *code && !l.consumed && l.expires_unix.map(|e| e > now).unwrap_or(true))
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
        "Access-Control-Allow-Origin: {}\r\nAccess-Control-Allow-Credentials: true\r\nAccess-Control-Allow-Methods: GET, POST, PATCH, PUT, DELETE, HEAD, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Range, X-Requested-With, X-BlueInk-Device-Token\r\nVary: Origin\r\n",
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
    let candidates: Vec<String> = if clean.is_empty() || clean == "guest" || clean.starts_with("s/") || clean.starts_with("drop/") {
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

pub fn create_folder_zip_file(src_dir: &Path, out_zip: &Path) -> Result<u64, String> {
    if let Some(parent) = out_zip.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let out_file = File::create(out_zip).map_err(|e| e.to_string())?;
    let mut zip_w = zip::ZipWriter::new(std::io::BufWriter::with_capacity(1024 * 1024, out_file));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut running = 0u64;
    let res = collect_zip_dir_to_file_buf(&mut zip_w, src_dir, src_dir, opts, 512 * 1024 * 1024, &mut running);
    if let Err(err) = res {
        let _ = zip_w.finish();
        let _ = fs::remove_file(out_zip);
        return Err(err);
    }
    zip_w.finish().map_err(|e| e.to_string())?;
    Ok(fs::metadata(out_zip).map(|m| m.len()).unwrap_or(0))
}

fn collect_zip_dir_to_file_buf<W: Write + Seek>(
    zip_w: &mut zip::ZipWriter<W>,
    root: &Path,
    current: &Path,
    dir_opts: SimpleFileOptions,
    bytes_cap: u64,
    running: &mut u64,
) -> Result<(), String> {
    let entries = fs::read_dir(current).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1024 * 1024];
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
            let _ = zip_w.add_directory(format!("{}/", rel), dir_opts);
            collect_zip_dir_to_file_buf(zip_w, root, &p, dir_opts, bytes_cap, running)?;
        } else if p.is_file() {
            let sz = p.metadata().map(|m| m.len()).unwrap_or(0);
            if *running + sz > bytes_cap {
                return Err("Folder exceeds streaming ZIP cap (512 MiB)".into());
            }
            let file_opts = smart_zip_options(&p);
            zip_w.start_file(&rel, file_opts).map_err(|e| e.to_string())?;
            let mut f = File::open(&p).map_err(|e| e.to_string())?;
            loop {
                let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                zip_w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            }
            *running += sz;
        }
    }
    Ok(())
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
            let file_opts = smart_zip_options(&p);
            zip_w.start_file(&rel, file_opts).map_err(|e| e.to_string())?;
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
                    .find(|l| l.code == code)
                else {
                    write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "This share link has expired or been revoked." }), &cors);
                    return;
                };
                if link.consumed {
                    write_json(&mut stream, "410 Gone", &serde_json::json!({ "ok": false, "burned": true, "error": "This one-time link has already been opened and burned." }), &cors);
                    return;
                }
                if !link.expires_unix.map(|e| e > now).unwrap_or(true) {
                    write_json(&mut stream, "410 Gone", &serde_json::json!({ "ok": false, "error": "This share link has expired." }), &cors);
                    return;
                }
                let space_name = st
                    .spaces
                    .iter()
                    .find(|s| s.id == link.space_id)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "Shared Item".into());
                let drop_url = link.relay_phrase.as_ref().map(|_| format!("{}/drop/{}", relay::guest_connect_base_url(), link.code));
                let resp = serde_json::json!({
                    "ok": true,
                    "code": link.code,
                    "mode": link.mode,
                    "burnAfterRead": link.burn_after_read,
                    "maxUploadBytes": link.max_upload_bytes,
                    "receivedBytes": link.received_bytes,
                    "dropUrl": drop_url,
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
                    .find(|l| l.code == code)
                    .cloned()
                else {
                    write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Share link not found or expired." }), &cors);
                    return;
                };
                if link.consumed {
                    write_json(&mut stream, "410 Gone", &serde_json::json!({ "ok": false, "burned": true, "error": "This one-time link has already been burned." }), &cors);
                    return;
                }
                if !link.expires_unix.map(|e| e > now).unwrap_or(true) {
                    write_json(&mut stream, "410 Gone", &serde_json::json!({ "ok": false, "error": "Share link has expired." }), &cors);
                    return;
                }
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
                    &serde_json::json!({ "ok": true, "mode": link.mode, "burnAfterRead": link.burn_after_read, "spaceId": link.space_id, "relPath": link.rel_path, "permission": link.permission }),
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
        let caller_lan_url = v["lanUrl"]
            .as_str()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| is_safe_lan_peer_url(s));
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
            room_phrase: None,
            verification_code: None,
            caller_lan_url,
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
                write_json(
                    &mut stream,
                    "200 OK",
                    &serde_json::json!({
                        "ok": true,
                        "status": "accepted",
                        "deviceToken": tok,
                        "deviceName": st.identity.device_name,
                    }),
                    &hdr,
                );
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
            let sid_hash = hash_session_token(&sid);
            st.session_hashes.insert(sid_hash.clone());
            let dev_name = v["deviceName"]
                .as_str()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("Paired Device")
                .to_string();
            let os_label = v["osLabel"]
                .as_str()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("mobile")
                .to_string();
            if let Some(idx) = st.paired_devices.iter().position(|d| {
                d.name.trim().eq_ignore_ascii_case(dev_name.trim())
                    && d.os_label.trim().eq_ignore_ascii_case(os_label.trim())
                    && d.transport.eq_ignore_ascii_case("lan")
            }) {
                let old_h = st.paired_devices[idx].session_token_hash.replace(sid_hash);
                if let Some(oh) = old_h {
                    st.session_hashes.remove(&oh);
                }
                st.paired_devices[idx].last_seen_unix = now;
            } else {
                st.paired_devices.push(PairedDevice {
                    id: format!("dev_{}", random_short_code(8)),
                    name: dev_name.clone(),
                    os_label,
                    transport: "lan".into(),
                    guest_pub_hex: None,
                    session_token_hash: Some(sid_hash),
                    relay_session_id: None,
                    verification_code: None,
                    allow_clipboard: true,
                    auto_open_links: false,
                    allowed_folder_ids: Vec::new(),
                    paired_unix: now,
                    last_seen_unix: now,
                });
            }
            st.failed_pin_attempts.remove(&peer_ip);
            st.timeline.insert(0, format!("{} paired via 6-digit PIN", dev_name));
            st.timeline.truncate(20);
            persist_state(&st);
            let secure = if st.tls_enabled { "; Secure" } else { "" };
            let hdr = format!(
                "Set-Cookie: blueink_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000{}\r\n{}",
                sid, secure, cors
            );
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({
                    "ok": true,
                    "status": "accepted",
                    "deviceToken": sid,
                    "deviceName": st.identity.device_name,
                }),
                &hdr,
            );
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

    // Host-only QR Code SVG (default encodes unified 6-digit pairing link; ?mode=lan encodes direct Wi-Fi link)
    if head.method == "GET" && path_only == "/api/qr.svg" {
        let mode = query_param(&head.full_path, "mode").unwrap_or_default();
        let st = state.lock().unwrap();
        if !is_local {
            write_http_bytes(&mut stream, "403 Forbidden", "text/plain", b"QR code is only shown on the host PC", &cors);
            return;
        }
        let pair_url = if mode == "lan" {
            format!("{}?pair={}", lan_origin(&st), st.pair_token)
        } else {
            format!("{}?code={}", relay::guest_connect_base_url(), st.pair_pin)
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
        is_authorized(is_local, &head, &cookie_hdr, &st)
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
                        "verificationCode": r.verification_code,
                        "callerLanUrl": r.caller_lan_url,
                        "source": r.source,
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
                if entry.source == "relay_tap" {
                    Some((
                        st.anywhere.relay_url.clone(),
                        entry.room_phrase.clone().unwrap_or_else(|| st.tap_token.clone()),
                        st.tap_host_secret.clone().unwrap_or_default(),
                        entry.guest_pub_hex.clone(),
                        entry.device_name.clone(),
                        entry.os_label.clone(),
                    ))
                } else if entry.source == "relay" {
                    Some((
                        st.anywhere.relay_url.clone(),
                        entry.room_phrase.clone().unwrap_or_else(|| st.anywhere.phrase.clone()),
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
                if accept {
                    hooks::fire_hooks_async(&state, hooks::HookEventPayload {
                        event: "on_pair".into(),
                        file_name: String::new(),
                        saved_path: String::new(),
                        size_bytes: 0,
                        device_name: dev_name.clone(),
                        drop_code: String::new(),
                    });
                }
                let mut st = state.lock().unwrap();
                if let Some(entry) = st.pending_requests.iter_mut().find(|r| r.req_id == req_id) {
                    entry.status = if accept { "accepted".into() } else { "declined".into() };
                }
                if accept {
                    let now = unix_now();
                    let guest_hex_norm = guest_pub_opt
                        .as_deref()
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| s.len() >= 16);
                    let mut derived_vcode: Option<String> = None;
                    if let Some(ref guest_hex) = guest_hex_norm {
                        if let Some(guest_pub) = parse_public_key_hex(guest_hex) {
                            let key = st.anywhere.keypair.derive_session_key(&guest_pub, &phrase);
                            derived_vcode = Some(derive_verification_code(&key));
                            st.anywhere.active_sessions.insert(
                                req_id.clone(),
                                AnywhereSession {
                                    key,
                                    last_guest_seq: 0,
                                    device_name: dev_name.clone(),
                                    os_label: os_label.clone(),
                                    phrase: phrase.clone(),
                                },
                            );
                        }
                    }
                    // Deduplicate: update matching device in-place, preserving user rename, clipboard, and folder ACLs
                    let match_idx = st.paired_devices.iter().position(|d| {
                        if let (Some(a), Some(b)) = (
                            d.guest_pub_hex.as_deref().map(|s| s.trim().to_ascii_lowercase()).filter(|s| s.len() >= 16),
                            guest_hex_norm.as_deref(),
                        ) {
                            if a.as_str() == b {
                                return true;
                            }
                        }
                        d.name.trim().eq_ignore_ascii_case(dev_name.trim())
                            && d.os_label.trim().eq_ignore_ascii_case(os_label.trim())
                            && d.transport.eq_ignore_ascii_case("relay")
                    });
                    let dev_json = if let Some(idx) = match_idx {
                        let old_rsid = st.paired_devices[idx].relay_session_id.take();
                        if let Some(old_id) = old_rsid {
                            if old_id != req_id {
                                st.anywhere.active_sessions.remove(&old_id);
                            }
                        }
                        let existing = &mut st.paired_devices[idx];
                        existing.relay_session_id = Some(req_id.clone());
                        if derived_vcode.is_some() {
                            existing.verification_code = derived_vcode.clone();
                        }
                        if guest_hex_norm.is_some() {
                            existing.guest_pub_hex = guest_hex_norm.clone();
                        }
                        let was_offline = now.saturating_sub(existing.last_seen_unix) > DEVICE_ONLINE_TTL_SECS;
                        existing.last_seen_unix = now;
                        let pj = existing.public_json(now);
                        let eid = existing.id.clone();
                        let ename = existing.name.clone();
                        if was_offline {
                            handle_device_online_outbox(&mut st, &eid, &ename, now, true);
                        }
                        pj
                    } else {
                        let dev = PairedDevice {
                            id: format!("dev_{}", random_short_code(8)),
                            name: dev_name.clone(),
                            os_label,
                            transport: "relay".into(),
                            guest_pub_hex: guest_hex_norm,
                            session_token_hash: None,
                            relay_session_id: Some(req_id.clone()),
                            verification_code: derived_vcode,
                            allow_clipboard: true,
                            auto_open_links: false,
                            allowed_folder_ids: Vec::new(),
                            paired_unix: now,
                            last_seen_unix: now,
                        };
                        let j = dev.public_json(now);
                        st.paired_devices.push(dev);
                        j
                    };
                    st.timeline.insert(0, format!("Connected to {}", dev_name));
                    st.timeline.truncate(20);
                    persist_state(&st);
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": "accepted", "device": dev_json }), &cors);
                    return;
                } else {
                    st.timeline.insert(0, format!("Declined connection from {}", dev_name));
                    st.timeline.truncate(20);
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": "declined" }), &cors);
                    return;
                }
            }

            let mut st = state.lock().unwrap();
            let Some(entry) = st.pending_requests.iter_mut().find(|r| r.req_id == req_id) else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Request not found" }), &cors);
                return;
            };
            let dev_name = entry.device_name.clone();
            let os_label = entry.os_label.clone();
            if accept {
                let now = unix_now();
                let tok = random_hex(24);
                let tok_hash = hash_session_token(&tok);
                entry.status = "accepted".into();
                entry.issued_session_token = Some(tok);
                st.session_hashes.insert(tok_hash.clone());
                let lan_match_idx = st.paired_devices.iter().position(|d| {
                    d.name.trim().eq_ignore_ascii_case(dev_name.trim())
                        && d.os_label.trim().eq_ignore_ascii_case(os_label.trim())
                        && d.transport.eq_ignore_ascii_case("lan")
                });
                let dev_json = if let Some(idx) = lan_match_idx {
                    let old_hash_opt = st.paired_devices[idx].session_token_hash.replace(tok_hash.clone());
                    if let Some(old_h) = old_hash_opt {
                        st.session_hashes.remove(&old_h);
                    }
                    let was_offline = now.saturating_sub(st.paired_devices[idx].last_seen_unix) > DEVICE_ONLINE_TTL_SECS;
                    st.paired_devices[idx].last_seen_unix = now;
                    let eid = st.paired_devices[idx].id.clone();
                    let ename = st.paired_devices[idx].name.clone();
                    if was_offline {
                        handle_device_online_outbox(&mut st, &eid, &ename, now, true);
                    }
                    st.paired_devices[idx].public_json(now)
                } else {
                    let dev = PairedDevice {
                        id: format!("dev_{}", random_short_code(8)),
                        name: dev_name.clone(),
                        os_label,
                        transport: "lan".into(),
                        guest_pub_hex: None,
                        session_token_hash: Some(tok_hash),
                        relay_session_id: None,
                        verification_code: None,
                        allow_clipboard: true,
                        auto_open_links: false,
                        allowed_folder_ids: Vec::new(),
                        paired_unix: now,
                        last_seen_unix: now,
                    };
                    let j = dev.public_json(now);
                    st.paired_devices.push(dev);
                    j
                };
                st.timeline.insert(0, format!("Connected to {}", dev_name));
                st.timeline.truncate(20);
                persist_state(&st);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": "accepted", "device": dev_json }), &cors);
            } else {
                entry.status = "declined".into();
                st.timeline.insert(0, format!("Declined connection from {}", dev_name));
                st.timeline.truncate(20);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": "declined" }), &cors);
            }
        }
        ("POST", "/api/pair/session/start") if is_local => {
            let (pin, relay_url, pub_hex, dev_name, os_lbl, lan_url) = {
                let mut st = state.lock().unwrap();
                let pin = random_6_digit_pin();
                let phrase = format!("pair-{}", pin);
                st.pair_pin = pin.clone();
                st.anywhere.phrase = phrase;
                st.anywhere.enabled = true;
                (
                    pin,
                    st.anywhere.relay_url.clone(),
                    st.anywhere.keypair.public_hex(),
                    st.identity.device_name.clone(),
                    current_os_label().to_string(),
                    lan_origin(&st),
                )
            };
            let phrase = format!("pair-{}", pin);
            let reg_res = relay_register_room(&relay_url, &phrase, &pub_hex, &dev_name, &os_lbl);
            let mut st = state.lock().unwrap();
            let (connected, last_error) = match reg_res {
                Ok(secret) => {
                    st.anywhere.host_secret = Some(secret);
                    st.anywhere.connected = true;
                    st.anywhere.last_error = None;
                    if let Ok(mut d) = st.discovery_dyn.lock() {
                        d.relay_code = Some(pin.clone());
                    }
                    (true, serde_json::Value::Null)
                }
                Err(err) => {
                    st.anywhere.host_secret = None;
                    st.anywhere.connected = false;
                    st.anywhere.last_error = Some(err.clone());
                    if let Ok(mut d) = st.discovery_dyn.lock() {
                        d.relay_code = None;
                    }
                    (false, serde_json::Value::String(err))
                }
            };
            let connect_url = format!("{}?code={}", relay::guest_connect_base_url(), pin);
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({
                    "ok": true,
                    "code": pin,
                    "connectUrl": connect_url,
                    "lanUrl": lan_url,
                    "connected": connected,
                    "lastError": last_error,
                }),
                &cors,
            );
        }
        ("POST", "/api/tap-link") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let (enable, relay_url, token, pub_hex, dev_name, os_lbl) = {
                let st = state.lock().unwrap();
                let en = v["enabled"].as_bool().unwrap_or(!st.tap_enabled);
                (
                    en,
                    st.anywhere.relay_url.clone(),
                    st.tap_token.clone(),
                    st.anywhere.keypair.public_hex(),
                    st.identity.device_name.clone(),
                    current_os_label().to_string(),
                )
            };
            if enable {
                let reg_res = relay_register_room(&relay_url, &token, &pub_hex, &dev_name, &os_lbl);
                let mut st = state.lock().unwrap();
                st.tap_enabled = true;
                match reg_res {
                    Ok(secret) => {
                        st.tap_host_secret = Some(secret);
                        st.tap_connected = true;
                        st.tap_last_error = None;
                    }
                    Err(err) => {
                        st.tap_host_secret = None;
                        st.tap_connected = false;
                        st.tap_last_error = Some(err);
                    }
                }
                persist_state(&st);
                let info = tap_link_json(&st);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "tapLink": info }), &cors);
            } else {
                let mut st = state.lock().unwrap();
                st.tap_enabled = false;
                st.tap_host_secret = None;
                st.tap_connected = false;
                st.tap_last_error = None;
                persist_state(&st);
                let info = tap_link_json(&st);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "tapLink": info }), &cors);
            }
        }
        ("POST", "/api/tap-link/rotate") if is_local => {
            let (is_en, relay_url, new_token, pub_hex, dev_name, os_lbl) = {
                let mut st = state.lock().unwrap();
                let tok = format!("tap-{}", random_short_code(10));
                st.tap_token = tok.clone();
                st.tap_host_secret = None;
                st.tap_connected = false;
                st.tap_last_error = None;
                persist_state(&st);
                (
                    st.tap_enabled,
                    st.anywhere.relay_url.clone(),
                    tok,
                    st.anywhere.keypair.public_hex(),
                    st.identity.device_name.clone(),
                    current_os_label().to_string(),
                )
            };
            if is_en {
                let reg_res = relay_register_room(&relay_url, &new_token, &pub_hex, &dev_name, &os_lbl);
                let mut st = state.lock().unwrap();
                match reg_res {
                    Ok(secret) => {
                        st.tap_host_secret = Some(secret);
                        st.tap_connected = true;
                        st.tap_last_error = None;
                    }
                    Err(err) => {
                        st.tap_last_error = Some(err);
                    }
                }
                let info = tap_link_json(&st);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "tapLink": info }), &cors);
            } else {
                let st = state.lock().unwrap();
                let info = tap_link_json(&st);
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "tapLink": info }), &cors);
            }
        }
        ("POST", "/api/peers/connect") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let raw_url = v["lanUrl"].as_str().unwrap_or("").trim().trim_end_matches('/').to_string();
            let peer_name_hint = v["peerName"].as_str().unwrap_or("").trim().to_string();
            let peer_os_hint = v["osLabel"].as_str().unwrap_or("").trim().to_string();
            if !is_safe_lan_peer_url(&raw_url) {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Only local Wi-Fi peer addresses are allowed." }), &cors);
                return;
            }
            let (dev_name, my_lan_url) = {
                let st = state.lock().unwrap();
                (st.identity.device_name.clone(), lan_origin(&st))
            };
            let target = format!("{}/api/pair/request", raw_url);
            match relay::http_json_request_with_headers(
                "POST",
                &target,
                &[],
                Some(&serde_json::json!({
                    "deviceName": dev_name,
                    "osLabel": current_os_label(),
                    "lanUrl": my_lan_url,
                    "mode": "pair",
                    "summary": "Nearby on Wi-Fi",
                })),
            ) {
                Ok((code, _hdrs, j)) if code < 400 && j["ok"].as_bool() == Some(true) => {
                    let req_id = j["reqId"].as_str().unwrap_or("").to_string();
                    let resolved_name = if !peer_name_hint.is_empty() {
                        peer_name_hint
                    } else if !peer_os_hint.is_empty() {
                        format!("Nearby {}", peer_os_hint)
                    } else {
                        "Nearby Device".into()
                    };
                    let mut st = state.lock().unwrap();
                    let prev_token = st.lan_peers.get(&raw_url).and_then(|p| p.session_token.clone());
                    st.lan_peers.insert(
                        raw_url.clone(),
                        LanPeerSession {
                            lan_url: raw_url.clone(),
                            device_name: resolved_name,
                            req_id: req_id.clone(),
                            status: "pending".into(),
                            session_token: prev_token,
                            updated_unix: unix_now(),
                        },
                    );
                    persist_state(&st);
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "reqId": req_id, "lanUrl": raw_url }), &cors);
                }
                Ok((_, _, j)) => {
                    write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": j["error"].as_str().unwrap_or("Peer refused connection.") }), &cors);
                }
                Err(e) => {
                    write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": e }), &cors);
                }
            }
        }
        ("GET", "/api/peers/poll") if is_local => {
            let raw_url = query_param(&head.full_path, "lanUrl").unwrap_or_default().trim().trim_end_matches('/').to_string();
            let req_id = query_param(&head.full_path, "reqId").unwrap_or_default();
            if !is_safe_lan_peer_url(&raw_url) || req_id.is_empty() || !req_id.chars().all(|c| c.is_ascii_alphanumeric()) {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid peer address or request id." }), &cors);
                return;
            }
            let target = format!("{}/api/pair/poll/{}", raw_url, req_id);
            match relay::http_json_request_with_headers("GET", &target, &[], None) {
                Ok((_, resp_hdrs, j)) => {
                    let status = j["status"].as_str().unwrap_or("pending").to_string();
                    let tok = j["deviceToken"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .or_else(|| relay::extract_set_cookie(&resp_hdrs, "blueink_session"));
                    if status == "accepted" {
                        let now = unix_now();
                        let mut st = state.lock().unwrap();
                        let peer_name = j["deviceName"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .map(|s| s.to_string())
                            .or_else(|| st.lan_peers.get(&raw_url).map(|p| p.device_name.clone()))
                            .unwrap_or_else(|| "Nearby Device".into());
                        let peer_os = st
                            .peers
                            .lock()
                            .ok()
                            .and_then(|map| map.values().find(|p| p.lan_url.trim_end_matches('/') == raw_url).map(|p| p.os_label.clone()))
                            .unwrap_or_else(|| "mobile".into());
                        let final_tok = tok.clone().or_else(|| st.lan_peers.get(&raw_url).and_then(|p| p.session_token.clone()));
                        st.lan_peers.insert(
                            raw_url.clone(),
                            LanPeerSession {
                                lan_url: raw_url.clone(),
                                device_name: peer_name.clone(),
                                req_id: req_id.clone(),
                                status: "accepted".into(),
                                session_token: final_tok.clone(),
                                updated_unix: now,
                            },
                        );
                        let tok_hash = final_tok.as_deref().map(hash_session_token);
                        if let Some(ref th) = tok_hash {
                            st.session_hashes.insert(th.clone());
                        }
                        let dev_json = if let Some(idx) = st.paired_devices.iter().position(|d| {
                            d.name.trim().eq_ignore_ascii_case(peer_name.trim())
                                && d.transport.eq_ignore_ascii_case("lan")
                        }) {
                            if let Some(th) = tok_hash {
                                let old_h = st.paired_devices[idx].session_token_hash.replace(th);
                                if let Some(oh) = old_h {
                                    st.session_hashes.remove(&oh);
                                }
                            }
                            st.paired_devices[idx].last_seen_unix = now;
                            st.paired_devices[idx].public_json(now)
                        } else {
                            let dev = PairedDevice {
                                id: format!("dev_{}", random_short_code(8)),
                                name: peer_name.clone(),
                                os_label: peer_os,
                                transport: "lan".into(),
                                guest_pub_hex: None,
                                session_token_hash: tok_hash,
                                relay_session_id: None,
                                verification_code: None,
                                allow_clipboard: true,
                                auto_open_links: false,
                                allowed_folder_ids: Vec::new(),
                                paired_unix: now,
                                last_seen_unix: now,
                            };
                            let out = dev.public_json(now);
                            st.paired_devices.push(dev);
                            out
                        };
                        st.timeline.insert(0, format!("Connected to {} over Wi-Fi", peer_name));
                        st.timeline.truncate(20);
                        persist_state(&st);
                        write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": "accepted", "lanUrl": raw_url, "device": dev_json }), &cors);
                        return;
                    }
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": status, "lanUrl": raw_url }), &cors);
                }
                Err(e) => {
                    write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": e }), &cors);
                }
            }
        }
        ("GET", "/api/devices") if is_local => {
            let st = state.lock().unwrap();
            let now = unix_now();
            let list: Vec<_> = st.paired_devices.iter().map(|d| d.public_json(now)).collect();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "devices": list }), &cors);
        }
        ("PATCH", p) if is_local && p.starts_with("/api/devices/") => {
            let dev_id = p.trim_start_matches("/api/devices/").to_string();
            let body = read_small_body(&mut stream, &head, 8192);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut st = state.lock().unwrap();
            let valid_space_ids: HashSet<String> = st.spaces.iter().map(|s| s.id.clone()).collect();
            let Some(dev) = st.paired_devices.iter_mut().find(|d| d.id == dev_id) else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Device not found" }), &cors);
                return;
            };
            if let Some(name) = v["name"].as_str().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                dev.name = name.chars().take(64).collect();
            }
            if let Some(clip) = v["allowClipboard"].as_bool() {
                dev.allow_clipboard = clip;
            }
            if let Some(ao) = v["autoOpenLinks"].as_bool() {
                dev.auto_open_links = ao;
            }
            if let Some(arr) = v["allowedFolderIds"].as_array() {
                dev.allowed_folder_ids = arr
                    .iter()
                    .filter_map(|x| x.as_str())
                    .filter(|id| valid_space_ids.contains(*id))
                    .map(|s| s.to_string())
                    .collect();
            }
            let out = dev.public_json(unix_now());
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "device": out }), &cors);
        }
        ("DELETE", p) if is_local && p.starts_with("/api/devices/") => {
            let dev_id = p.trim_start_matches("/api/devices/").to_string();
            let mut st = state.lock().unwrap();
            let Some(pos) = st.paired_devices.iter().position(|d| d.id == dev_id) else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Device not found" }), &cors);
                return;
            };
            let removed = st.paired_devices.remove(pos);
            if let Some(h) = removed.session_token_hash {
                st.session_hashes.remove(&h);
            }
            if let Some(rsid) = removed.relay_session_id {
                st.anywhere.active_sessions.remove(&rsid);
            }
            st.outbound_offers.retain(|o| o.device_id != dev_id);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors);
        }
        ("POST", p) if is_local && p.starts_with("/api/devices/") && p.ends_with("/handoff") => {
            let dev_id = p
                .trim_start_matches("/api/devices/")
                .trim_end_matches("/handoff")
                .trim_end_matches('/')
                .to_string();
            let body = read_small_body(&mut stream, &head, 8192);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let raw_url = v["url"].as_str().unwrap_or("");
            let safe_url = match validate_handoff_url(raw_url) {
                Ok(u) => u,
                Err(e) => {
                    write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": e }), &cors);
                    return;
                }
            };
            let mut st = state.lock().unwrap();
            let Some((target_name, auto_open)) = st
                .paired_devices
                .iter()
                .find(|d| d.id == dev_id)
                .map(|d| (d.name.clone(), d.auto_open_links))
            else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Device not found" }), &cors);
                return;
            };
            let item = HandoffItem {
                id: format!("ho_{}", random_short_code(8)),
                url: safe_url.clone(),
                device_id: dev_id,
                sender_name: st.identity.device_name.clone(),
                auto_open,
                created_unix: unix_now(),
            };
            st.outbound_handoffs.push(item.clone());
            if st.outbound_handoffs.len() > 64 {
                st.outbound_handoffs.remove(0);
            }
            st.timeline.insert(0, format!("Sent link to {}", target_name));
            st.timeline.truncate(20);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "handoff": item }), &cors);
        }
        ("POST", "/api/handoff") if !scoped_only => {
            let body = read_small_body(&mut stream, &head, 8192);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let raw_url = v["url"].as_str().unwrap_or("");
            let safe_url = match validate_handoff_url(raw_url) {
                Ok(u) => u,
                Err(e) => {
                    write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": e }), &cors);
                    return;
                }
            };
            let mut st = state.lock().unwrap();
            let req_tok = extract_auth_token(&head, &cookie_hdr);
            let (sender_name, auto_open) = if let Some(ref tok) = req_tok {
                let h = hash_session_token(tok);
                st.paired_devices
                    .iter()
                    .find(|d| d.session_token_hash.as_deref() == Some(h.as_str()))
                    .map(|d| (d.name.clone(), d.auto_open_links))
                    .unwrap_or_else(|| {
                        if is_local {
                            (st.identity.device_name.clone(), false)
                        } else {
                            ("Connected Device".into(), false)
                        }
                    })
            } else if is_local {
                (st.identity.device_name.clone(), false)
            } else {
                ("Connected Device".into(), false)
            };
            let item = HandoffItem {
                id: format!("ho_{}", random_short_code(8)),
                url: safe_url.clone(),
                device_id: "host".into(),
                sender_name: sender_name.clone(),
                auto_open,
                created_unix: unix_now(),
            };
            st.incoming_handoffs.insert(0, item.clone());
            st.incoming_handoffs.truncate(20);
            st.notification_seq = st.notification_seq.wrapping_add(1);
            st.last_notification = Some((format!("Link from {}", sender_name), safe_url));
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "handoff": item }), &cors);
        }
        ("POST", p) if is_local && p.starts_with("/api/handoff/") && p.ends_with("/dismiss") => {
            let hid = p
                .trim_start_matches("/api/handoff/")
                .trim_end_matches("/dismiss")
                .trim_end_matches('/')
                .to_string();
            let mut st = state.lock().unwrap();
            st.incoming_handoffs.retain(|h| h.id != hid);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors);
        }
        ("POST", p) if !scoped_only && p.starts_with("/api/burn/") && p.ends_with("/read") => {
            let bid = p
                .trim_start_matches("/api/burn/")
                .trim_end_matches("/read")
                .trim_end_matches('/')
                .to_string();
            let now = unix_now();
            let mut st = state.lock().unwrap();
            st.burn_secrets.retain(|_, s| s.expires_unix > now);
            let Some(secret) = st.burn_secrets.remove(&bid) else {
                for entry in st.clipboard_history.iter_mut() {
                    if entry.burn_id.as_deref() == Some(bid.as_str()) {
                        entry.burned = true;
                        entry.text.clear();
                    }
                }
                write_json(
                    &mut stream,
                    "410 Gone",
                    &serde_json::json!({ "ok": false, "burned": true, "error": "This secret has already been viewed or expired." }),
                    &cors,
                );
                return;
            };
            for entry in st.clipboard_history.iter_mut() {
                if entry.burn_id.as_deref() == Some(bid.as_str()) {
                    entry.burned = true;
                    entry.text.clear();
                }
            }
            st.clipboard_seq = st.clipboard_seq.wrapping_add(1);
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({
                    "ok": true,
                    "burnId": secret.id,
                    "text": secret.text,
                    "senderName": secret.sender_name,
                    "burned": true,
                }),
                &cors,
            );
        }
        ("POST", p) if is_local && p.starts_with("/api/devices/") && p.ends_with("/send") => {
            let dev_id = p
                .trim_start_matches("/api/devices/")
                .trim_end_matches("/send")
                .trim_end_matches('/')
                .to_string();
            let name_q = query_param(&head.full_path, "name");
            let rel_q = query_param(&head.full_path, "relPath");
            let burn_q = query_param(&head.full_path, "burn")
                .map(|s| s == "1" || s == "true")
                .unwrap_or(false);
            let ct_hdr = head.header("content-type").unwrap_or("").to_ascii_lowercase();
            let (dev_exists, dev_name, max_bytes, staged_dir) = {
                let st = state.lock().unwrap();
                let d = st.paired_devices.iter().find(|x| x.id == dev_id);
                (
                    d.is_some(),
                    d.map(|x| x.name.clone()).unwrap_or_default(),
                    st.max_upload_bytes,
                    st.received_dir.join(".blueink-outbox"),
                )
            };
            if !dev_exists {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Device not found" }), &cors);
                return;
            }
            let mut created_offers = Vec::new();
            if ct_hdr.contains("application/json") && name_q.is_none() {
                let body = read_small_body(&mut stream, &head, 64 * 1024);
                let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                let burn_after_read = burn_q || v["burnAfterRead"].as_bool().unwrap_or(false);
                let paths = v["paths"].as_array().cloned().unwrap_or_default();
                let mut prepared: Vec<(String, String, PathBuf, u64, String, String, bool)> = Vec::new();
                for pv in paths {
                    let Some(raw) = pv.as_str() else { continue };
                    let cleaned_raw = raw.trim().trim_matches('"').trim();
                    let pb = PathBuf::from(cleaned_raw);
                    if pb.is_file() {
                        let size_bytes = pb.metadata().map(|m| m.len()).unwrap_or(0);
                        let fname = pb.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let offer_id = format!("off_{}", random_short_code(10));
                        let mime = guess_mime(&pb).to_string();
                        prepared.push((offer_id, fname, pb, size_bytes, mime, cleaned_raw.to_string(), false));
                    } else if pb.is_dir() {
                        let raw_folder = pb.file_name().and_then(|n| n.to_str()).unwrap_or("folder");
                        let safe_folder = safe_filename(raw_folder);
                        let offer_id = format!("off_{}", random_short_code(10));
                        let zip_name = format!("{}.zip", safe_folder);
                        let zip_path = staged_dir.join(format!("{}_{}", offer_id, zip_name));
                        match create_folder_zip_file(&pb, &zip_path) {
                            Ok(size_bytes) => {
                                prepared.push((
                                    offer_id,
                                    zip_name,
                                    zip_path,
                                    size_bytes,
                                    "application/zip".into(),
                                    cleaned_raw.to_string(),
                                    true,
                                ));
                            }
                            Err(err) => {
                                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": err }), &cors);
                                return;
                            }
                        }
                    }
                }
                if prepared.is_empty() {
                    write_json(
                        &mut stream,
                        "400 Bad Request",
                        &serde_json::json!({ "ok": false, "error": "None of the selected files or folders could be read." }),
                        &cors,
                    );
                    return;
                }
                let now = unix_now();
                let mut st = state.lock().unwrap();
                let dev_is_online = st
                    .paired_devices
                    .iter()
                    .find(|x| x.id == dev_id)
                    .map(|x| now.saturating_sub(x.last_seen_unix) <= DEVICE_ONLINE_TTL_SECS)
                    .unwrap_or(false);
                let force_fail = v["failIfOffline"].as_bool().unwrap_or(false);
                if !dev_is_online && !force_fail {
                    let obx_items: Vec<outbox::OutboxItem> = prepared
                        .into_iter()
                        .map(|(offer_id, fname, _pb, size_bytes, mime, saved_path, _is_temp_zip)| {
                            let is_dir = Path::new(&saved_path).is_dir();
                            let (sz, mt, h) = if !is_dir {
                                outbox::quick_file_hash(Path::new(&saved_path)).unwrap_or((size_bytes, 0, None))
                            } else {
                                (size_bytes, 0, None)
                            };
                            outbox::OutboxItem {
                                id: offer_id,
                                kind: if is_dir { "folder".into() } else { "file".into() },
                                name: fname.clone(),
                                rel_path: fname,
                                source_path: Some(saved_path),
                                blake3_hex: h,
                                size_bytes: sz,
                                modified_unix: Some(mt),
                                mime: Some(mime),
                                text: None,
                                url: None,
                                blob_id: None,
                                file_dek_b64: None,
                                status: "queued".into(),
                            }
                        })
                        .collect();
                    let pkg_id = outbox::generate_outbox_id();
                    let item_count = obx_items.len();
                    let pkg = outbox::OutboxPackage {
                        id: pkg_id.clone(),
                        label: if item_count == 1 {
                            obx_items[0].name.clone()
                        } else {
                            format!("{} items for {}", item_count, dev_name)
                        },
                        target_kind: "paired_device".into(),
                        target_device_id: Some(dev_id.clone()),
                        target_device_name: Some(dev_name.clone()),
                        storage_mode: "local".into(),
                        release_policy: "ask_approval".into(),
                        burn_after_read,
                        pickup_code: None,
                        pickup_url: None,
                        hold_code: None,
                        hold_delete_token: None,
                        relay_base_url: None,
                        pickup_host_secret: None,
                        pickup_released_items: Vec::new(),
                        items: obx_items,
                        status: "waiting".into(),
                        created_unix: now,
                        expires_unix: None,
                        pending_requester: None,
                        last_notified_unix: 0,
                        stage_dir: None,
                    };
                    st.outbox_packages.insert(0, pkg);
                    st.outbox_packages.truncate(120);
                    st.timeline.insert(0, format!("Queued {} item(s) for {} (waiting until online)", item_count, dev_name));
                    st.timeline.truncate(20);
                    persist_state(&st);
                    write_json(
                        &mut stream,
                        "200 OK",
                        &serde_json::json!({
                            "ok": true,
                            "queued": true,
                            "outboxId": pkg_id,
                            "message": format!("{} is offline — queued in Outbox until they reconnect.", dev_name),
                        }),
                        &cors,
                    );
                    return;
                }
                for (offer_id, fname, pb, size_bytes, mime, saved_path, is_temp_zip) in prepared {
                    st.outbound_offers.push(OutboundOffer {
                        offer_id: offer_id.clone(),
                        device_id: dev_id.clone(),
                        file_name: fname.clone(),
                        file_path: pb,
                        size_bytes,
                        mime,
                        created_unix: now,
                        status: "pending".into(),
                        burn_after_read,
                        delete_file_on_burn: is_temp_zip,
                    });
                    st.transfer_history.insert(
                        0,
                        TransferRecord {
                            id: offer_id.clone(),
                            direction: "sent".into(),
                            device_id: dev_id.clone(),
                            device_name: dev_name.clone(),
                            file_name: fname,
                            saved_path,
                            size_bytes,
                            status: "pending".into(),
                            created_unix: now,
                        },
                    );
                    created_offers.push(offer_id);
                }
                st.transfer_history.truncate(120);
                persist_state(&st);
            } else {
                let _ = fs::create_dir_all(&staged_dir);
                let display_name = if let Some(rp) = rel_q.as_deref().and_then(safe_relative_path) {
                    rp.to_string_lossy().replace('\\', "/")
                } else {
                    safe_filename(&name_q.unwrap_or_else(|| "shared_file.bin".into()))
                };
                let flat_fname = safe_filename(&display_name);
                let offer_id = format!("off_{}", random_short_code(10));
                let dest = staged_dir.join(format!("{}_{}", offer_id, flat_fname));
                match stream_body_to_file_with_progress(&mut stream, &head, &dest, max_bytes, |_| {}) {
                    Ok((written, _)) => {
                        let now = unix_now();
                        let mime = guess_mime(&dest).to_string();
                        let mut st = state.lock().unwrap();
                        st.outbound_offers.push(OutboundOffer {
                            offer_id: offer_id.clone(),
                            device_id: dev_id.clone(),
                            file_name: display_name.clone(),
                            file_path: dest.clone(),
                            size_bytes: written,
                            mime,
                            created_unix: now,
                            status: "pending".into(),
                            burn_after_read: burn_q,
                            delete_file_on_burn: true,
                        });
                        st.transfer_history.insert(
                            0,
                            TransferRecord {
                                id: offer_id.clone(),
                                direction: "sent".into(),
                                device_id: dev_id.clone(),
                                device_name: dev_name,
                                file_name: display_name,
                                saved_path: dest.to_string_lossy().to_string(),
                                size_bytes: written,
                                status: "pending".into(),
                                created_unix: now,
                            },
                        );
                        st.transfer_history.truncate(120);
                        persist_state(&st);
                        created_offers.push(offer_id);
                    }
                    Err(e) => {
                        write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": e }), &cors);
                        return;
                    }
                }
            }
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "offers": created_offers }), &cors);
        }
        ("POST", "/api/open-received") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let dir = state.lock().unwrap().received_dir.clone();
            let _ = fs::create_dir_all(&dir);
            let target = if let Some(rel) = v["path"].as_str().filter(|s| !s.trim().is_empty()) {
                resolve_jailed_path(&dir, rel).unwrap_or(dir.clone())
            } else {
                dir.clone()
            };
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("explorer.exe")
                    .creation_flags(0x0800_0000)
                    .arg(&target)
                    .spawn();
            }
            #[cfg(target_os = "macos")]
            {
                let _ = std::process::Command::new("open").arg(&target).spawn();
            }
            #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
            {
                let _ = std::process::Command::new("xdg-open").arg(&target).spawn();
            }
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "path": target.to_string_lossy() }), &cors);
        }
        ("POST", "/api/device/heartbeat") if !scoped_only && (!is_local || extract_auth_token(&head, &cookie_hdr).is_some()) => {
            if let Some(tok) = extract_auth_token(&head, &cookie_hdr) {
                let h = hash_session_token(&tok);
                let now = unix_now();
                let mut st = state.lock().unwrap();
                if let Some(d) = st.paired_devices.iter_mut().find(|x| x.session_token_hash.as_deref() == Some(h.as_str())) {
                    d.last_seen_unix = now;
                }
            }
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors);
        }
        ("GET", "/api/device/inbox") if !scoped_only && (!is_local || extract_auth_token(&head, &cookie_hdr).is_some()) => {
            let tok = extract_auth_token(&head, &cookie_hdr).unwrap_or_default();
            let h = hash_session_token(&tok);
            let now = unix_now();
            let mut st = state.lock().unwrap();
            let dev_id = st
                .paired_devices
                .iter_mut()
                .find(|x| x.session_token_hash.as_deref() == Some(h.as_str()))
                .map(|d| {
                    d.last_seen_unix = now;
                    d.id.clone()
                });
            let (offers, handoffs): (Vec<_>, Vec<_>) = match dev_id {
                Some(ref id) => {
                    let o = st
                        .outbound_offers
                        .iter()
                        .filter(|o| o.device_id == *id && o.status == "pending")
                        .map(|o| serde_json::json!({
                            "offerId": o.offer_id,
                            "fileName": o.file_name,
                            "sizeBytes": o.size_bytes,
                            "mime": o.mime,
                            "burnAfterRead": o.burn_after_read,
                        }))
                        .collect();
                    let ho = st
                        .outbound_handoffs
                        .iter()
                        .filter(|h| h.device_id == *id)
                        .cloned()
                        .collect();
                    st.outbound_handoffs.retain(|h| h.device_id != *id);
                    (o, ho)
                }
                None => (Vec::new(), Vec::new()),
            };
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "offers": offers, "pendingHandoffs": handoffs }), &cors);
        }
        ("GET", p) if !scoped_only && (!is_local || extract_auth_token(&head, &cookie_hdr).is_some()) && p.starts_with("/api/device/offer/") => {
            let offer_id = p.trim_start_matches("/api/device/offer/");
            let tok = extract_auth_token(&head, &cookie_hdr).unwrap_or_default();
            let h = hash_session_token(&tok);
            let mut is_burned_err = false;
            let found = {
                let mut st = state.lock().unwrap();
                let dev_id = st
                    .paired_devices
                    .iter()
                    .find(|x| x.session_token_hash.as_deref() == Some(h.as_str()))
                    .map(|x| x.id.clone());
                let Some(did) = dev_id else {
                    write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Device not recognized" }), &cors);
                    return;
                };
                if let Some(off) = st.outbound_offers.iter_mut().find(|o| o.offer_id == offer_id && o.device_id == did) {
                    if off.status == "burned" {
                        is_burned_err = true;
                        None
                    } else {
                        let burn_now = off.burn_after_read;
                        let del_file = off.delete_file_on_burn;
                        off.status = if burn_now { "burned".into() } else { "delivered".into() };
                        let res = (off.file_path.clone(), off.file_name.clone(), off.mime.clone(), burn_now && del_file);
                        if let Some(tr) = st.transfer_history.iter_mut().find(|t| t.id == offer_id) {
                            tr.status = "completed".into();
                        }
                        persist_state(&st);
                        Some(res)
                    }
                } else {
                    None
                }
            };
            if is_burned_err {
                write_json(&mut stream, "410 Gone", &serde_json::json!({ "ok": false, "burned": true, "error": "This one-time file has already been opened and burned." }), &cors);
                return;
            }
            let Some((fpath, fname, mime, delete_after)) = found else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"File offer not found", &cors);
                return;
            };
            let extra = format!("Content-Disposition: attachment; filename=\"{}\"\r\n{}", fname.replace('"', ""), cors);
            let tx_id = format!("out_off_{}", offer_id);
            let _ = stream_file_response_with_progress(&mut stream, &fpath, &mime, range_hdr.as_deref(), &extra, |done, total| {
                upsert_active_transfer(&state, &tx_id, &fname, "outgoing", "Connected Device", done, total, "lan_turbo");
            });
            finish_active_transfer(&state, &tx_id);
            if delete_after {
                let _ = fs::remove_file(&fpath);
            }
        }
        ("POST", "/api/device/upload") if !scoped_only => {
            let name_q = query_param(&head.full_path, "name");
            let rel_q = query_param(&head.full_path, "relPath");
            let tok = extract_auth_token(&head, &cookie_hdr).unwrap_or_default();
            let h = hash_session_token(&tok);
            let (rec_dir, max_bytes, dev_id, dev_name) = {
                let st = state.lock().unwrap();
                let d = st.paired_devices.iter().find(|x| x.session_token_hash.as_deref() == Some(h.as_str()));
                (
                    st.received_dir.clone(),
                    st.max_upload_bytes,
                    d.map(|x| x.id.clone()).unwrap_or_else(|| "local".into()),
                    d.map(|x| x.name.clone()).unwrap_or_else(|| "Connected Device".into()),
                )
            };
            let _ = fs::create_dir_all(&rec_dir);
            let target_rel = if let Some(r) = rel_q.filter(|s| !s.trim().is_empty()) {
                match safe_relative_path(&r) {
                    Some(p) => p,
                    None => {
                        write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid file path" }), &cors);
                        return;
                    }
                }
            } else {
                PathBuf::from(safe_filename(&name_q.unwrap_or_else(|| "file.bin".into())))
            };
            let display_rel = target_rel.to_string_lossy().replace('\\', "/");
            if let Some(parent) = rec_dir.join(&target_rel).parent() {
                let _ = fs::create_dir_all(parent);
            }
            let Some(safe_dest) = resolve_jailed_write_target(&rec_dir, &display_rel) else {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Invalid destination" }), &cors);
                return;
            };
            let tx_id = format!("dev_up_{}", random_short_code(6));
            let tx_name = target_rel.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
            let tx_total = head.content_length;
            let tx_res = stream_body_to_file_with_progress(&mut stream, &head, &safe_dest, max_bytes, |done| {
                upsert_active_transfer(&state, &tx_id, &tx_name, "incoming", &dev_name, done, tx_total, "lan_turbo");
            });
            finish_active_transfer(&state, &tx_id);
            match tx_res {
                Ok((written, _)) => {
                    let now = unix_now();
                    let fname = safe_dest.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                    let mut st = state.lock().unwrap();
                    st.transfer_history.insert(
                        0,
                        TransferRecord {
                            id: format!("rx_{}", random_short_code(8)),
                            direction: "received".into(),
                            device_id: dev_id,
                            device_name: dev_name.clone(),
                            file_name: fname.clone(),
                            saved_path: display_rel.clone(),
                            size_bytes: written,
                            status: "completed".into(),
                            created_unix: now,
                        },
                    );
                    st.transfer_history.truncate(120);
                    st.notification_seq = st.notification_seq.wrapping_add(1);
                    st.last_notification = Some(("File received".into(), format!("{} from {}", fname, dev_name)));
                    persist_state(&st);
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "fileName": fname, "bytes": written }), &cors);
                }
                Err(e) => write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": e }), &cors),
            }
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
                let url = format!("{}?code={}", relay::guest_connect_base_url(), code);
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
            let req_tok = extract_auth_token(&head, &cookie_hdr);
            if is_local && req_tok.is_none() {
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "spaces": st.spaces }), &cors);
            } else {
                let tok = req_tok.unwrap_or_default();
                let h = hash_session_token(&tok);
                let allowed = st
                    .paired_devices
                    .iter()
                    .find(|d| d.session_token_hash.as_deref() == Some(h.as_str()))
                    .map(|d| d.allowed_folder_ids.clone())
                    .unwrap_or_default();
                let filtered: Vec<_> = st.spaces.iter().filter(|s| allowed.contains(&s.id)).cloned().collect();
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "spaces": filtered }), &cors);
            }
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
            st.spaces.retain(|s| s.id != id);
            st.share_links.retain(|l| l.space_id != id);
            for dev in st.paired_devices.iter_mut() {
                dev.allowed_folder_ids.retain(|fid| fid != id);
            }
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "spaces": st.spaces }), &cors);
        }
        ("POST", "/api/nearby-visible") if is_local => {
            let body = read_small_body(&mut stream, &head, 1024);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let enabled = v["enabled"].as_bool().unwrap_or(true);
            let del_info = {
                let mut st = state.lock().unwrap();
                st.nearby_visible = enabled;
                st.last_nearby_ping_unix = 0;
                persist_state(&st);
                if !enabled {
                    st.anywhere
                        .host_secret
                        .clone()
                        .map(|sec| (st.anywhere.relay_url.clone(), st.anywhere.phrase.clone(), sec))
                } else {
                    None
                }
            };
            if let Some((relay_url, phrase, secret)) = del_info {
                thread::spawn(move || {
                    let _ = relay_delete_nearby(&relay_url, &phrase, &secret);
                });
            }
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "nearbyVisible": enabled }), &cors);
        }
        ("GET", "/api/rtc/inbox") if is_local => {
            let mut st = state.lock().unwrap();
            let signals: Vec<serde_json::Value> = st.rtc_inbox.drain(..).collect();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "signals": signals }), &cors);
        }
        ("POST", "/api/rtc/signal") if is_local => {
            let body = read_small_body(&mut stream, &head, 64 * 1024);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let session_id = v["sessionId"].as_str().unwrap_or("").to_string();
            let signal = &v["signal"];
            if session_id.is_empty() || !signal.is_object() {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "sessionId and signal object required" }), &cors);
                return;
            }
            let sess_info = {
                let st = state.lock().unwrap();
                st.anywhere.active_sessions.get(&session_id).map(|s| {
                    (
                        st.anywhere.relay_url.clone(),
                        if s.phrase.is_empty() { st.anywhere.phrase.clone() } else { s.phrase.clone() },
                        s.key,
                    )
                })
            };
            let Some((relay_url, phrase, key)) = sess_info else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Session not found" }), &cors);
                return;
            };
            let Ok(plain) = serde_json::to_vec(signal) else {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false }), &cors);
                return;
            };
            let Ok(sealed) = seal_frame(&key, &plain) else {
                write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false }), &cors);
                return;
            };
            match relay_send_frame(&relay_url, &phrase, &session_id, &B64.encode(&sealed)) {
                Ok(seq) => write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "seq": seq }), &cors),
                Err(e) => write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": e }), &cors),
            }
        }
        ("POST", "/api/rtc/chunk") if is_local => {
            let name_q = query_param(&head.full_path, "name").unwrap_or_else(|| "file".into());
            let offset: u64 = query_param(&head.full_path, "offset").and_then(|s| s.parse().ok()).unwrap_or(0);
            let total_bytes: u64 = query_param(&head.full_path, "totalBytes").and_then(|s| s.parse().ok()).unwrap_or(0);
            let is_final = query_param(&head.full_path, "final").map(|s| s == "1" || s == "true").unwrap_or(false);
            let sender_name = query_param(&head.full_path, "sender").unwrap_or_else(|| "Connected Device".into());
            let data = read_small_body(&mut stream, &head, 2 * 1024 * 1024);
            let root = { state.lock().unwrap().received_dir.clone() };
            let _ = fs::create_dir_all(&root);
            let Some(safe_rel) = safe_relative_path(&name_q) else {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid file name" }), &cors);
                return;
            };
            let display_rel = safe_rel.to_string_lossy().replace('\\', "/");
            if let Some(sub_parent) = safe_rel.parent() {
                if !sub_parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(root.join(sub_parent));
                }
            }
            let Some(safe_dest) = resolve_jailed_write_target(&root, &display_rel) else {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid destination" }), &cors);
                return;
            };
            if let Some(parent) = safe_dest.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let part = part_path_for(&safe_dest);
            let mut f = match fs::OpenOptions::new().create(true).write(true).truncate(offset == 0 && !is_final).open(&part) {
                Ok(fh) => fh,
                Err(_) => {
                    write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false, "error": "Open failed" }), &cors);
                    return;
                }
            };
            if f.seek(SeekFrom::Start(offset)).is_err() || f.write_all(&data).is_err() {
                write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false, "error": "Write failed" }), &cors);
                return;
            }
            let _ = f.flush();
            drop(f);
            let written = offset + data.len() as u64;
            let tx_id = format!("rtc_rx_{}", display_rel);
            let fname = safe_dest.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
            if is_final {
                finish_active_transfer(&state, &tx_id);
                let _ = fs::remove_file(&safe_dest);
                if fs::rename(&part, &safe_dest).is_err() {
                    write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false, "error": "Finalize rename failed" }), &cors);
                    return;
                }
                let mut st = state.lock().unwrap();
                record_file_access(&mut st, &display_rel, written);
                st.transfer_history.insert(
                    0,
                    TransferRecord {
                        id: format!("rx_{}", random_short_code(8)),
                        direction: "received".into(),
                        device_id: "rtc".into(),
                        device_name: sender_name.clone(),
                        file_name: fname.clone(),
                        saved_path: display_rel.clone(),
                        size_bytes: written,
                        status: "completed".into(),
                        created_unix: unix_now(),
                    },
                );
                st.transfer_history.truncate(120);
                st.notification_seq = st.notification_seq.wrapping_add(1);
                st.last_notification = Some(("File received".into(), format!("{} from {}", fname, sender_name)));
                persist_state(&st);
            } else {
                upsert_active_transfer(&state, &tx_id, &fname, "incoming", &sender_name, written, total_bytes, "p2p");
            }
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "writtenBytes": written, "done": is_final }), &cors);
        }
        ("POST", "/api/turbo/chunk") if !scoped_only => {
            let transfer_id = query_param(&head.full_path, "transferId").unwrap_or_else(|| "turbo".into());
            let rel_q = query_param(&head.full_path, "relPath").or_else(|| query_param(&head.full_path, "name")).unwrap_or_else(|| "file.bin".into());
            let space_q = query_param(&head.full_path, "space").unwrap_or_default();
            let offset: u64 = query_param(&head.full_path, "offset").and_then(|s| s.parse().ok()).unwrap_or(0);
            let total_bytes: u64 = query_param(&head.full_path, "totalBytes").and_then(|s| s.parse().ok()).unwrap_or(0);
            let is_final = query_param(&head.full_path, "final").map(|s| s == "1" || s == "true").unwrap_or(false);
            let sender_q = query_param(&head.full_path, "sender").unwrap_or_else(|| "LAN Device".into());
            let req_tok = extract_auth_token(&head, &cookie_hdr);
            let (root, max_bytes, sender_resolved) = {
                let st = state.lock().unwrap();
                let mut sender_label = sender_q.clone();
                let mut allowed_ids: Option<Vec<String>> = None;
                if let Some(ref tok) = req_tok {
                    let h = hash_session_token(tok);
                    if let Some(dev) = st.paired_devices.iter().find(|d| d.session_token_hash.as_deref() == Some(h.as_str())) {
                        if !dev.name.trim().is_empty() {
                            sender_label = dev.name.clone();
                        }
                        allowed_ids = Some(dev.allowed_folder_ids.clone());
                    }
                }
                let target_root = if !space_q.is_empty() {
                    let allowed_ok = is_local && req_tok.is_none()
                        || allowed_ids.as_ref().map(|ids| ids.contains(&space_q)).unwrap_or(false);
                    if !allowed_ok {
                        write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This folder is not shared with your device." }), &cors);
                        return;
                    }
                    let Some(sp) = st.spaces.iter().find(|s| s.id == space_q) else {
                        write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Shared folder not found." }), &cors);
                        return;
                    };
                    if sp.permission != "drop_two_way" {
                        write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This shared folder is read-only." }), &cors);
                        return;
                    }
                    PathBuf::from(&sp.root_path)
                } else {
                    st.received_dir.clone()
                };
                (target_root, st.max_upload_bytes, sender_label)
            };
            let sender_q = sender_resolved;
            let _ = fs::create_dir_all(&root);
            let Some(safe_rel) = safe_relative_path(&rel_q) else {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid relative path" }), &cors);
                return;
            };
            let display_rel = safe_rel.to_string_lossy().replace('\\', "/");
            if let Some(sub_parent) = safe_rel.parent() {
                if !sub_parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(root.join(sub_parent));
                }
            }
            let Some(safe_dest) = resolve_jailed_write_target(&root, &display_rel) else {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Path outside received directory" }), &cors);
                return;
            };
            if let Some(parent) = safe_dest.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let part = part_path_for(&safe_dest);
            let part_key = part.to_string_lossy().to_string();
            let content_len = head.content_length;
            if offset.saturating_add(content_len) > max_bytes {
                write_json(&mut stream, "413 Payload Too Large", &serde_json::json!({ "ok": false, "error": "Exceeds upload limit" }), &cors);
                return;
            }
            let mut written_chunk: u64 = 0;
            if content_len > 0 {
                let fh = {
                    let now_ts = unix_now();
                    let mut st = state.lock().unwrap();
                    st.turbo_handles.retain(|_, (_, ts)| now_ts.saturating_sub(*ts) < 300);
                    if let Some((existing, ts)) = st.turbo_handles.get_mut(&part_key) {
                        *ts = now_ts;
                        Arc::clone(existing)
                    } else {
                        match fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part) {
                            Ok(f) => {
                                mark_file_sparse_windows(&f);
                                let arc = Arc::new(Mutex::new(f));
                                st.turbo_handles.insert(part_key.clone(), (Arc::clone(&arc), now_ts));
                                arc
                            }
                            Err(_) => {
                                write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false, "error": "Open part failed" }), &cors);
                                return;
                            }
                        }
                    }
                };
                let mut buf = vec![0u8; 1024 * 1024];
                let mut filled: usize = 0;
                let mut write_pos: u64 = offset;
                let first = (head.initial_body.len() as u64).min(content_len) as usize;
                let mut init_rem = &head.initial_body[..first];
                while !init_rem.is_empty() {
                    let take = init_rem.len().min(buf.len() - filled);
                    buf[filled..filled + take].copy_from_slice(&init_rem[..take]);
                    filled += take;
                    init_rem = &init_rem[take..];
                    if filled == buf.len() {
                        let mut f = fh.lock().unwrap();
                        if f.seek(SeekFrom::Start(write_pos)).is_err() || f.write_all(&buf[..filled]).is_err() {
                            write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false, "error": "Write failed" }), &cors);
                            return;
                        }
                        drop(f);
                        write_pos += filled as u64;
                        written_chunk += filled as u64;
                        filled = 0;
                    }
                }
                while written_chunk + (filled as u64) < content_len {
                    let remain_total = content_len - (written_chunk + filled as u64);
                    let want = remain_total.min((buf.len() - filled) as u64) as usize;
                    match stream.read(&mut buf[filled..filled + want]) {
                        Ok(0) => break,
                        Ok(n) => {
                            filled += n;
                            if filled == buf.len() || written_chunk + (filled as u64) == content_len {
                                let mut f = fh.lock().unwrap();
                                if f.seek(SeekFrom::Start(write_pos)).is_err() || f.write_all(&buf[..filled]).is_err() {
                                    write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false, "error": "Write failed" }), &cors);
                                    return;
                                }
                                drop(f);
                                write_pos += filled as u64;
                                written_chunk += filled as u64;
                                filled = 0;
                            }
                        }
                        Err(_) => {
                            write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Read error" }), &cors);
                            return;
                        }
                    }
                }
                if filled > 0 {
                    let mut f = fh.lock().unwrap();
                    if f.seek(SeekFrom::Start(write_pos)).is_err() || f.write_all(&buf[..filled]).is_err() {
                        write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false, "error": "Write failed" }), &cors);
                        return;
                    }
                    drop(f);
                    written_chunk += filled as u64;
                }
            }
            let tx_id = format!("turbo_rx_{}", transfer_id);
            let fname = safe_dest.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
            if is_final {
                finish_active_transfer(&state, &tx_id);
                let cached = state.lock().unwrap().turbo_handles.remove(&part_key);
                if let Some((fh, _)) = cached {
                    if let Ok(mut f) = fh.lock() {
                        let _ = f.flush();
                    }
                    drop(fh);
                }
                if !part.exists() {
                    let _ = fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part);
                }
                let _ = fs::remove_file(&safe_dest);
                if fs::rename(&part, &safe_dest).is_err() {
                    write_json(&mut stream, "500 Internal Server Error", &serde_json::json!({ "ok": false, "error": "Rename failed" }), &cors);
                    return;
                }
                let final_size = fs::metadata(&safe_dest).map(|m| m.len()).unwrap_or(total_bytes);
                let mut st = state.lock().unwrap();
                record_file_access(&mut st, &display_rel, final_size);
                st.transfer_history.insert(
                    0,
                    TransferRecord {
                        id: format!("turbo_{}", random_short_code(8)),
                        direction: "received".into(),
                        device_id: "lan_turbo".into(),
                        device_name: sender_q.clone(),
                        file_name: fname.clone(),
                        saved_path: display_rel.clone(),
                        size_bytes: final_size,
                        status: "completed".into(),
                        created_unix: unix_now(),
                    },
                );
                st.transfer_history.truncate(120);
                st.notification_seq = st.notification_seq.wrapping_add(1);
                st.last_notification = Some(("File received".into(), format!("{} from {}", fname, sender_q)));
                persist_state(&st);
                drop(st);
                hooks::fire_hooks_async(&state, hooks::HookEventPayload {
                    event: "on_receive".into(),
                    file_name: fname,
                    saved_path: display_rel.clone(),
                    size_bytes: final_size,
                    device_name: sender_q,
                    drop_code: String::new(),
                });
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "done": true, "sizeBytes": final_size, "savedPath": display_rel }), &cors);
            } else {
                upsert_active_transfer(&state, &tx_id, &fname, "incoming", &sender_q, offset.saturating_add(written_chunk), total_bytes, "lan_turbo");
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "done": false, "writtenBytes": offset + written_chunk }), &cors);
            }
        }
        ("GET", "/api/rtc/read-chunk") if is_local => {
            let kind = query_param(&head.full_path, "kind").unwrap_or_else(|| "offer".into());
            let offer_id = query_param(&head.full_path, "offerId").unwrap_or_default();
            let space_id = query_param(&head.full_path, "spaceId").unwrap_or_default();
            let rel_path = query_param(&head.full_path, "path").unwrap_or_default();
            let image_id = query_param(&head.full_path, "imageId").unwrap_or_default();
            let offset: u64 = query_param(&head.full_path, "offset").and_then(|s| s.parse().ok()).unwrap_or(0);
            let len: usize = query_param(&head.full_path, "len").and_then(|s| s.parse().ok()).unwrap_or(256 * 1024).clamp(1, 1024 * 1024);
            let resolved: Option<(PathBuf, String)> = {
                let st = state.lock().unwrap();
                match kind.as_str() {
                    "space" => st.spaces.iter().find(|s| s.id == space_id || space_id.is_empty()).and_then(|sp| {
                        resolve_jailed_path(Path::new(&sp.root_path), &rel_path).map(|p| {
                            let n = p.file_name().and_then(|x| x.to_str()).unwrap_or("file").to_string();
                            (p, n)
                        })
                    }),
                    "clip_image" => {
                        let base_dir = st
                            .state_file
                            .as_ref()
                            .and_then(|sf| sf.parent())
                            .map(|p| p.join("clip_images"))
                            .unwrap_or_else(|| st.received_dir.join(".clip_images"));
                        st.clipboard_history
                            .iter()
                            .find(|c| c.image_id.as_deref() == Some(image_id.as_str()))
                            .map(|c| {
                                let ext = match c.mime.as_deref().unwrap_or("image/png") {
                                    "image/jpeg" => "jpg",
                                    "image/webp" => "webp",
                                    _ => "png",
                                };
                                (base_dir.join(format!("{}.{}", image_id, ext)), c.file_name.clone().unwrap_or_else(|| "image.png".into()))
                            })
                    }
                    _ => st.outbound_offers.iter().find(|o| o.offer_id == offer_id).map(|o| (PathBuf::from(&o.file_path), o.file_name.clone())),
                }
            };
            let Some((p, fname)) = resolved else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"Item not found", &cors);
                return;
            };
            let Ok(mut f) = File::open(&p) else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"File unavailable", &cors);
                return;
            };
            let total_size = f.metadata().map(|m| m.len()).unwrap_or(0);
            if f.seek(SeekFrom::Start(offset)).is_err() {
                write_http_bytes(&mut stream, "416 Range Not Satisfiable", "text/plain", b"Bad offset", &cors);
                return;
            }
            let mut buf = vec![0u8; len];
            let n = f.read(&mut buf).unwrap_or(0);
            buf.truncate(n);
            let done = offset + (n as u64) >= total_size;
            let tx_id = format!("rtc_tx_{}_{}", kind, if !offer_id.is_empty() { &offer_id } else if !image_id.is_empty() { &image_id } else { &rel_path });
            if done {
                finish_active_transfer(&state, &tx_id);
            } else {
                upsert_active_transfer(&state, &tx_id, &fname, "outgoing", "Connected Device", offset + n as u64, total_size, "p2p");
            }
            let extra = format!("X-Total-Size: {}\r\nX-Eof: {}\r\n{}", total_size, if done { "1" } else { "0" }, cors);
            write_http_bytes(&mut stream, "200 OK", "application/octet-stream", &buf, &extra);
        }
        ("POST", "/api/mobile/rename-self") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            if let Some(name) = v["name"].as_str().map(|s| s.trim()).filter(|s| !s.is_empty() && s.len() <= 64) {
                let mut st = state.lock().unwrap();
                st.identity = DeviceIdentity::from_secret_bytes(name, st.identity.secret_bytes());
                persist_state(&st);
            }
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "deviceName": state.lock().unwrap().identity.device_name }), &cors);
        }
        ("POST", "/api/mobile/connect-lan") if is_local => {
            // Proxies Android pairing requests straight to the peer PC's LAN HTTP server and persists its session token.
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let lan_url = v["lanUrl"].as_str().unwrap_or("").trim().trim_end_matches('/').to_string();
            let pin = v["pin"].as_str().unwrap_or("").trim().to_string();
            let peer_name_hint = v["peerName"].as_str().unwrap_or("").trim().to_string();
            let dev_name = v["deviceName"].as_str().map(|s| s.trim()).filter(|s| !s.is_empty()).map(String::from)
                .unwrap_or_else(|| state.lock().unwrap().identity.device_name.clone());
            if lan_url.is_empty() {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Missing lanUrl" }), &cors);
                return;
            }
            let target_url = if !pin.is_empty() {
                format!("{}/api/pair", lan_url)
            } else {
                format!("{}/api/pair/request", lan_url)
            };
            let payload = if !pin.is_empty() {
                serde_json::json!({ "pin": pin, "deviceName": dev_name, "osLabel": current_os_label() })
            } else {
                serde_json::json!({ "deviceName": dev_name, "osLabel": current_os_label(), "mode": "pair", "summary": "Wants to connect" })
            };
            match relay::http_json_request_with_headers("POST", &target_url, &[], Some(&payload)) {
                Ok((st_code, resp_hdrs, json)) => {
                    let ok = (200..300).contains(&st_code) && json["ok"].as_bool() == Some(true);
                    if ok {
                        let tok = json["deviceToken"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .or_else(|| relay::extract_set_cookie(&resp_hdrs, "blueink_session"));
                        let req_id = json["reqId"].as_str().unwrap_or("").to_string();
                        let status = if !pin.is_empty() || tok.is_some() {
                            "accepted".to_string()
                        } else {
                            json["status"].as_str().unwrap_or("pending").to_string()
                        };
                        let resolved_name = json["deviceName"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .map(|s| s.to_string())
                            .or_else(|| if peer_name_hint.is_empty() { None } else { Some(peer_name_hint.clone()) })
                            .unwrap_or_else(|| "Paired PC".into());
                        let mut st = state.lock().unwrap();
                        let existing_tok = st.lan_peers.get(&lan_url).and_then(|p| p.session_token.clone());
                        st.lan_peers.insert(
                            lan_url.clone(),
                            LanPeerSession {
                                lan_url: lan_url.clone(),
                                device_name: resolved_name.clone(),
                                req_id: req_id.clone(),
                                status: status.clone(),
                                session_token: tok.clone().or(existing_tok),
                                updated_unix: unix_now(),
                            },
                        );
                        persist_state(&st);
                        write_json(
                            &mut stream,
                            "200 OK",
                            &serde_json::json!({
                                "ok": true,
                                "status": status,
                                "reqId": req_id,
                                "lanUrl": lan_url,
                                "deviceName": resolved_name,
                                "authenticated": tok.is_some(),
                            }),
                            &cors,
                        );
                    } else {
                        let status_txt = if st_code == 401 { "401 Unauthorized" } else if st_code == 429 { "429 Too Many Requests" } else { "400 Bad Request" };
                        write_json(&mut stream, status_txt, &json, &cors);
                    }
                }
                Err(e) => write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": e }), &cors),
            }
        }
        ("GET", "/api/mobile/poll-lan") if is_local => {
            let lan_url = query_param(&head.full_path, "lanUrl").unwrap_or_default().trim().trim_end_matches('/').to_string();
            if lan_url.is_empty() {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Missing lanUrl" }), &cors);
                return;
            }
            let session = { state.lock().unwrap().lan_peers.get(&lan_url).cloned() };
            let Some(sess) = session else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "status": "none", "error": "No pairing request found for this PC" }), &cors);
                return;
            };
            if sess.status == "accepted" && sess.session_token.is_some() {
                write_json(
                    &mut stream,
                    "200 OK",
                    &serde_json::json!({
                        "ok": true,
                        "status": "accepted",
                        "lanUrl": lan_url,
                        "deviceName": sess.device_name,
                        "authenticated": true,
                    }),
                    &cors,
                );
                return;
            }
            if sess.req_id.is_empty() {
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": sess.status, "lanUrl": lan_url, "deviceName": sess.device_name }), &cors);
                return;
            }
            let poll_url = format!("{}/api/pair/poll/{}", lan_url, pct_encode(&sess.req_id));
            match relay::http_json_request_with_headers("GET", &poll_url, &[], None) {
                Ok((_code, resp_hdrs, json)) => {
                    let status = json["status"].as_str().unwrap_or("pending").to_string();
                    let tok = json["deviceToken"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .or_else(|| relay::extract_set_cookie(&resp_hdrs, "blueink_session"));
                    let dev_name = json["deviceName"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| sess.device_name.clone());
                    let mut st = state.lock().unwrap();
                    if let Some(entry) = st.lan_peers.get_mut(&lan_url) {
                        entry.status = status.clone();
                        entry.device_name = dev_name.clone();
                        if tok.is_some() {
                            entry.session_token = tok.clone();
                        }
                        entry.updated_unix = unix_now();
                        persist_state(&st);
                    }
                    let has_tok = st.lan_peers.get(&lan_url).and_then(|p| p.session_token.as_ref()).is_some();
                    write_json(
                        &mut stream,
                        "200 OK",
                        &serde_json::json!({
                            "ok": true,
                            "status": status,
                            "lanUrl": lan_url,
                            "deviceName": dev_name,
                            "authenticated": has_tok,
                        }),
                        &cors,
                    );
                }
                Err(e) => write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": e }), &cors),
            }
        }
        ("POST", "/api/mobile/lan-proxy") if is_local => {
            let body = read_small_body(&mut stream, &head, 256 * 1024);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let lan_url = v["lanUrl"].as_str().unwrap_or("").trim().trim_end_matches('/').to_string();
            let method = v["method"].as_str().unwrap_or("GET").to_ascii_uppercase();
            let api_path = v["path"].as_str().unwrap_or("").trim().to_string();
            if lan_url.is_empty() || !api_path.starts_with("/api/") {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid lanUrl or path" }), &cors);
                return;
            }
            if method != "GET" && method != "POST" && method != "DELETE" {
                write_json(&mut stream, "405 Method Not Allowed", &serde_json::json!({ "ok": false, "error": "Method not allowed" }), &cors);
                return;
            }
            let tok_opt = {
                state
                    .lock()
                    .unwrap()
                    .lan_peers
                    .get(&lan_url)
                    .and_then(|p| p.session_token.clone())
            };
            let Some(tok) = tok_opt else {
                write_json(&mut stream, "401 Unauthorized", &serde_json::json!({ "ok": false, "error": "Not paired with this PC yet." }), &cors);
                return;
            };
            let cookie_val = format!("blueink_session={}", tok);
            let hdrs = [("Cookie", cookie_val.as_str()), ("X-BlueInk-Device-Token", tok.as_str())];
            let target = format!("{}{}", lan_url, api_path);
            let fwd_body = v.get("body").filter(|b| !b.is_null());
            match relay::http_json_request_with_headers(&method, &target, &hdrs, fwd_body) {
                Ok((code, _hdrs, json)) => {
                    let status_txt = match code {
                        200..=299 => "200 OK",
                        400 => "400 Bad Request",
                        401 => "401 Unauthorized",
                        403 => "403 Forbidden",
                        404 => "404 Not Found",
                        410 => "410 Gone",
                        429 => "429 Too Many Requests",
                        _ => "502 Bad Gateway",
                    };
                    write_json(&mut stream, status_txt, &json, &cors);
                }
                Err(e) => write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": e }), &cors),
            }
        }
        ("GET", "/api/mobile/lan-download") if is_local => {
            let lan_url = query_param(&head.full_path, "lanUrl").unwrap_or_default().trim().trim_end_matches('/').to_string();
            let api_path = query_param(&head.full_path, "path").unwrap_or_default().trim().to_string();
            if lan_url.is_empty() || !api_path.starts_with("/api/") {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid lanUrl or path" }), &cors);
                return;
            }
            let tok_opt = {
                state
                    .lock()
                    .unwrap()
                    .lan_peers
                    .get(&lan_url)
                    .and_then(|p| p.session_token.clone())
            };
            let Some(tok) = tok_opt else {
                write_json(&mut stream, "401 Unauthorized", &serde_json::json!({ "ok": false, "error": "Not paired with this PC yet." }), &cors);
                return;
            };
            let cookie_val = format!("blueink_session={}", tok);
            let hdrs = [("Cookie", cookie_val.as_str()), ("X-BlueInk-Device-Token", tok.as_str())];
            let target = format!("{}{}", lan_url, api_path);
            match relay::http_request_raw("GET", &target, &hdrs, None) {
                Ok((code, resp_hdrs, resp_body)) => {
                    if !(200..300).contains(&code) {
                        let status_txt = match code {
                            401 => "401 Unauthorized",
                            403 => "403 Forbidden",
                            404 => "404 Not Found",
                            410 => "410 Gone",
                            _ => "502 Bad Gateway",
                        };
                        let err_json = serde_json::from_slice::<serde_json::Value>(&resp_body)
                            .unwrap_or_else(|_| serde_json::json!({ "ok": false, "error": format!("HTTP {}", code) }));
                        write_json(&mut stream, status_txt, &err_json, &cors);
                        return;
                    }
                    let ctype = resp_hdrs
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.trim().eq_ignore_ascii_case("content-type") { Some(v.trim().to_string()) } else { None }
                        })
                        .unwrap_or_else(|| "application/octet-stream".into());
                    let cdisp = resp_hdrs
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.trim().eq_ignore_ascii_case("content-disposition") { Some(format!("Content-Disposition: {}\r\n", v.trim())) } else { None }
                        })
                        .unwrap_or_default();
                    let extra = format!("{}{}", cdisp, cors);
                    write_http_bytes(&mut stream, "200 OK", &ctype, &resp_body, &extra);
                }
                Err(e) => write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": e }), &cors),
            }
        }
        ("POST", "/api/mobile/push-lan") if is_local => {
            // Zero-copy streaming push: streams 1 MiB raw binary chunks straight from the incoming HTTP body
            // (or optional localPath) over a single Keep-Alive TCP pipe to the PC's /api/turbo/chunk.
            // ZERO .turbo_stage temp files and ZERO full-file pre-copy on phone storage!
            let lan_url = query_param(&head.full_path, "lanUrl").unwrap_or_default().trim().trim_end_matches('/').to_string();
            let rel_q = query_param(&head.full_path, "relPath").or_else(|| query_param(&head.full_path, "name")).unwrap_or_else(|| "file.bin".into());
            let space_q = query_param(&head.full_path, "space").unwrap_or_default();
            let sender_q = query_param(&head.full_path, "sender").unwrap_or_else(|| state.lock().unwrap().identity.device_name.clone());
            let local_path_q = query_param(&head.full_path, "localPath").unwrap_or_default();
            let cookie_q = query_param(&head.full_path, "cookie").unwrap_or_default();
            let total_hint: u64 = query_param(&head.full_path, "totalBytes")
                .and_then(|s| s.parse().ok())
                .unwrap_or(head.content_length);
            if lan_url.is_empty() {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Missing lanUrl" }), &cors);
                return;
            }
            let Some(safe_rel) = safe_relative_path(&rel_q) else {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid relative path" }), &cors);
                return;
            };
            let display_rel = safe_rel.to_string_lossy().replace('\\', "/");
            let stored_tok = {
                state
                    .lock()
                    .unwrap()
                    .lan_peers
                    .get(&lan_url)
                    .and_then(|p| p.session_token.clone())
            };
            let auth_tok = stored_tok
                .or_else(|| {
                    cookie_q
                        .strip_prefix("blueink_session=")
                        .map(|s| s.to_string())
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or_default();
            let push_res = if !local_path_q.is_empty() {
                let p = PathBuf::from(&local_path_q);
                match fs::metadata(&p) {
                    Ok(meta) if meta.is_file() => {
                        push_stream_lan_zero_copy(&state, &lan_url, &display_rel, &space_q, meta.len(), &sender_q, &auth_tok, File::open(&p).ok().map(|f| (f, None)))
                    }
                    _ => Err("Source file not found".into()),
                }
            } else {
                let max_b = state.lock().unwrap().max_upload_bytes;
                if head.content_length > max_b {
                    write_json(&mut stream, "413 Payload Too Large", &serde_json::json!({ "ok": false, "error": "Exceeds upload limit" }), &cors);
                    return;
                }
                push_http_body_lan_zero_copy(&mut stream, &head, &state, &lan_url, &display_rel, &space_q, total_hint, &sender_q, &auth_tok)
            };
            match push_res {
                Ok(written) => write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "bytes": written, "relPath": display_rel }), &cors),
                Err(e) => write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": e }), &cors),
            }
        }
        ("GET", "/api/share-links") if is_local => {
            let st = state.lock().unwrap();
            let links: Vec<_> = st
                .share_links
                .iter()
                .filter(|l| !l.consumed)
                .map(|l| {
                    let drop_url = l.relay_phrase.as_ref().map(|_| format!("{}/drop/{}", relay::guest_connect_base_url(), l.code));
                    serde_json::json!({
                        "code": l.code,
                        "spaceId": l.space_id,
                        "relPath": l.rel_path,
                        "permission": l.permission,
                        "mode": l.mode,
                        "burnAfterRead": l.burn_after_read,
                        "maxUploadBytes": l.max_upload_bytes,
                        "receivedBytes": l.received_bytes,
                        "dropUrl": drop_url,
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
            let is_drop = v["mode"].as_str() == Some("drop_box");
            let mode = if is_drop { "drop_box".to_string() } else { "share".to_string() };
            let burn_after_read = !is_drop && v["burnAfterRead"].as_bool().unwrap_or(false);
            let perm = if is_drop {
                "drop_two_way"
            } else {
                match v["permission"].as_str() {
                    Some("view_only") => "view_only",
                    Some("drop_two_way") => "drop_two_way",
                    _ => "read_download",
                }
            };
            let pin_hash = v["pin"]
                .as_str()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(hash_session_token);
            let expires_unix = match v["expiresIn"].as_str() {
                Some("5m") => Some(unix_now() + BURN_DEFAULT_TTL_SECS),
                Some("1h") => Some(unix_now() + 3600),
                Some("24h") => Some(unix_now() + 86400),
                Some("7d") => Some(unix_now() + 7 * 86400),
                _ if burn_after_read => Some(unix_now() + BURN_DEFAULT_TTL_SECS),
                _ => None,
            };
            let max_upload_bytes = v["maxUploadMb"]
                .as_u64()
                .filter(|&mb| mb > 0)
                .map(|mb| mb.saturating_mul(1024 * 1024));
            let code = random_short_code(6);
            let relay_phrase = is_drop.then(|| format!("drop-{}", code));
            let mut st = state.lock().unwrap();
            let link = ScopedShareLink {
                code: code.clone(),
                space_id,
                rel_path,
                permission: perm.into(),
                pin_hash,
                expires_unix,
                mode: mode.clone(),
                burn_after_read,
                consumed: false,
                max_upload_bytes,
                received_bytes: 0,
                relay_phrase: relay_phrase.clone(),
                created_unix: unix_now(),
            };
            st.share_links.push(link);
            let url = format!("{}s/{}", mdns_origin(&st), code);
            let ip_url = format!("{}s/{}", lan_origin(&st), code);
            let drop_url = relay_phrase.as_ref().map(|_| format!("{}/drop/{}", relay::guest_connect_base_url(), code));
            st.timeline.insert(
                0,
                if is_drop {
                    format!("Created blind drop box /drop/{}", code)
                } else if burn_after_read {
                    format!("Created one-time link /s/{}", code)
                } else {
                    format!("Created share link /s/{}", code)
                },
            );
            st.timeline.truncate(20);
            persist_state(&st);
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({
                    "ok": true,
                    "code": code,
                    "mode": mode,
                    "burnAfterRead": burn_after_read,
                    "url": url,
                    "ipUrl": ip_url,
                    "dropUrl": drop_url,
                }),
                &cors,
            );
        }
        ("DELETE", p) if is_local && p.starts_with("/api/share-links/") => {
            let code = p.trim_start_matches("/api/share-links/");
            let mut st = state.lock().unwrap();
            st.share_links.retain(|l| l.code != code);
            st.scoped_sessions.retain(|_, c| c != code);
            st.drop_relay_secrets.remove(code);
            st.drop_sessions.retain(|_, s| s.code != code);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors);
        }
        ("GET", "/api/outbox") if is_local => {
            let mut st = state.lock().unwrap();
            outbox::prune_expired_outbox(&mut st.outbox_packages);
            for pkg in &mut st.outbox_packages {
                outbox::refresh_outbox_integrity(pkg);
            }
            let packages: Vec<serde_json::Value> =
                st.outbox_packages.iter().map(outbox::public_outbox_json).collect();
            let ready_approvals: Vec<serde_json::Value> = st
                .outbox_packages
                .iter()
                .filter(|p| p.status == "ready_for_approval")
                .map(outbox::public_outbox_json)
                .collect();
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({ "ok": true, "packages": packages, "readyApprovals": ready_approvals }),
                &cors,
            );
        }
        ("POST", "/api/outbox") if is_local => {
            let body = read_small_body(&mut stream, &head, 512 * 1024);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let target_kind = if v["targetKind"].as_str() == Some("first_time_pickup") {
                "first_time_pickup".to_string()
            } else {
                "paired_device".to_string()
            };
            let storage_mode = if v["storageMode"].as_str() == Some("encrypted_hold") {
                "encrypted_hold".to_string()
            } else {
                "local".to_string()
            };
            let release_policy = if v["releasePolicy"].as_str() == Some("auto_deliver") {
                "auto_deliver".to_string()
            } else {
                "ask_approval".to_string()
            };
            let burn_after_read = v["burnAfterRead"].as_bool().unwrap_or(false);
            let label = v["label"]
                .as_str()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Queued package".into());
            let target_device_id = v["targetDeviceId"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let target_device_name = v["targetDeviceName"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let hold_code = v["holdCode"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let hold_delete_token = v["holdDeleteToken"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let relay_base_url = v["relayBaseUrl"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let stage_dir = v["stageDir"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let now = unix_now();
            let expires_unix = v["expiresUnix"]
                .as_u64()
                .or_else(|| v["ttlSeconds"].as_u64().map(|t| now + t.clamp(300, 7 * 86400)))
                .or_else(|| if storage_mode == "encrypted_hold" { Some(now + 86400) } else { None });
            let pkg_id = v["id"]
                .as_str()
                .map(|s| s.trim().to_string())
                .filter(|s| s.starts_with("obx_") && s.len() <= 40)
                .unwrap_or_else(outbox::generate_outbox_id);
            let raw_items = v["items"].as_array().cloned().unwrap_or_default();
            let mut items: Vec<outbox::OutboxItem> = Vec::new();
            for (idx, rv) in raw_items.into_iter().enumerate() {
                let kind = rv["kind"].as_str().unwrap_or("file").to_string();
                let source_path = rv["sourcePath"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                let (mut size_bytes, mut modified_unix, mut blake3_hex) = (
                    rv["sizeBytes"].as_u64().unwrap_or(0),
                    None,
                    None,
                );
                if storage_mode == "local" && kind == "file" {
                    if let Some(ref sp) = source_path {
                        if let Some((sz, mt, h)) = outbox::quick_file_hash(Path::new(sp)) {
                            size_bytes = sz;
                            modified_unix = Some(mt);
                            blake3_hex = h;
                        }
                    }
                }
                if kind == "url" {
                    let u = rv["url"].as_str().unwrap_or("");
                    if validate_handoff_url(u).is_err() {
                        write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Only http:// and https:// links are allowed." }), &cors);
                        return;
                    }
                }
                let item_id = rv["id"]
                    .as_str()
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("it_{}_{}", idx, random_short_code(6)));
                let name = rv["name"]
                    .as_str()
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| match kind.as_str() {
                        "url" => "Link".into(),
                        "text" => "Note".into(),
                        _ => "Item".into(),
                    });
                let rel_path = rv["relPath"]
                    .as_str()
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| name.clone());
                items.push(outbox::OutboxItem {
                    id: item_id,
                    kind,
                    name,
                    rel_path,
                    source_path,
                    blake3_hex,
                    size_bytes,
                    modified_unix,
                    mime: rv["mime"].as_str().map(|s| s.to_string()),
                    text: rv["text"].as_str().map(|s| s.to_string()),
                    url: rv["url"].as_str().map(|s| s.to_string()),
                    blob_id: rv["blobId"].as_str().map(|s| s.to_string()),
                    file_dek_b64: rv["fileDekB64"].as_str().map(|s| s.to_string()),
                    status: "queued".into(),
                });
            }
            if items.is_empty() {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Add at least one file, folder, note, or link." }), &cors);
                return;
            }
            let pickup_code = if target_kind == "first_time_pickup" {
                Some(hold_code.clone().unwrap_or_else(outbox::generate_pickup_code))
            } else {
                None
            };
            let manifest_frag = v["manifestKeyB64Url"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let pickup_url = pickup_code.as_ref().map(|pc| {
                let base = format!("{}/pickup/{}", relay::guest_connect_base_url(), pc);
                match manifest_frag {
                    Some(ref frag) if storage_mode == "encrypted_hold" && release_policy == "auto_deliver" => {
                        format!("{}#k={}", base, frag)
                    }
                    _ => base,
                }
            });
            let mut pkg = outbox::OutboxPackage {
                id: pkg_id,
                label,
                target_kind,
                target_device_id,
                target_device_name,
                storage_mode,
                release_policy,
                burn_after_read,
                pickup_code,
                pickup_url,
                hold_code,
                hold_delete_token,
                relay_base_url,
                pickup_host_secret: None,
                pickup_released_items: Vec::new(),
                items,
                status: "waiting".into(),
                created_unix: now,
                expires_unix,
                pending_requester: None,
                last_notified_unix: 0,
                stage_dir,
            };
            outbox::refresh_outbox_integrity(&mut pkg);
            let pub_json = outbox::public_outbox_json(&pkg);
            let mut st = state.lock().unwrap();
            st.outbox_packages.insert(0, pkg);
            st.outbox_packages.truncate(120);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "package": pub_json }), &cors);
        }
        ("POST", p) if is_local && p.starts_with("/api/outbox/") && p.ends_with("/approve") => {
            let pkg_id = p
                .trim_start_matches("/api/outbox/")
                .trim_end_matches("/approve")
                .trim_end_matches('/')
                .to_string();
            let body = read_small_body(&mut stream, &head, 64 * 1024);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let selected_ids: HashSet<String> = v["selectedItemIds"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            let remember_device = v["rememberDevice"].as_bool().unwrap_or(false);
            let override_dev_id = v["targetDeviceId"].as_str().map(|s| s.to_string()).filter(|s| !s.is_empty());

            let (released_json, relay_info, pub_json, delivered_count) = {
                let mut st = state.lock().unwrap();
                let staged_dir = st.received_dir.join(".blueink-outbox");
                let now = unix_now();
                let Some(idx) = st.outbox_packages.iter().position(|x| x.id == pkg_id) else {
                    write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Outbox package not found." }), &cors);
                    return;
                };
                outbox::refresh_outbox_integrity(&mut st.outbox_packages[idx]);
                let pkg = st.outbox_packages[idx].clone();
                let target_dev_id = override_dev_id
                    .or_else(|| pkg.target_device_id.clone())
                    .unwrap_or_default();
                let mut effective_dev_id = target_dev_id.clone();

                if remember_device {
                    if let Some(ref req_info) = pkg.pending_requester {
                        let exists = st.paired_devices.iter().any(|d| {
                            d.name.eq_ignore_ascii_case(&req_info.device_name)
                                && d.os_label.eq_ignore_ascii_case(&req_info.os_label)
                        });
                        if !exists {
                            let new_id = format!("dev_{}", random_short_code(8));
                            st.paired_devices.push(PairedDevice {
                                id: new_id.clone(),
                                name: req_info.device_name.clone(),
                                os_label: req_info.os_label.clone(),
                                transport: "relay".into(),
                                guest_pub_hex: req_info.guest_pub_hex.clone(),
                                session_token_hash: None,
                                relay_session_id: req_info.session_id.clone(),
                                verification_code: req_info.verification_code.clone(),
                                allow_clipboard: false,
                                auto_open_links: false,
                                allowed_folder_ids: Vec::new(),
                                paired_unix: now,
                                last_seen_unix: now,
                            });
                            if effective_dev_id.is_empty() {
                                effective_dev_id = new_id;
                            }
                        }
                    }
                }

                let mut released = Vec::new();
                let mut delivered = 0usize;
                let mut relay_send_target: Option<(String, String, String, [u8; 32])> = None;
                let mut dev_name_for_hist = pkg
                    .target_device_name
                    .clone()
                    .or_else(|| pkg.pending_requester.as_ref().map(|r| r.device_name.clone()))
                    .unwrap_or_else(|| "Recipient".into());
                if !effective_dev_id.is_empty() {
                    if let Some(d) = st.paired_devices.iter().find(|x| x.id == effective_dev_id) {
                        dev_name_for_hist = d.name.clone();
                    }
                }

                if let Some(ref req_info) = pkg.pending_requester {
                    if let Some(ref sid) = req_info.session_id {
                        if let Some(ps) = st.pickup_sessions.get(sid) {
                            let ru = pkg
                                .relay_base_url
                                .clone()
                                .unwrap_or_else(|| st.anywhere.relay_url.clone());
                            relay_send_target = Some((
                                ru,
                                format!("pickup-{}", ps.pickup_code),
                                sid.clone(),
                                ps.key,
                            ));
                        }
                    }
                }

                let sender_dev_name = st.identity.device_name.clone();
                let mut new_handoffs: Vec<HandoffItem> = Vec::new();
                let mut new_burns: Vec<BurnSecret> = Vec::new();
                let mut new_offers: Vec<OutboundOffer> = Vec::new();
                let mut new_history: Vec<TransferRecord> = Vec::new();

                for it in &mut st.outbox_packages[idx].items {
                    if it.status == "sent" {
                        continue;
                    }
                    let chosen = selected_ids.is_empty() || selected_ids.contains(&it.id);
                    if !chosen {
                        it.status = "skipped".into();
                        continue;
                    }
                    if it.status == "missing" {
                        continue;
                    }
                    if pkg.storage_mode == "encrypted_hold" {
                        released.push(serde_json::json!({
                            "id": it.id,
                            "kind": it.kind,
                            "name": it.name,
                            "relPath": it.rel_path,
                            "sizeBytes": it.size_bytes,
                            "mime": it.mime,
                            "blobId": it.blob_id,
                            "fileDekB64": it.file_dek_b64,
                            "text": it.text,
                            "url": it.url,
                            "burnAfterRead": pkg.burn_after_read,
                        }));
                        it.status = "sent".into();
                        delivered += 1;
                        continue;
                    }
                    // Local mode release
                    match it.kind.as_str() {
                        "url" => {
                            if let Some(ref u) = it.url {
                                if !effective_dev_id.is_empty() {
                                    new_handoffs.push(HandoffItem {
                                        id: format!("ho_{}", random_short_code(8)),
                                        url: u.clone(),
                                        device_id: effective_dev_id.clone(),
                                        sender_name: sender_dev_name.clone(),
                                        auto_open: false,
                                        created_unix: now,
                                    });
                                }
                                released.push(serde_json::json!({
                                    "id": it.id,
                                    "kind": "url",
                                    "name": it.name,
                                    "url": u,
                                    "sizeBytes": 0,
                                }));
                                it.status = "sent".into();
                                delivered += 1;
                            }
                        }
                        "text" => {
                            if let Some(ref txt) = it.text {
                                if pkg.burn_after_read {
                                    let bid = format!("brn_{}", random_short_code(10));
                                    new_burns.push(BurnSecret {
                                        id: bid.clone(),
                                        text: txt.clone(),
                                        sender_name: sender_dev_name.clone(),
                                        created_unix: now,
                                        expires_unix: now + 300,
                                    });
                                    released.push(serde_json::json!({
                                        "id": it.id,
                                        "kind": "text",
                                        "name": it.name,
                                        "burnId": bid,
                                        "text": txt,
                                        "burnAfterRead": true,
                                        "sizeBytes": txt.len(),
                                    }));
                                } else {
                                    released.push(serde_json::json!({
                                        "id": it.id,
                                        "kind": "text",
                                        "name": it.name,
                                        "text": txt,
                                        "sizeBytes": txt.len(),
                                    }));
                                }
                                it.status = "sent".into();
                                delivered += 1;
                            }
                        }
                        "file" | "folder" => {
                            if let Some(ref sp) = it.source_path {
                                let pb = PathBuf::from(sp);
                                if !pb.exists() {
                                    it.status = "missing".into();
                                    continue;
                                }
                                let (offer_path, offer_name, offer_size, offer_mime, is_temp) = if pb.is_dir() {
                                    let oid = format!("off_{}", random_short_code(10));
                                    let zn = format!("{}.zip", safe_filename(&it.name));
                                    let zp = staged_dir.join(format!("{}_{}", oid, zn));
                                    let _ = fs::create_dir_all(&staged_dir);
                                    match create_folder_zip_file(&pb, &zp) {
                                        Ok(sz) => (zp, zn, sz, "application/zip".into(), true),
                                        Err(_) => {
                                            it.status = "missing".into();
                                            continue;
                                        }
                                    }
                                } else {
                                    let sz = pb.metadata().map(|m| m.len()).unwrap_or(it.size_bytes);
                                    let mime = guess_mime(&pb).to_string();
                                    (pb.clone(), it.name.clone(), sz, mime, false)
                                };
                                let offer_id = format!("off_{}", random_short_code(10));
                                let dev_tag = if effective_dev_id.is_empty() {
                                    pkg.pending_requester
                                        .as_ref()
                                        .and_then(|r| r.session_id.clone())
                                        .unwrap_or_else(|| pkg.id.clone())
                                } else {
                                    effective_dev_id.clone()
                                };
                                new_offers.push(OutboundOffer {
                                    offer_id: offer_id.clone(),
                                    device_id: dev_tag.clone(),
                                    file_name: offer_name.clone(),
                                    file_path: offer_path,
                                    size_bytes: offer_size,
                                    mime: offer_mime.clone(),
                                    created_unix: now,
                                    status: "pending".into(),
                                    burn_after_read: pkg.burn_after_read,
                                    delete_file_on_burn: is_temp,
                                });
                                new_history.push(TransferRecord {
                                    id: offer_id.clone(),
                                    direction: "sent".into(),
                                    device_id: dev_tag,
                                    device_name: dev_name_for_hist.clone(),
                                    file_name: offer_name.clone(),
                                    saved_path: sp.clone(),
                                    size_bytes: offer_size,
                                    status: "pending".into(),
                                    created_unix: now,
                                });
                                released.push(serde_json::json!({
                                    "id": it.id,
                                    "kind": it.kind,
                                    "name": offer_name,
                                    "relPath": it.rel_path,
                                    "offerId": offer_id,
                                    "sizeBytes": offer_size,
                                    "mime": offer_mime,
                                    "burnAfterRead": pkg.burn_after_read,
                                }));
                                it.status = "sent".into();
                                delivered += 1;
                            }
                        }
                        _ => {}
                    }
                }

                for ho in new_handoffs.into_iter().rev() {
                    st.outbound_handoffs.insert(0, ho);
                }
                for bs in new_burns {
                    st.burn_secrets.insert(bs.id.clone(), bs);
                }
                if !new_offers.is_empty() {
                    st.outbound_offers.extend(new_offers);
                }
                for h in new_history.into_iter().rev() {
                    st.transfer_history.insert(0, h);
                }

                st.outbox_packages[idx].pickup_released_items = released.clone();
                st.outbox_packages[idx].status = if delivered > 0 { "completed".into() } else { "waiting".into() };
                st.outbox_packages[idx].pending_requester = None;
                st.transfer_history.truncate(120);
                let pj = outbox::public_outbox_json(&st.outbox_packages[idx]);
                persist_state(&st);
                (released, relay_send_target, pj, delivered)
            };

            if let Some((ru, phrase, sid, key)) = relay_info {
                let frame_json = serde_json::json!({
                    "op": "pickup_release",
                    "ok": true,
                    "packageId": pkg_id,
                    "items": released_json,
                });
                if let Ok(bytes) = serde_json::to_vec(&frame_json) {
                    if let Ok(sealed) = seal_frame(&key, &bytes) {
                        let _ = relay_send_frame(&ru, &phrase, &sid, &B64.encode(&sealed));
                    }
                }
            }

            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({ "ok": true, "deliveredCount": delivered_count, "package": pub_json }),
                &cors,
            );
        }
        ("POST", p) if is_local && p.starts_with("/api/outbox/") && p.ends_with("/decline") => {
            let pkg_id = p
                .trim_start_matches("/api/outbox/")
                .trim_end_matches("/decline")
                .trim_end_matches('/')
                .to_string();
            let mut st = state.lock().unwrap();
            let Some(pkg) = st.outbox_packages.iter_mut().find(|x| x.id == pkg_id) else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Outbox package not found." }), &cors);
                return;
            };
            pkg.pending_requester = None;
            pkg.status = "waiting".into();
            let pj = outbox::public_outbox_json(pkg);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "package": pj }), &cors);
        }
        ("DELETE", p) if is_local && p.starts_with("/api/outbox/") => {
            let pkg_id = p.trim_start_matches("/api/outbox/").to_string();
            let remote_del = {
                let mut st = state.lock().unwrap();
                let removed = st
                    .outbox_packages
                    .iter()
                    .position(|x| x.id == pkg_id)
                    .map(|i| st.outbox_packages.remove(i));
                st.pickup_sessions.retain(|_, s| s.package_id != pkg_id);
                persist_state(&st);
                removed.and_then(|pkg| {
                    outbox::cleanup_package_stage(&pkg);
                    match (pkg.hold_code, pkg.hold_delete_token) {
                        (Some(hc), Some(dt)) => Some((
                            pkg.relay_base_url.unwrap_or_else(|| st.anywhere.relay_url.clone()),
                            hc,
                            dt,
                        )),
                        _ => None,
                    }
                })
            };
            if let Some((rb, hc, dt)) = remote_del {
                let url = format!("{}/relay/hold/{}", rb.trim_end_matches('/'), hc);
                let _ = relay::http_json_request_with_headers("DELETE", &url, &[("X-Delete-Token", dt.as_str())], None);
            }
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors);
        }
        ("GET", "/api/status") if !scoped_only => {
            let space_q = query_param(&head.full_path, "space");
            let sub = query_param(&head.full_path, "sub").unwrap_or_default();
            let now = unix_now();
            let st = state.lock().unwrap();
            let visible_spaces: Vec<SharedSpace> = if is_local {
                st.spaces.clone()
            } else {
                let tok = extract_auth_token(&head, &cookie_hdr).unwrap_or_default();
                let h = hash_session_token(&tok);
                let allowed = st
                    .paired_devices
                    .iter()
                    .find(|d| d.session_token_hash.as_deref() == Some(h.as_str()))
                    .map(|d| d.allowed_folder_ids.clone())
                    .unwrap_or_default();
                st.spaces.iter().filter(|s| allowed.contains(&s.id)).cloned().collect()
            };
            let active_space_opt = space_q
                .as_deref()
                .and_then(|id| visible_spaces.iter().find(|s| s.id == id))
                .or_else(|| visible_spaces.first());
            let (files, active_space_id, perm) = match active_space_opt {
                Some(sp) => (
                    list_dir_entries(Path::new(&sp.root_path), &sub),
                    sp.id.clone(),
                    sp.permission.clone(),
                ),
                None => (Vec::new(), String::new(), "view_only".to_string()),
            };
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
            let devices_json: Vec<_> = if is_local {
                st.paired_devices.iter().map(|d| d.public_json(now)).collect()
            } else {
                Vec::new()
            };
            let mut pending_offer_counts: HashMap<String, usize> = HashMap::new();
            for o in st.outbound_offers.iter().filter(|o| o.status == "pending") {
                *pending_offer_counts.entry(o.device_id.clone()).or_insert(0) += 1;
            }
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
                "pairedCount": st.paired_devices.len(),
                "pendingCount": pending_count,
                "devices": devices_json,
                "pendingOfferCounts": if is_local { serde_json::to_value(&pending_offer_counts).unwrap_or_default() } else { serde_json::json!({}) },
                "transfers": if is_local { serde_json::to_value(&st.transfer_history).unwrap_or_default() } else { serde_json::json!([]) },
                "activeTransfers": if is_local {
                    let list: Vec<_> = st.active_transfers.values().cloned().collect();
                    serde_json::to_value(&list).unwrap_or_default()
                } else {
                    serde_json::json!([])
                },
                "receivedDir": if is_local { Some(st.received_dir.to_string_lossy().to_string()) } else { None },
                "peers": peers_list,
                "spaces": visible_spaces,
                "activeSpaceId": active_space_id,
                "activeSpacePermission": perm,
                "currentSub": sub,
                "files": files,
                "clipboard": if is_local { st.clipboard.clone() } else { String::new() },
                "clipboardSeq": if is_local { st.clipboard_seq } else { 0 },
                "clipboardHistory": if is_local { serde_json::to_value(&st.clipboard_history).unwrap_or_default() } else { serde_json::json!([]) },
                "pendingHandoffs": if is_local { serde_json::to_value(&st.incoming_handoffs).unwrap_or_default() } else { serde_json::json!([]) },
                "anywhere": if is_local { Some(st.anywhere.public_status()) } else { None },
                "tapLink": if is_local { Some(tap_link_json(&st)) } else { None },
                "nearbyVisible": if is_local { st.nearby_visible } else { false },
                "firewall": if is_local { Some(st.cached_firewall.clone()) } else { None },
                "hooks": if is_local { serde_json::to_value(&st.hooks).unwrap_or_default() } else { serde_json::json!([]) },
                "syncRules": if is_local { serde_json::to_value(&st.sync_rules).unwrap_or_default() } else { serde_json::json!([]) },
                "outboxCount": if is_local { st.outbox_packages.iter().filter(|p| matches!(p.status.as_str(), "waiting" | "ready_for_approval" | "sending")).count() } else { 0 },
                "outboxReadyCount": if is_local { st.outbox_packages.iter().filter(|p| p.status == "ready_for_approval").count() } else { 0 },
                "bleEnabled": if is_local { st.ble.enabled } else { false },
                "webdavUrl": st.mount.webdav_endpoint,
                "timeline": st.timeline,
            });
            write_json(&mut stream, "200 OK", &payload, &cors);
        }
        ("GET", "/api/files") => {
            if scoped_only && scoped_link.as_ref().map(|l| l.mode == "drop_box").unwrap_or(false) {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This Drop Box is write-only. You can upload files, not browse existing contents." }), &cors);
                return;
            }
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
            } else if !is_local {
                let tok = extract_auth_token(&head, &cookie_hdr).unwrap_or_default();
                let h = hash_session_token(&tok);
                let allowed = st
                    .paired_devices
                    .iter()
                    .find(|d| d.session_token_hash.as_deref() == Some(h.as_str()))
                    .map(|d| d.allowed_folder_ids.clone())
                    .unwrap_or_default();
                let wanted = space_q.as_deref().unwrap_or("");
                if !wanted.is_empty() && !allowed.contains(&wanted.to_string()) {
                    write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This folder is not shared with your device." }), &cors);
                    return;
                }
                let Some(sp) = st.spaces.iter().find(|s| allowed.contains(&s.id) && (wanted.is_empty() || s.id == wanted)) else {
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "spaceId": "", "permission": "view_only", "currentSub": "", "files": [] }), &cors);
                    return;
                };
                (PathBuf::from(&sp.root_path), sp.permission.clone(), sp.id.clone())
            } else {
                match space_q.as_deref().and_then(|id| st.spaces.iter().find(|s| s.id == id)).or_else(|| st.spaces.first()) {
                    Some(sp) => (PathBuf::from(&sp.root_path), sp.permission.clone(), sp.id.clone()),
                    None => {
                        write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "spaceId": "", "permission": "view_only", "currentSub": "", "files": [] }), &cors);
                        return;
                    }
                }
            };
            let files = list_dir_entries(&root, &sub);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "spaceId": sid, "permission": perm, "currentSub": sub, "files": files }), &cors);
        }
        ("POST", "/api/upload") => {
            let space_q = query_param(&head.full_path, "space");
            let rel_q = query_param(&head.full_path, "relPath");
            let name_q = query_param(&head.full_path, "name");
            let (root, perm, max_bytes, space_id, quota_rem, drop_code) = {
                let st = state.lock().unwrap();
                let (r, p, sid, q_rem, dc) = if scoped_only {
                    let link = scoped_link.as_ref().unwrap();
                    let (sr, _, _) = space_root_for(&st, Some(&link.space_id));
                    let rem = link.max_upload_bytes.map(|cap| cap.saturating_sub(link.received_bytes));
                    (sr, link.permission.clone(), link.space_id.clone(), rem, Some(link.code.clone()))
                } else {
                    let (sr, sp, sid) = space_root_for(&st, space_q.as_deref());
                    (sr, sp, sid, None, None)
                };
                (r, p, st.max_upload_bytes, sid, q_rem, dc)
            };
            if !is_local && perm != "drop_two_way" {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This Shared Space does not allow uploads." }), &cors);
                return;
            }
            let effective_max = quota_rem.map(|rem| rem.min(max_bytes)).unwrap_or(max_bytes);
            if let Some(0) = quota_rem {
                write_json(&mut stream, "413 Payload Too Large", &serde_json::json!({ "ok": false, "error": "This Drop Box has reached its upload limit." }), &cors);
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
            let tx_id = format!("up_{}", random_short_code(6));
            let tx_name = safe_dest.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
            let tx_total = head.content_length;
            let up_res = stream_body_to_file_with_progress(&mut stream, &head, &safe_dest, effective_max, |done| {
                upsert_active_transfer(&state, &tx_id, &tx_name, "incoming", "Connected Device", done, tx_total, "http");
            });
            finish_active_transfer(&state, &tx_id);
            match up_res {
                Ok((written, hash)) => {
                    let mut st = state.lock().unwrap();
                    if let Some(ref dc) = drop_code {
                        if let Some(lnk) = st.share_links.iter_mut().find(|l| l.code == *dc) {
                            lnk.received_bytes = lnk.received_bytes.saturating_add(written);
                        }
                        persist_state(&st);
                    }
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
            if scoped_only && scoped_link.as_ref().map(|l| l.mode == "drop_box").unwrap_or(false) {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This Drop Box is write-only." }), &cors);
                return;
            }
            let space_q = query_param(&head.full_path, "space");
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let inline = query_param(&head.full_path, "inline").as_deref() == Some("1");
            let (root, perm) = {
                let st = state.lock().unwrap();
                if scoped_only {
                    let link = scoped_link.as_ref().unwrap();
                    let (sr, _, _) = space_root_for(&st, Some(&link.space_id));
                    (sr, link.permission.clone())
                } else if !is_local {
                    let tok = extract_auth_token(&head, &cookie_hdr).unwrap_or_default();
                    let h = hash_session_token(&tok);
                    let allowed = st
                        .paired_devices
                        .iter()
                        .find(|d| d.session_token_hash.as_deref() == Some(h.as_str()))
                        .map(|d| d.allowed_folder_ids.clone())
                        .unwrap_or_default();
                    let wanted = space_q.as_deref().unwrap_or("");
                    let Some(sp) = st.spaces.iter().find(|s| allowed.contains(&s.id) && (wanted.is_empty() || s.id == wanted)) else {
                        write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This folder is not shared with your device." }), &cors);
                        return;
                    };
                    (PathBuf::from(&sp.root_path), sp.permission.clone())
                } else {
                    let (r, p, _) = space_root_for(&st, space_q.as_deref());
                    (r, p)
                }
            };
            if !is_local && !inline && perm == "view_only" {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This folder is View Only." }), &cors);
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
            let dl_tx_id = format!("dl_{}", random_short_code(6));
            let dl_name = name.to_string();
            let _ = stream_file_response_with_progress(&mut stream, &target, mime, range_hdr.as_deref(), &extra, |done, total| {
                upsert_active_transfer(&state, &dl_tx_id, &dl_name, "outgoing", "Connected Device", done, total, "lan_turbo");
            });
            finish_active_transfer(&state, &dl_tx_id);
            if scoped_only {
                if let Some(ref link) = scoped_link {
                    if link.burn_after_read {
                        let code_burn = link.code.clone();
                        let mut st = state.lock().unwrap();
                        if let Some(l) = st.share_links.iter_mut().find(|x| x.code == code_burn) {
                            l.consumed = true;
                        }
                        st.scoped_sessions.retain(|_, c| c != &code_burn);
                        persist_state(&st);
                    }
                }
            }
        }
        ("GET", "/api/download/zip") => {
            if scoped_only && scoped_link.as_ref().map(|l| l.mode == "drop_box").unwrap_or(false) {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This Drop Box is write-only." }), &cors);
                return;
            }
            let space_q = query_param(&head.full_path, "space");
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let (root, perm) = {
                let st = state.lock().unwrap();
                let req_tok = extract_auth_token(&head, &cookie_hdr);
                if scoped_only {
                    let link = scoped_link.as_ref().unwrap();
                    let (sr, _, _) = space_root_for(&st, Some(&link.space_id));
                    (sr, link.permission.clone())
                } else if !is_local || req_tok.is_some() {
                    let tok = req_tok.unwrap_or_default();
                    let h = hash_session_token(&tok);
                    let allowed = st
                        .paired_devices
                        .iter()
                        .find(|d| d.session_token_hash.as_deref() == Some(h.as_str()))
                        .map(|d| d.allowed_folder_ids.clone())
                        .unwrap_or_default();
                    let wanted = space_q.as_deref().unwrap_or("");
                    let Some(sp) = st.spaces.iter().find(|s| allowed.contains(&s.id) && (wanted.is_empty() || s.id == wanted)) else {
                        write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This folder is not shared with your device." }), &cors);
                        return;
                    };
                    (PathBuf::from(&sp.root_path), sp.permission.clone())
                } else {
                    let (r, p, _) = space_root_for(&st, space_q.as_deref());
                    (r, p)
                }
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
            if scoped_only && scoped_link.as_ref().map(|l| l.mode == "drop_box").unwrap_or(false) {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "This Drop Box is write-only." }), &cors);
                return;
            }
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
            if !is_local {
                write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Only the host device can delete files." }), &cors);
                return;
            }
            let space_q = query_param(&head.full_path, "space");
            let rel = query_param(&head.full_path, "path").unwrap_or_default();
            let root = {
                let st = state.lock().unwrap();
                let (r, _, _) = space_root_for(&st, space_q.as_deref());
                r
            };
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
            let burn_after_read = v["burnAfterRead"].as_bool().unwrap_or(false);
            let mut st = state.lock().unwrap();
            let mut sender_name = st.identity.device_name.clone();
            if !is_local {
                let tok = extract_auth_token(&head, &cookie_hdr).unwrap_or_default();
                let h = hash_session_token(&tok);
                let found = st
                    .paired_devices
                    .iter()
                    .find(|d| d.session_token_hash.as_deref() == Some(h.as_str()))
                    .map(|d| (d.allow_clipboard, d.name.clone()));
                let Some((allowed, name)) = found else {
                    write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Device not recognized." }), &cors);
                    return;
                };
                if !allowed {
                    write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Clipboard sync is disabled for this device." }), &cors);
                    return;
                }
                sender_name = name;
            }
            if burn_after_read {
                let now = unix_now();
                let ttl = v["ttlSecs"].as_u64().unwrap_or(BURN_DEFAULT_TTL_SECS).clamp(30, 3600);
                let expires = now + ttl;
                let burn_id = format!("burn_{}", random_short_code(10));
                st.burn_secrets.retain(|_, s| s.expires_unix > now);
                st.burn_secrets.insert(
                    burn_id.clone(),
                    BurnSecret {
                        id: burn_id.clone(),
                        text,
                        sender_name: sender_name.clone(),
                        created_unix: now,
                        expires_unix: expires,
                    },
                );
                let entry = ClipboardEntry {
                    id: format!("clip_{}", random_short_code(8)),
                    kind: "burn".into(),
                    text: String::new(),
                    image_id: None,
                    mime: None,
                    size_bytes: None,
                    file_name: None,
                    burn_id: Some(burn_id.clone()),
                    expires_unix: Some(expires),
                    burned: false,
                    sender_name: sender_name.clone(),
                    created_unix: now,
                };
                st.clipboard_history.insert(0, entry.clone());
                st.clipboard_history.truncate(25);
                st.clipboard_seq = st.clipboard_seq.wrapping_add(1);
                if !is_local {
                    st.notification_seq = st.notification_seq.wrapping_add(1);
                    st.last_notification = Some((format!("One-time secret from {}", sender_name), "Open once to view & burn".into()));
                }
                st.timeline.insert(0, "Created burn-after-read secret (5m)".into());
                st.timeline.truncate(20);
                write_json(
                    &mut stream,
                    "200 OK",
                    &serde_json::json!({
                        "ok": true,
                        "burnAfterRead": true,
                        "burnId": burn_id,
                        "expiresUnix": expires,
                        "entry": entry,
                        "clipboardSeq": st.clipboard_seq,
                        "clipboardHistory": st.clipboard_history,
                    }),
                    &cors,
                );
                return;
            }
            push_clipboard_entry(&mut st, &text, &sender_name);
            st.crdt.set("clipboard", &text, unix_now() * 1000, &sender_name);
            if !is_local {
                st.notification_seq = st.notification_seq.wrapping_add(1);
                let preview: String = text.chars().take(60).collect();
                st.last_notification = Some((format!("Clipboard from {}", sender_name), preview));
            }
            st.timeline.insert(0, format!("Clipboard synced ({} chars)", text.chars().count()));
            st.timeline.truncate(20);
            persist_state(&st);
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({
                    "ok": true,
                    "clipboard": st.clipboard,
                    "clipboardSeq": st.clipboard_seq,
                    "clipboardHistory": st.clipboard_history,
                }),
                &cors,
            );
        }
        ("POST", "/api/clipboard/image") if !scoped_only => {
            let ct = head.header("content-type").unwrap_or("").to_ascii_lowercase();
            let raw_name = head
                .header("x-file-name")
                .map(url_decode)
                .or_else(|| query_param(&head.full_path, "name"));
            let mut img_bytes = read_small_body(&mut stream, &head, MAX_CLIPBOARD_IMAGE_BYTES + 1024);
            let mut resolved_name = raw_name;
            if ct.contains("application/json") {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&img_bytes) {
                    if let Some(n) = v["fileName"].as_str() {
                        resolved_name = Some(n.to_string());
                    }
                    let b64_raw = v["dataB64"].as_str().unwrap_or("");
                    let b64_clean = b64_raw.split(',').next_back().unwrap_or(b64_raw);
                    img_bytes = B64.decode(b64_clean.trim()).unwrap_or_default();
                } else {
                    img_bytes.clear();
                }
            }
            let mut st = state.lock().unwrap();
            let mut sender_name = st.identity.device_name.clone();
            if !is_local {
                let tok = extract_auth_token(&head, &cookie_hdr).unwrap_or_default();
                let h = hash_session_token(&tok);
                let found = st
                    .paired_devices
                    .iter()
                    .find(|d| d.session_token_hash.as_deref() == Some(h.as_str()))
                    .map(|d| (d.allow_clipboard, d.name.clone()));
                let Some((allowed, name)) = found else {
                    write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Device not recognized." }), &cors);
                    return;
                };
                if !allowed {
                    write_json(&mut stream, "403 Forbidden", &serde_json::json!({ "ok": false, "error": "Clipboard sync is disabled for this device." }), &cors);
                    return;
                }
                sender_name = name;
            }
            match save_clipboard_image(&mut st, &img_bytes, &sender_name, resolved_name.as_deref()) {
                Ok(entry) => {
                    if !is_local {
                        st.notification_seq = st.notification_seq.wrapping_add(1);
                        st.last_notification = Some((
                            format!("Image from {}", sender_name),
                            entry.file_name.clone().unwrap_or_else(|| "Screenshot".into()),
                        ));
                    }
                    st.timeline.insert(0, format!("Clipboard image synced ({} B)", img_bytes.len()));
                    st.timeline.truncate(20);
                    persist_state(&st);
                    write_json(
                        &mut stream,
                        "200 OK",
                        &serde_json::json!({
                            "ok": true,
                            "entry": entry,
                            "clipboardSeq": st.clipboard_seq,
                            "clipboardHistory": st.clipboard_history,
                        }),
                        &cors,
                    );
                }
                Err(e) => {
                    write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": e }), &cors);
                }
            }
        }
        ("GET", p) if !scoped_only && p.starts_with("/api/clipboard/image/") => {
            let raw_id = p.trim_start_matches("/api/clipboard/image/");
            let Some(clean_id) = sanitize_image_id(raw_id) else {
                write_http_bytes(&mut stream, "400 Bad Request", "text/plain", b"Invalid image id", &cors);
                return;
            };
            let found = {
                let st = state.lock().unwrap();
                find_clipboard_image_path(&clipboard_images_dir(&st), &clean_id)
            };
            let Some((path, mime)) = found else {
                write_http_bytes(&mut stream, "404 Not Found", "text/plain", b"Image not found", &cors);
                return;
            };
            let extra = format!("Cache-Control: private, max-age=3600\r\n{}", cors);
            let _ = stream_file_response(&mut stream, &path, mime, range_hdr.as_deref(), &extra);
        }
        ("DELETE", "/api/clipboard") if is_local => {
            let mut st = state.lock().unwrap();
            let dir = clipboard_images_dir(&st);
            let _ = fs::remove_dir_all(&dir);
            st.clipboard.clear();
            st.clipboard_history.clear();
            st.pending_clip_uploads.clear();
            st.clipboard_seq = st.clipboard_seq.wrapping_add(1);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors);
        }
        ("DELETE", "/api/transfers") if is_local => {
            let mut st = state.lock().unwrap();
            st.transfer_history.clear();
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors);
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
        ("GET", "/api/hooks") if is_local => {
            let st = state.lock().unwrap();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "hooks": st.hooks }), &cors);
        }
        ("POST", "/api/hooks") if is_local => {
            let body = read_small_body(&mut stream, &head, 16 * 1024);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let event = v["event"].as_str().unwrap_or("on_receive").trim().to_string();
            let kind = v["kind"].as_str().unwrap_or("webhook").trim().to_string();
            let target = v["target"].as_str().unwrap_or("").trim().to_string();
            let allow_local = v["allowLocalNetwork"].as_bool().unwrap_or(false);
            if !hooks::valid_hook_event(&event) {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid event (use on_receive, on_pair, or on_drop)" }), &cors);
                return;
            }
            if !hooks::valid_hook_kind(&kind) {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Invalid kind (use webhook or command)" }), &cors);
                return;
            }
            if target.is_empty() {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Target is required" }), &cors);
                return;
            }
            if kind == "webhook" {
                if let Err(err) = hooks::validate_webhook_url(&target, allow_local) {
                    write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": err }), &cors);
                    return;
                }
            }
            let args: Vec<String> = v["args"]
                .as_array()
                .map(|arr| arr.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            let hook = hooks::AutomationHook {
                id: format!("hk_{}", random_short_code(8)),
                name: v["name"].as_str().map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or("Automation Hook").to_string(),
                event,
                kind,
                target,
                args,
                secret: v["secret"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                allow_local_network: allow_local,
                enabled: v["enabled"].as_bool().unwrap_or(true),
                last_run_unix: None,
                last_status: None,
            };
            let mut st = state.lock().unwrap();
            st.hooks.push(hook.clone());
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "hook": hook, "hooks": st.hooks }), &cors);
        }
        ("DELETE", p) if is_local && p.starts_with("/api/hooks/") => {
            let id = p.trim_start_matches("/api/hooks/");
            let mut st = state.lock().unwrap();
            st.hooks.retain(|h| h.id != id);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "hooks": st.hooks }), &cors);
        }
        ("POST", p) if is_local && p.starts_with("/api/hooks/") && p.ends_with("/test") => {
            let id = p.trim_start_matches("/api/hooks/").trim_end_matches("/test").trim_end_matches('/');
            let hook_opt = state.lock().unwrap().hooks.iter().find(|h| h.id == id).cloned();
            let Some(hook) = hook_opt else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Hook not found" }), &cors);
                return;
            };
            let payload = hooks::HookEventPayload {
                event: hook.event.clone(),
                file_name: "blueink-test.txt".into(),
                saved_path: "blueink-test.txt".into(),
                size_bytes: 128,
                device_name: "BlueInk Test".into(),
                drop_code: String::new(),
            };
            let res = hooks::execute_single_hook(&hook, &payload);
            let status_txt = match &res {
                Ok(msg) => format!("ok: {}", msg),
                Err(err) => format!("err: {}", err),
            };
            let mut st = state.lock().unwrap();
            if let Some(h) = st.hooks.iter_mut().find(|x| x.id == id) {
                h.last_run_unix = Some(unix_now());
                h.last_status = Some(status_txt.clone());
            }
            persist_state(&st);
            match res {
                Ok(msg) => write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "status": msg }), &cors),
                Err(err) => write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": err }), &cors),
            }
        }
        ("GET", "/api/sync/rules") if is_local => {
            let st = state.lock().unwrap();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "rules": st.sync_rules }), &cors);
        }
        ("POST", "/api/sync/rules") if is_local => {
            let body = read_small_body(&mut stream, &head, 8192);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let local_path = v["localPath"].as_str().unwrap_or("").trim().to_string();
            let peer_lan_url = v["peerLanUrl"].as_str().unwrap_or("").trim().trim_end_matches('/').to_string();
            if !PathBuf::from(&local_path).is_dir() {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Choose an existing local folder" }), &cors);
                return;
            }
            if !(peer_lan_url.starts_with("http://") || peer_lan_url.starts_with("https://")) {
                write_json(&mut stream, "400 Bad Request", &serde_json::json!({ "ok": false, "error": "Peer URL must start with http:// or https://" }), &cors);
                return;
            }
            let name = v["name"]
                .as_str()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    PathBuf::from(&local_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("SyncFolder")
                        .to_string()
                });
            let rule = autosync::SyncRule {
                id: format!("sy_{}", random_short_code(8)),
                name,
                local_path: fs::canonicalize(&local_path).unwrap_or_else(|_| PathBuf::from(&local_path)).to_string_lossy().to_string(),
                peer_device_id: v["peerDeviceId"].as_str().unwrap_or("").trim().to_string(),
                peer_lan_url,
                direction: if v["direction"].as_str() == Some("two_way") { "two_way".into() } else { "push".into() },
                enabled: v["enabled"].as_bool().unwrap_or(true),
                interval_secs: v["intervalSecs"].as_u64().unwrap_or(15).max(5),
                last_sync_unix: None,
                last_status: None,
                files_synced: 0,
            };
            let mut st = state.lock().unwrap();
            st.sync_rules.push(rule.clone());
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "rule": rule, "rules": st.sync_rules }), &cors);
        }
        ("DELETE", p) if is_local && p.starts_with("/api/sync/rules/") => {
            let id = p.trim_start_matches("/api/sync/rules/");
            let mut st = state.lock().unwrap();
            st.sync_rules.retain(|r| r.id != id);
            persist_state(&st);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "rules": st.sync_rules }), &cors);
        }
        ("POST", p) if is_local && p.starts_with("/api/sync/run/") => {
            let id = p.trim_start_matches("/api/sync/run/");
            let rule_opt = state.lock().unwrap().sync_rules.iter().find(|r| r.id == id).cloned();
            let Some(rule) = rule_opt else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "error": "Sync rule not found" }), &cors);
                return;
            };
            match autosync::sync_rule_once(&state, &rule) {
                Ok(n) => {
                    let mut st = state.lock().unwrap();
                    if let Some(r) = st.sync_rules.iter_mut().find(|x| x.id == id) {
                        r.last_sync_unix = Some(unix_now());
                        r.files_synced = r.files_synced.saturating_add(n);
                        r.last_status = Some(if n == 0 { "up to date".into() } else { format!("synced {} file(s)", n) });
                    }
                    persist_state(&st);
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "filesSynced": n }), &cors);
                }
                Err(err) => {
                    let mut st = state.lock().unwrap();
                    if let Some(r) = st.sync_rules.iter_mut().find(|x| x.id == id) {
                        r.last_sync_unix = Some(unix_now());
                        r.last_status = Some(format!("err: {}", err));
                    }
                    persist_state(&st);
                    write_json(&mut stream, "502 Bad Gateway", &serde_json::json!({ "ok": false, "error": err }), &cors);
                }
            }
        }
        ("GET", "/api/sync/manifest") if !scoped_only => {
            let folder_q = query_param(&head.full_path, "folder").unwrap_or_default();
            let root_opt = {
                let st = state.lock().unwrap();
                st.sync_rules
                    .iter()
                    .find(|r| r.name == folder_q)
                    .map(|r| PathBuf::from(&r.local_path))
                    .or_else(|| {
                        st.spaces
                            .iter()
                            .find(|s| s.name == folder_q)
                            .map(|s| PathBuf::from(&s.root_path))
                    })
                    .or_else(|| {
                        let sub = st.received_dir.join(folder_q.trim_matches('/'));
                        if !folder_q.is_empty() && sub.is_dir() { Some(sub) } else { None }
                    })
            };
            let Some(root) = root_opt else {
                write_json(&mut stream, "404 Not Found", &serde_json::json!({ "ok": false, "files": [] }), &cors);
                return;
            };
            let files = autosync::build_folder_manifest(&root);
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "folder": folder_q, "files": files }), &cors);
        }
        ("GET", "/api/ble/status") if is_local => {
            let mut st = state.lock().unwrap();
            let nearby = st.ble.list_nearby();
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({
                    "ok": true,
                    "enabled": st.ble.enabled,
                    "serviceUuid": ble_proximity::BLUEINK_BLE_SERVICE_UUID,
                    "closeRssiDbm": ble_proximity::BLE_CLOSE_RSSI_DBM,
                    "nearbyCount": nearby.len(),
                    "nearby": nearby,
                }),
                &cors,
            );
        }
        ("POST", "/api/ble/toggle") if is_local => {
            let body = read_small_body(&mut stream, &head, 1024);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut st = state.lock().unwrap();
            st.ble.enabled = v["enabled"].as_bool().unwrap_or(!st.ble.enabled);
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({
                    "ok": true,
                    "enabled": st.ble.enabled,
                    "serviceUuid": ble_proximity::BLUEINK_BLE_SERVICE_UUID,
                }),
                &cors,
            );
        }
        ("POST", "/api/ble/report") if is_local => {
            let body = read_small_body(&mut stream, &head, 4096);
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let fp = v["fingerprintHex"].as_str().unwrap_or("");
            let code = v["pairCode"].as_str().unwrap_or("");
            let name = v["deviceName"].as_str().unwrap_or("Nearby BlueInk Device");
            let rssi = v["rssiDbm"].as_i64().unwrap_or(-90) as i32;
            let mut st = state.lock().unwrap();
            st.ble.record_peer(fp, code, name, rssi);
            let nearby = st.ble.list_nearby();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "nearby": nearby }), &cors);
        }
        ("GET", "/api/ble/nearby") if is_local => {
            let mut st = state.lock().unwrap();
            let nearby = st.ble.list_nearby();
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true, "nearby": nearby }), &cors);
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

#[cfg(target_os = "windows")]
fn mark_file_sparse_windows(file: &File) {
    use std::os::windows::io::AsRawHandle;
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
    #[link(name = "kernel32")]
    extern "system" {
        fn DeviceIoControl(
            h_device: *mut std::ffi::c_void,
            dw_io_control_code: u32,
            lp_in_buffer: *mut std::ffi::c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut std::ffi::c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut std::ffi::c_void,
        ) -> i32;
    }
    let mut returned: u32 = 0;
    unsafe {
        let _ = DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn mark_file_sparse_windows(_file: &File) {}

fn connect_turbo_tcp(addr: &SocketAddr) -> Result<TcpStream, String> {
    let sock = socket2::Socket::new(
        socket2::Domain::for_address(*addr),
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )
    .map_err(|e| format!("Socket init failed: {}", e))?;
    let _ = sock.set_recv_buffer_size(2 * 1024 * 1024);
    let _ = sock.set_send_buffer_size(2 * 1024 * 1024);
    let _ = sock.set_nodelay(true);
    sock.connect_timeout(&(*addr).into(), Duration::from_secs(6))
        .map_err(|e| format!("Connect failed: {}", e))?;
    Ok(sock.into())
}

fn tune_turbo_socket(tcp: &TcpStream) {
    let _ = tcp.set_nodelay(true);
    let sock = socket2::SockRef::from(tcp);
    let _ = sock.set_send_buffer_size(2 * 1024 * 1024);
    let _ = sock.set_recv_buffer_size(2 * 1024 * 1024);
}

fn serve_tcp_connection(
    stream: TcpStream,
    peer: Option<SocketAddr>,
    state: Arc<Mutex<DaemonState>>,
    tls_config: Option<Arc<rustls::ServerConfig>>,
) {
    tune_turbo_socket(&stream);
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
    session_id: &str,
    req: &serde_json::Value,
) -> serde_json::Value {
    let op = req["op"].as_str().unwrap_or("");
    let id = req["id"].clone();
    let now = unix_now();

    // Update heartbeat on every RPC from this relay device
    let (dev_id, dev_name, allow_clip, allowed_ids, was_offline) = {
        let mut st = state.lock().unwrap();
        if let Some(d) = st
            .paired_devices
            .iter_mut()
            .find(|x| x.relay_session_id.as_deref() == Some(session_id))
        {
            let was_offline = now.saturating_sub(d.last_seen_unix) > DEVICE_ONLINE_TTL_SECS;
            d.last_seen_unix = now;
            (d.id.clone(), d.name.clone(), d.allow_clipboard, d.allowed_folder_ids.clone(), was_offline)
        } else {
            (String::new(), "Connected Device".into(), false, Vec::new(), false)
        }
    };
    if !dev_id.is_empty() {
        let mut st = state.lock().unwrap();
        if handle_device_online_outbox(&mut st, &dev_id, &dev_name, now, was_offline) {
            persist_state(&st);
        }
    }

    match op {
        "ping" => {
            let mut st = state.lock().unwrap();
            let pending_offers: Vec<_> = st
                .outbound_offers
                .iter()
                .filter(|o| !dev_id.is_empty() && o.device_id == dev_id && o.status == "pending")
                .map(|o| {
                    serde_json::json!({
                        "offerId": o.offer_id,
                        "fileName": o.file_name,
                        "sizeBytes": o.size_bytes,
                        "mime": o.mime,
                        "burnAfterRead": o.burn_after_read,
                    })
                })
                .collect();
            let pending_handoffs: Vec<_> = if !dev_id.is_empty() {
                let ho: Vec<_> = st.outbound_handoffs.iter().filter(|h| h.device_id == dev_id).cloned().collect();
                st.outbound_handoffs.retain(|h| h.device_id != dev_id);
                ho
            } else {
                Vec::new()
            };
            let shared_count = st.spaces.iter().filter(|s| allowed_ids.contains(&s.id)).count();
            let vcode = st
                .anywhere
                .active_sessions
                .get(session_id)
                .map(|s| derive_verification_code(&s.key));
            let clip_history_json = if allow_clip {
                serde_json::to_value(&st.clipboard_history).unwrap_or_else(|_| serde_json::json!([]))
            } else {
                serde_json::json!([])
            };
            serde_json::json!({
                "op": "pong",
                "ok": true,
                "id": id,
                "deviceName": st.identity.device_name,
                "verificationCode": vcode,
                "allowClipboard": allow_clip,
                "clipboardSeq": if allow_clip { st.clipboard_seq } else { 0 },
                "clipboardText": if allow_clip { st.clipboard.clone() } else { String::new() },
                "clipboardHistory": clip_history_json,
                "sharedFoldersCount": shared_count,
                "pendingOffers": pending_offers,
                "pendingHandoffs": pending_handoffs,
            })
        }
        "disconnect" => {
            let mut st = state.lock().unwrap();
            if let Some(d) = st
                .paired_devices
                .iter_mut()
                .find(|x| x.relay_session_id.as_deref() == Some(session_id))
            {
                d.last_seen_unix = 0;
            }
            st.anywhere.active_sessions.remove(session_id);
            persist_state(&st);
            serde_json::json!({ "op": "disconnect_ok", "ok": true, "id": id })
        }
        "inbox" => {
            let st = state.lock().unwrap();
            let pending_offers: Vec<_> = st
                .outbound_offers
                .iter()
                .filter(|o| !dev_id.is_empty() && o.device_id == dev_id && o.status == "pending")
                .map(|o| {
                    serde_json::json!({
                        "offerId": o.offer_id,
                        "fileName": o.file_name,
                        "sizeBytes": o.size_bytes,
                        "mime": o.mime,
                    })
                })
                .collect();
            serde_json::json!({ "op": "inbox_ok", "ok": true, "id": id, "offers": pending_offers })
        }
        "prepare_folder_zip" => {
            let space_q = req["spaceId"].as_str().unwrap_or("");
            let sub = req["sub"].as_str().unwrap_or("").trim();
            let (root, folder_label, staged_dir, perm) = {
                let st = state.lock().unwrap();
                let Some(sp) = st.spaces.iter().find(|s| allowed_ids.contains(&s.id) && s.id == space_q) else {
                    return serde_json::json!({
                        "op": "error",
                        "ok": false,
                        "id": id,
                        "error": "This folder is not shared with your device.",
                    });
                };
                let sdir = st
                    .state_file
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(|d| d.join("staged"))
                    .unwrap_or_else(|| st.received_dir.join(".blueink-staged"));
                (PathBuf::from(&sp.root_path), sp.name.clone(), sdir, sp.permission.clone())
            };
            if perm == "view_only" {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "Downloads are disabled for this folder.",
                });
            }
            let Some(target) = resolve_jailed_path(&root, sub) else {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "Folder not found.",
                });
            };
            if !target.is_dir() {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "Target is not a folder.",
                });
            }
            let raw_name = if sub.is_empty() {
                folder_label
            } else {
                target
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&folder_label)
                    .to_string()
            };
            let zip_name = format!("{}.zip", safe_filename(&raw_name));
            let offer_id = format!("off_{}", random_short_code(10));
            let zip_path = staged_dir.join(format!("{}_{}", offer_id, zip_name));
            let size_bytes = match create_folder_zip_file(&target, &zip_path) {
                Ok(sz) => sz,
                Err(err) => {
                    return serde_json::json!({
                        "op": "error",
                        "ok": false,
                        "id": id,
                        "error": err,
                    });
                }
            };
            {
                let mut st = state.lock().unwrap();
                st.outbound_offers.push(OutboundOffer {
                    offer_id: offer_id.clone(),
                    device_id: dev_id.clone(),
                    file_name: zip_name.clone(),
                    file_path: zip_path,
                    size_bytes,
                    mime: "application/zip".into(),
                    created_unix: now,
                    status: "pending".into(),
                    burn_after_read: false,
                    delete_file_on_burn: true,
                });
                persist_state(&st);
            }
            serde_json::json!({
                "op": "prepare_folder_zip_ok",
                "ok": true,
                "id": id,
                "offerId": offer_id,
                "fileName": zip_name,
                "sizeBytes": size_bytes,
                "mime": "application/zip",
            })
        }
        "download_offer" => {
            let offer_id = req["offerId"].as_str().unwrap_or("");
            let offset = req["offset"].as_u64().unwrap_or(0);
            let want_len = (req["length"].as_u64().unwrap_or(ANYWHERE_CHUNK_BYTES as u64) as usize)
                .clamp(1, ANYWHERE_CHUNK_BYTES);
            let found = {
                let st = state.lock().unwrap();
                st.outbound_offers
                    .iter()
                    .find(|o| o.offer_id == offer_id && ((!dev_id.is_empty() && o.device_id == dev_id) || o.device_id == session_id))
                    .map(|o| (o.file_path.clone(), o.file_name.clone(), o.mime.clone(), o.status.clone(), o.burn_after_read, o.delete_file_on_burn))
            };
            let Some((fpath, fname, mime, cur_status, burn_after_read, delete_on_burn)) = found else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "File is no longer available." });
            };
            if cur_status == "burned" {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "status": 410, "burned": true, "error": "This one-time file has already been burned." });
            }
            let Ok(mut f) = File::open(&fpath) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Could not read file." });
            };
            let total_size = f.metadata().map(|m| m.len()).unwrap_or(0);
            if offset > total_size {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Offset past end of file." });
            }
            let _ = f.seek(SeekFrom::Start(offset));
            let mut buf = vec![0u8; want_len];
            let read_n = f.read(&mut buf).unwrap_or(0);
            buf.truncate(read_n);
            let eof = offset + (read_n as u64) >= total_size;
            drop(f);
            let tx_id = format!("relay_off_{}", offer_id);
            if eof {
                finish_active_transfer(state, &tx_id);
                let mut st = state.lock().unwrap();
                if let Some(off) = st.outbound_offers.iter_mut().find(|o| o.offer_id == offer_id) {
                    off.status = if burn_after_read { "burned".into() } else { "delivered".into() };
                }
                if let Some(tr) = st.transfer_history.iter_mut().find(|t| t.id == offer_id) {
                    tr.status = "completed".into();
                }
                persist_state(&st);
                if burn_after_read && delete_on_burn {
                    let _ = fs::remove_file(&fpath);
                }
            } else {
                upsert_active_transfer(state, &tx_id, &fname, "outgoing", &dev_name, offset + read_n as u64, total_size, "relay");
            }
            serde_json::json!({
                "op": "download_chunk",
                "ok": true,
                "id": id,
                "offerId": offer_id,
                "offset": offset,
                "readBytes": read_n,
                "totalSize": total_size,
                "eof": eof,
                "name": fname,
                "mime": mime,
                "dataB64": B64.encode(&buf),
            })
        }
        "list" => {
            let space_q = req["spaceId"].as_str().filter(|s| !s.is_empty());
            let sub = req["sub"].as_str().unwrap_or("");
            let st = state.lock().unwrap();
            let visible: Vec<&SharedSpace> = st
                .spaces
                .iter()
                .filter(|s| allowed_ids.contains(&s.id))
                .collect();
            let spaces_json: Vec<_> = visible
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "id": s.id,
                        "name": s.name,
                        "permission": s.permission,
                    })
                })
                .collect();
            let active = match space_q {
                Some(q) => visible.iter().copied().find(|s| s.id == q),
                None => visible.first().copied(),
            };
            let (files, active_space_id, perm) = match active {
                Some(sp) => (
                    list_dir_entries(Path::new(&sp.root_path), sub),
                    sp.id.clone(),
                    sp.permission.clone(),
                ),
                None => (Vec::new(), String::new(), "view_only".into()),
            };
            serde_json::json!({
                "op": "list_ok",
                "ok": true,
                "id": id,
                "deviceName": st.identity.device_name,
                "allowClipboard": allow_clip,
                "spaces": spaces_json,
                "activeSpaceId": active_space_id,
                "permission": perm,
                "currentSub": sub,
                "files": files,
            })
        }
        "download" => {
            let space_q = req["spaceId"].as_str().unwrap_or("");
            let rel = req["path"].as_str().unwrap_or("");
            let inline = req["inline"].as_bool().unwrap_or(false);
            let offset = req["offset"].as_u64().unwrap_or(0);
            let want_len = (req["length"].as_u64().unwrap_or(ANYWHERE_CHUNK_BYTES as u64) as usize)
                .clamp(1, ANYWHERE_CHUNK_BYTES);
            let (root, perm) = {
                let st = state.lock().unwrap();
                let Some(sp) = st.spaces.iter().find(|s| allowed_ids.contains(&s.id) && (space_q.is_empty() || s.id == space_q)) else {
                    return serde_json::json!({
                        "op": "error",
                        "ok": false,
                        "id": id,
                        "error": "This folder is not shared with your device.",
                    });
                };
                (PathBuf::from(&sp.root_path), sp.permission.clone())
            };
            if !inline && perm == "view_only" {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "This folder is View Only.",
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
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Offset past end of file." });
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
            let dl_tx_id = format!("relay_dl_{}", name);
            if eof {
                finish_active_transfer(state, &dl_tx_id);
            } else {
                upsert_active_transfer(state, &dl_tx_id, &name, "outgoing", &dev_name, offset + read_n as u64, total_size, "relay");
            }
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
        "rtc_offer" | "rtc_answer" | "rtc_ice" => {
            let mut st = state.lock().unwrap();
            if st.rtc_inbox.len() >= MAX_RTC_INBOX {
                st.rtc_inbox.pop_front();
            }
            st.rtc_inbox.push_back(serde_json::json!({
                "sessionId": session_id,
                "signal": req,
            }));
            serde_json::json!({ "op": "rtc_queued", "ok": true, "id": id })
        }
        "upload_status" => {
            let to_inbox = req["inbox"].as_bool().unwrap_or(false)
                || req["spaceId"].as_str().map(|s| s.trim().is_empty()).unwrap_or(true);
            let space_q = req["spaceId"].as_str().unwrap_or("");
            let raw_rel = req["relPath"].as_str().unwrap_or("").trim();
            let root = {
                let st = state.lock().unwrap();
                if to_inbox {
                    st.received_dir.clone()
                } else if let Some(sp) = st.spaces.iter().find(|s| allowed_ids.contains(&s.id) && s.id == space_q) {
                    PathBuf::from(&sp.root_path)
                } else {
                    return serde_json::json!({ "op": "upload_status_ok", "ok": true, "id": id, "exists": false, "bytesWritten": 0 });
                }
            };
            let Some(safe_rel) = safe_relative_path(raw_rel) else {
                return serde_json::json!({ "op": "upload_status_ok", "ok": true, "id": id, "exists": false, "bytesWritten": 0 });
            };
            let display_rel = safe_rel.to_string_lossy().replace('\\', "/");
            let Some(safe_dest) = resolve_jailed_write_target(&root, &display_rel) else {
                return serde_json::json!({ "op": "upload_status_ok", "ok": true, "id": id, "exists": false, "bytesWritten": 0 });
            };
            let part = part_path_for(&safe_dest);
            let (exists, bytes_written) = match fs::metadata(&part) {
                Ok(m) if m.is_file() => (true, m.len()),
                _ => (false, 0),
            };
            serde_json::json!({
                "op": "upload_status_ok",
                "ok": true,
                "id": id,
                "exists": exists,
                "bytesWritten": bytes_written,
            })
        }
        "upload_chunk" => {
            let to_inbox = req["inbox"].as_bool().unwrap_or(false)
                || req["spaceId"].as_str().map(|s| s.trim().is_empty()).unwrap_or(true);
            let space_q = req["spaceId"].as_str().unwrap_or("");
            let raw_rel = req["relPath"].as_str().unwrap_or("").trim();
            let offset = req["offset"].as_u64().unwrap_or(0);
            let is_final = req["final"].as_bool().unwrap_or(false);
            let data_b64 = req["dataB64"].as_str().unwrap_or("");
            let (root, max_bytes) = {
                let st = state.lock().unwrap();
                if to_inbox {
                    (st.received_dir.clone(), st.max_upload_bytes)
                } else {
                    let Some(sp) = st.spaces.iter().find(|s| allowed_ids.contains(&s.id) && s.id == space_q) else {
                        return serde_json::json!({
                            "op": "error",
                            "ok": false,
                            "id": id,
                            "error": "This folder is not shared with your device.",
                        });
                    };
                    if sp.permission != "drop_two_way" {
                        return serde_json::json!({
                            "op": "error",
                            "ok": false,
                            "id": id,
                            "error": "Uploads are disabled for this folder.",
                        });
                    }
                    (PathBuf::from(&sp.root_path), st.max_upload_bytes)
                }
            };
            let _ = fs::create_dir_all(&root);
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
                    "error": "Invalid upload data.",
                });
            };
            if offset.saturating_add(bytes.len() as u64) > max_bytes {
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "error": "File exceeds host size limit.",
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
                    "error": "Invalid destination path.",
                });
            };
            let part_dest = part_path_for(&safe_dest);
            let open_res = if offset == 0 {
                fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(&part_dest)
            } else {
                fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(false)
                    .open(&part_dest)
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
                    "error": "Failed to save uploaded chunk.",
                });
            }
            let _ = f.flush();
            drop(f);
            let written = offset + bytes.len() as u64;
            let total_req = req["totalBytes"].as_u64().unwrap_or(0);
            let tx_id = format!("relay_up_{}_{}", session_id, display_rel);
            let tx_fname = safe_dest.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
            if is_final {
                finish_active_transfer(state, &tx_id);
                if let Some(expected) = req["expectedBlake3"].as_str().map(|s| s.trim().to_ascii_lowercase()).filter(|s| s.len() == 64) {
                    match blake3_hex_of_file(&part_dest) {
                        Ok(actual) if actual == expected => {}
                        _ => {
                            let _ = fs::remove_file(&part_dest);
                            return serde_json::json!({
                                "op": "error",
                                "ok": false,
                                "id": id,
                                "error": "Integrity check failed (BLAKE3 mismatch).",
                            });
                        }
                    }
                }
                let _ = fs::remove_file(&safe_dest);
                if fs::rename(&part_dest, &safe_dest).is_err() {
                    return serde_json::json!({
                        "op": "error",
                        "ok": false,
                        "id": id,
                        "error": "Could not finalize uploaded file.",
                    });
                }
                let fname = safe_dest
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                let mut st = state.lock().unwrap();
                record_file_access(&mut st, &display_rel, written);
                st.transfer_history.insert(
                    0,
                    TransferRecord {
                        id: format!("rx_{}", random_short_code(8)),
                        direction: "received".into(),
                        device_id: if dev_id.is_empty() { session_id.to_string() } else { dev_id },
                        device_name: dev_name.clone(),
                        file_name: fname.clone(),
                        saved_path: display_rel.clone(),
                        size_bytes: written,
                        status: "completed".into(),
                        created_unix: now,
                    },
                );
                st.transfer_history.truncate(120);
                st.notification_seq = st.notification_seq.wrapping_add(1);
                st.last_notification = Some(("File received".into(), format!("{} from {}", fname, dev_name)));
                persist_state(&st);
                drop(st);
                hooks::fire_hooks_async(state, hooks::HookEventPayload {
                    event: "on_receive".into(),
                    file_name: fname,
                    saved_path: display_rel.clone(),
                    size_bytes: written,
                    device_name: dev_name,
                    drop_code: String::new(),
                });
            } else {
                upsert_active_transfer(state, &tx_id, &tx_fname, "incoming", &dev_name, written, total_req, "relay");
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
            if !allow_clip {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Clipboard sync is off for this device." });
            }
            let st = state.lock().unwrap();
            serde_json::json!({
                "op": "clipboard_ok",
                "ok": true,
                "id": id,
                "text": st.clipboard.clone(),
                "clipboardSeq": st.clipboard_seq,
                "clipboardHistory": serde_json::to_value(&st.clipboard_history).unwrap_or_else(|_| serde_json::json!([])),
            })
        }
        "clipboard_image_start" => {
            if !allow_clip {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Clipboard sync is off for this device." });
            }
            let total_size = req["sizeBytes"].as_u64().unwrap_or(0);
            if total_size == 0 || total_size > MAX_CLIPBOARD_IMAGE_BYTES as u64 {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Clipboard image must be between 1 byte and 10 MB." });
            }
            let upload_id = req["uploadId"]
                .as_str()
                .and_then(sanitize_image_id)
                .unwrap_or_else(|| format!("cupl_{}", random_short_code(8)));
            let mime = req["mime"].as_str().unwrap_or("image/png").to_string();
            let file_name = req["fileName"].as_str().unwrap_or("clipboard.png").to_string();
            let mut st = state.lock().unwrap();
            st.pending_clip_uploads.retain(|_, u| now.saturating_sub(u.created_unix) <= 300);
            st.pending_clip_uploads.insert(
                upload_id.clone(),
                PendingClipboardImageUpload {
                    upload_id: upload_id.clone(),
                    mime,
                    file_name,
                    sender_name: dev_name,
                    total_size,
                    chunks: HashMap::new(),
                    created_unix: now,
                },
            );
            serde_json::json!({ "op": "clipboard_image_start_ok", "ok": true, "id": id, "uploadId": upload_id })
        }
        "clipboard_image_chunk" => {
            if !allow_clip {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Clipboard sync is off for this device." });
            }
            let Some(upload_id) = req["uploadId"].as_str().and_then(sanitize_image_id) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Invalid uploadId." });
            };
            let seq = req["seq"].as_u64().unwrap_or(0);
            let data_b64 = req["dataB64"].as_str().unwrap_or("");
            let Ok(chunk) = B64.decode(data_b64) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Invalid chunk base64." });
            };
            if chunk.len() > ANYWHERE_CHUNK_BYTES {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Chunk exceeds 128 KB limit." });
            }
            let mut st = state.lock().unwrap();
            let Some(up) = st.pending_clip_uploads.get_mut(&upload_id) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Upload session expired or not found." });
            };
            let cur_bytes: usize = up.chunks.values().map(|c| c.len()).sum();
            if cur_bytes.saturating_add(chunk.len()) > MAX_CLIPBOARD_IMAGE_BYTES {
                st.pending_clip_uploads.remove(&upload_id);
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Image exceeds 10 MB limit." });
            }
            up.chunks.insert(seq, chunk);
            serde_json::json!({ "op": "clipboard_image_chunk_ok", "ok": true, "id": id, "uploadId": upload_id, "seq": seq })
        }
        "clipboard_image_finish" => {
            if !allow_clip {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Clipboard sync is off for this device." });
            }
            let Some(upload_id) = req["uploadId"].as_str().and_then(sanitize_image_id) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Invalid uploadId." });
            };
            let mut st = state.lock().unwrap();
            let Some(up) = st.pending_clip_uploads.remove(&upload_id) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Upload session not found." });
            };
            let mut seqs: Vec<u64> = up.chunks.keys().copied().collect();
            seqs.sort_unstable();
            let mut full = Vec::with_capacity(up.total_size as usize);
            for s in seqs {
                if let Some(part) = up.chunks.get(&s) {
                    full.extend_from_slice(part);
                }
            }
            match save_clipboard_image(&mut st, &full, &up.sender_name, Some(&up.file_name)) {
                Ok(entry) => {
                    st.notification_seq = st.notification_seq.wrapping_add(1);
                    st.last_notification = Some((
                        format!("Image from {}", up.sender_name),
                        entry.file_name.clone().unwrap_or_else(|| "Screenshot".into()),
                    ));
                    st.timeline.insert(0, format!("Clipboard image synced ({} B)", full.len()));
                    st.timeline.truncate(20);
                    persist_state(&st);
                    serde_json::json!({
                        "op": "clipboard_image_finish_ok",
                        "ok": true,
                        "id": id,
                        "imageId": entry.image_id,
                        "entry": entry,
                        "clipboardSeq": st.clipboard_seq,
                    })
                }
                Err(e) => serde_json::json!({ "op": "error", "ok": false, "id": id, "error": e }),
            }
        }
        "clipboard_image_get" => {
            if !allow_clip {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Clipboard sync is off for this device." });
            }
            let Some(image_id) = req["imageId"].as_str().and_then(sanitize_image_id) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Invalid imageId." });
            };
            let offset = req["offset"].as_u64().unwrap_or(0);
            let want_len = (req["chunkSize"].as_u64().unwrap_or(ANYWHERE_CHUNK_BYTES as u64) as usize)
                .clamp(1, ANYWHERE_CHUNK_BYTES);
            let found = {
                let st = state.lock().unwrap();
                find_clipboard_image_path(&clipboard_images_dir(&st), &image_id)
            };
            let Some((path, mime)) = found else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Clipboard image not found." });
            };
            let Ok(mut f) = File::open(&path) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Could not open clipboard image." });
            };
            let total_size = f.metadata().map(|m| m.len()).unwrap_or(0);
            if offset > total_size {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Offset past end of image." });
            }
            let _ = f.seek(SeekFrom::Start(offset));
            let mut buf = vec![0u8; want_len];
            let read_n = f.read(&mut buf).unwrap_or(0);
            buf.truncate(read_n);
            let eof = offset + (read_n as u64) >= total_size;
            serde_json::json!({
                "op": "clipboard_image_chunk_data",
                "ok": true,
                "id": id,
                "imageId": image_id,
                "mime": mime,
                "sizeBytes": total_size,
                "offset": offset,
                "readBytes": read_n,
                "eof": eof,
                "dataB64": B64.encode(&buf),
            })
        }
        "clipboard_set" => {
            if !allow_clip {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Clipboard sync is off for this device." });
            }
            let text = req["text"].as_str().unwrap_or("").chars().take(64 * 1024).collect::<String>();
            let burn_after_read = req["burnAfterRead"].as_bool().unwrap_or(false);
            let mut st = state.lock().unwrap();
            if burn_after_read {
                let ttl = req["ttlSecs"].as_u64().unwrap_or(BURN_DEFAULT_TTL_SECS).clamp(30, 3600);
                let expires = now + ttl;
                let burn_id = format!("burn_{}", random_short_code(10));
                st.burn_secrets.retain(|_, s| s.expires_unix > now);
                st.burn_secrets.insert(
                    burn_id.clone(),
                    BurnSecret {
                        id: burn_id.clone(),
                        text,
                        sender_name: dev_name.clone(),
                        created_unix: now,
                        expires_unix: expires,
                    },
                );
                let entry = ClipboardEntry {
                    id: format!("clip_{}", random_short_code(8)),
                    kind: "burn".into(),
                    text: String::new(),
                    image_id: None,
                    mime: None,
                    size_bytes: None,
                    file_name: None,
                    burn_id: Some(burn_id.clone()),
                    expires_unix: Some(expires),
                    burned: false,
                    sender_name: dev_name.clone(),
                    created_unix: now,
                };
                st.clipboard_history.insert(0, entry);
                st.clipboard_history.truncate(25);
                st.clipboard_seq = st.clipboard_seq.wrapping_add(1);
                st.notification_seq = st.notification_seq.wrapping_add(1);
                st.last_notification = Some((format!("One-time secret from {}", dev_name), "Open once to view & burn".into()));
                return serde_json::json!({
                    "op": "clipboard_ok",
                    "ok": true,
                    "id": id,
                    "burnAfterRead": true,
                    "burnId": burn_id,
                    "expiresUnix": expires,
                    "clipboardSeq": st.clipboard_seq,
                });
            }
            let now_ms = unix_now() * 1000;
            push_clipboard_entry(&mut st, &text, &dev_name);
            st.crdt.set("clipboard", &text, now_ms, &dev_name);
            st.notification_seq = st.notification_seq.wrapping_add(1);
            let preview: String = text.chars().take(60).collect();
            st.last_notification = Some((format!("Clipboard from {}", dev_name), preview));
            persist_state(&st);
            serde_json::json!({
                "op": "clipboard_ok",
                "ok": true,
                "id": id,
                "text": text,
                "clipboardSeq": st.clipboard_seq,
            })
        }
        "burn_read" => {
            let bid = req["burnId"].as_str().unwrap_or("").trim();
            let mut st = state.lock().unwrap();
            st.burn_secrets.retain(|_, s| s.expires_unix > now);
            let Some(secret) = st.burn_secrets.remove(bid) else {
                for entry in st.clipboard_history.iter_mut() {
                    if entry.burn_id.as_deref() == Some(bid) {
                        entry.burned = true;
                        entry.text.clear();
                    }
                }
                return serde_json::json!({
                    "op": "error",
                    "ok": false,
                    "id": id,
                    "status": 410,
                    "burned": true,
                    "error": "This secret has already been viewed or expired.",
                });
            };
            for entry in st.clipboard_history.iter_mut() {
                if entry.burn_id.as_deref() == Some(bid) {
                    entry.burned = true;
                    entry.text.clear();
                }
            }
            st.clipboard_seq = st.clipboard_seq.wrapping_add(1);
            serde_json::json!({
                "op": "burn_read_ok",
                "ok": true,
                "id": id,
                "burnId": secret.id,
                "text": secret.text,
                "senderName": secret.sender_name,
                "burned": true,
            })
        }
        "handoff_url" => {
            let raw_url = req["url"].as_str().unwrap_or("");
            let safe_url = match validate_handoff_url(raw_url) {
                Ok(u) => u,
                Err(e) => {
                    return serde_json::json!({ "op": "error", "ok": false, "id": id, "status": 400, "error": e });
                }
            };
            let mut st = state.lock().unwrap();
            let auto_open = st
                .paired_devices
                .iter()
                .find(|d| d.id == dev_id)
                .map(|d| d.auto_open_links)
                .unwrap_or(false);
            let item = HandoffItem {
                id: format!("ho_{}", random_short_code(8)),
                url: safe_url.clone(),
                device_id: "host".into(),
                sender_name: dev_name.clone(),
                auto_open,
                created_unix: now,
            };
            st.incoming_handoffs.insert(0, item.clone());
            st.incoming_handoffs.truncate(20);
            st.notification_seq = st.notification_seq.wrapping_add(1);
            st.last_notification = Some((format!("Link from {}", dev_name), safe_url));
            serde_json::json!({
                "op": "handoff_ok",
                "ok": true,
                "id": id,
                "handoff": item,
            })
        }
        "handoff_dismiss" => {
            let hid = req["handoffId"].as_str().unwrap_or("").trim();
            if !hid.is_empty() {
                let mut st = state.lock().unwrap();
                st.incoming_handoffs.retain(|h| h.id != hid);
            }
            serde_json::json!({ "op": "handoff_dismiss_ok", "ok": true, "id": id })
        }
        _ => serde_json::json!({
            "op": "error",
            "ok": false,
            "id": id,
            "error": format!("Unsupported request: {}", op),
        }),
    }
}

fn handle_drop_box_rpc(
    state: &Arc<Mutex<DaemonState>>,
    session_id: &str,
    req: &serde_json::Value,
) -> serde_json::Value {
    let op = req["op"].as_str().unwrap_or("");
    let id = req["id"].clone();
    let now = unix_now();

    let Some((code, unlocked)) = state
        .lock()
        .unwrap()
        .drop_sessions
        .get(session_id)
        .map(|s| (s.code.clone(), s.unlocked))
    else {
        return serde_json::json!({ "op": "error", "ok": false, "id": id, "status": 403, "error": "Drop Box session not found." });
    };

    let (space_id, space_name, root, requires_pin, pin_hash, max_upload_bytes, received_bytes, expired, host_name) = {
        let st = state.lock().unwrap();
        let Some(link) = st.share_links.iter().find(|l| l.code == code && l.mode == "drop_box") else {
            return serde_json::json!({ "op": "error", "ok": false, "id": id, "status": 404, "error": "Drop Box link has been revoked." });
        };
        let is_exp = link.consumed || !link.expires_unix.map(|e| e > now).unwrap_or(true);
        let sp = st.spaces.iter().find(|s| s.id == link.space_id);
        let sname = sp.map(|s| s.name.clone()).unwrap_or_else(|| "Drop Box".into());
        let r = sp.map(|s| PathBuf::from(&s.root_path)).unwrap_or_else(|| st.received_dir.clone());
        (
            link.space_id.clone(),
            sname,
            r,
            link.pin_hash.is_some(),
            link.pin_hash.clone(),
            link.max_upload_bytes,
            link.received_bytes,
            is_exp,
            st.identity.device_name.clone(),
        )
    };

    if expired {
        return serde_json::json!({ "op": "error", "ok": false, "id": id, "status": 410, "error": "This Drop Box link has expired." });
    }

    match op {
        "drop_meta" => serde_json::json!({
            "op": "drop_meta_ok",
            "ok": true,
            "id": id,
            "code": code,
            "spaceName": space_name,
            "hostDeviceName": host_name,
            "requiresPin": requires_pin && !unlocked,
            "unlocked": !requires_pin || unlocked,
            "maxUploadBytes": max_upload_bytes,
            "receivedBytes": received_bytes,
            "writeOnly": true,
        }),
        "drop_unlock" => {
            if let Some(ref ph) = pin_hash {
                let pin = req["pin"].as_str().unwrap_or("").trim();
                if !ct_eq(&hash_session_token(pin), ph) {
                    return serde_json::json!({ "op": "error", "ok": false, "id": id, "status": 401, "error": "Incorrect PIN." });
                }
            }
            if let Some(s) = state.lock().unwrap().drop_sessions.get_mut(session_id) {
                s.unlocked = true;
            }
            serde_json::json!({ "op": "drop_unlock_ok", "ok": true, "id": id, "unlocked": true })
        }
        "upload_status" => {
            if requires_pin && !unlocked {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "status": 401, "error": "Enter the PIN to upload." });
            }
            let raw_rel = req["relPath"].as_str().unwrap_or("").trim();
            let Some(safe_rel) = safe_relative_path(raw_rel) else {
                return serde_json::json!({ "op": "upload_status_ok", "ok": true, "id": id, "exists": false, "bytesWritten": 0 });
            };
            let display_rel = safe_rel.to_string_lossy().replace('\\', "/");
            let Some(safe_dest) = resolve_jailed_write_target(&root, &display_rel) else {
                return serde_json::json!({ "op": "upload_status_ok", "ok": true, "id": id, "exists": false, "bytesWritten": 0 });
            };
            let part = part_path_for(&safe_dest);
            let (exists, bytes_written) = match fs::metadata(&part) {
                Ok(m) if m.is_file() => (true, m.len()),
                _ => (false, 0),
            };
            serde_json::json!({ "op": "upload_status_ok", "ok": true, "id": id, "exists": exists, "bytesWritten": bytes_written })
        }
        "upload_chunk" => {
            if requires_pin && !unlocked {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "status": 401, "error": "Enter the PIN to upload." });
            }
            let raw_rel = req["relPath"].as_str().unwrap_or("").trim();
            let offset = req["offset"].as_u64().unwrap_or(0);
            let is_final = req["final"].as_bool().unwrap_or(false);
            let data_b64 = req["dataB64"].as_str().unwrap_or("");
            let Some(safe_rel) = safe_relative_path(raw_rel) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Invalid file path." });
            };
            let Ok(bytes) = B64.decode(data_b64) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Invalid upload chunk." });
            };
            if let Some(cap) = max_upload_bytes {
                if received_bytes.saturating_add(bytes.len() as u64) > cap {
                    return serde_json::json!({ "op": "error", "ok": false, "id": id, "status": 413, "error": "This Drop Box has reached its upload limit." });
                }
            }
            let _ = fs::create_dir_all(&root);
            let display_rel = safe_rel.to_string_lossy().replace('\\', "/");
            let dest = root.join(&safe_rel);
            if let Some(parent) = dest.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let Some(safe_dest) = resolve_jailed_write_target(&root, &display_rel) else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Invalid destination path." });
            };
            let part_dest = part_path_for(&safe_dest);
            let Ok(mut f) = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(offset == 0)
                .open(&part_dest)
            else {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Could not write uploaded file." });
            };
            if f.seek(SeekFrom::Start(offset)).is_err() || f.write_all(&bytes).is_err() {
                return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Failed to save chunk." });
            }
            let _ = f.flush();
            drop(f);
            let written = offset + bytes.len() as u64;
            let total_req = req["totalBytes"].as_u64().unwrap_or(0);
            let drop_tx_id = format!("drop_up_{}_{}", code, display_rel);
            let drop_fname = safe_dest.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
            if is_final {
                finish_active_transfer(state, &drop_tx_id);
                if let Some(expected) = req["expectedBlake3"].as_str().map(|s| s.trim().to_ascii_lowercase()).filter(|s| s.len() == 64) {
                    match blake3_hex_of_file(&part_dest) {
                        Ok(actual) if actual == expected => {}
                        _ => {
                            let _ = fs::remove_file(&part_dest);
                            return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Integrity check failed (BLAKE3 mismatch)." });
                        }
                    }
                }
                let _ = fs::remove_file(&safe_dest);
                if fs::rename(&part_dest, &safe_dest).is_err() {
                    return serde_json::json!({ "op": "error", "ok": false, "id": id, "error": "Could not finalize dropped file." });
                }
                let fname = safe_dest.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                let mut st = state.lock().unwrap();
                if let Some(lnk) = st.share_links.iter_mut().find(|l| l.code == code) {
                    lnk.received_bytes = lnk.received_bytes.saturating_add(written);
                }
                record_file_access(&mut st, &display_rel, written);
                st.transfer_history.insert(
                    0,
                    TransferRecord {
                        id: format!("drop_{}", random_short_code(8)),
                        direction: "received".into(),
                        device_id: format!("drop:{}", code),
                        device_name: format!("Drop Box ({})", space_name),
                        file_name: fname.clone(),
                        saved_path: display_rel.clone(),
                        size_bytes: written,
                        status: "completed".into(),
                        created_unix: now,
                    },
                );
                st.transfer_history.truncate(120);
                st.notification_seq = st.notification_seq.wrapping_add(1);
                st.last_notification = Some(("Drop Box file received".into(), format!("{} → {}", fname, space_name)));
                persist_state(&st);
                drop(st);
                hooks::fire_hooks_async(state, hooks::HookEventPayload {
                    event: "on_drop".into(),
                    file_name: fname,
                    saved_path: display_rel.clone(),
                    size_bytes: written,
                    device_name: format!("Drop Box ({})", space_name),
                    drop_code: code.to_string(),
                });
            } else {
                upsert_active_transfer(state, &drop_tx_id, &drop_fname, "incoming", &format!("Drop Box ({})", space_name), written, total_req, "drop_box");
            }
            serde_json::json!({
                "op": "upload_ok",
                "ok": true,
                "id": id,
                "spaceId": space_id,
                "relativePath": display_rel,
                "writtenBytes": written,
                "done": is_final,
            })
        }
        // Strictly write-only: block listing, reading, clipboard, and handoff on Drop Box rooms!
        _ => serde_json::json!({
            "op": "error",
            "ok": false,
            "id": id,
            "status": 403,
            "error": "This Drop Box is write-only. Browsing and downloading are disabled.",
        }),
    }
}

fn anywhere_worker_tick(state: &Arc<Mutex<DaemonState>>, poll_pending_now: bool) -> bool {
    let snapshot = {
        let st = state.lock().unwrap();
        let now = unix_now();
        let has_drops = st.share_links.iter().any(|l| {
            l.mode == "drop_box"
                && !l.consumed
                && l.relay_phrase.is_some()
                && l.expires_unix.map(|e| e > now).unwrap_or(true)
        });
        let any_active = st.anywhere.enabled
            || st.tap_enabled
            || has_drops
            || !st.anywhere.active_sessions.is_empty()
            || !st.drop_sessions.is_empty();
        if !any_active {
            return false;
        }
        let sessions: Vec<(String, [u8; 32], u64, String)> = st
            .anywhere
            .active_sessions
            .iter()
            .map(|(sid, s)| {
                (
                    sid.clone(),
                    s.key,
                    s.last_guest_seq,
                    if s.phrase.is_empty() {
                        st.anywhere.phrase.clone()
                    } else {
                        s.phrase.clone()
                    },
                )
            })
            .collect();
        (
            st.anywhere.relay_url.clone(),
            st.anywhere.enabled,
            st.anywhere.phrase.clone(),
            st.anywhere.host_secret.clone(),
            st.tap_enabled,
            st.tap_token.clone(),
            st.tap_host_secret.clone(),
            st.anywhere.keypair.public_hex(),
            st.identity.device_name.clone(),
            sessions,
        )
    };

    let (
        relay_url,
        anywhere_enabled,
        phrase,
        host_secret_opt,
        tap_enabled,
        tap_token,
        tap_secret_opt,
        host_pub_hex,
        host_dev_name,
        sessions,
    ) = snapshot;
    let mut did_activity = false;

    // Auto-register persistent NFC Tap Link room once on boot if enabled
    let effective_tap_secret = if tap_enabled {
        match tap_secret_opt {
            Some(s) => Some(s),
            None => match relay_register_room(&relay_url, &tap_token, &host_pub_hex, &host_dev_name, current_os_label()) {
                Ok(secret) => {
                    let mut st = state.lock().unwrap();
                    st.tap_host_secret = Some(secret.clone());
                    st.tap_connected = true;
                    st.tap_last_error = None;
                    Some(secret)
                }
                Err(err) => {
                    let mut st = state.lock().unwrap();
                    st.tap_connected = false;
                    st.tap_last_error = Some(err);
                    None
                }
            },
        }
    } else {
        None
    };

    if poll_pending_now && anywhere_enabled {
        let (want_ping, host_secret_copy) = {
            let st = state.lock().unwrap();
            let due = st.nearby_visible && unix_now().saturating_sub(st.last_nearby_ping_unix) >= 15;
            (due, st.anywhere.host_secret.clone())
        };
        if want_ping {
            if let Some(ref hs) = host_secret_copy {
                if relay_ping_nearby(&relay_url, &phrase, hs, &host_dev_name, current_os_label()).is_ok() {
                    state.lock().unwrap().last_nearby_ping_unix = unix_now();
                }
            }
        }
        if let Some(ref host_secret) = host_secret_opt {
            match relay_fetch_pending(&relay_url, &phrase, host_secret) {
                Ok(pend) => {
                    let mut st = state.lock().unwrap();
                    st.anywhere.connected = true;
                    st.anywhere.last_error = None;
                    let now = unix_now();
                    for req in pend {
                        if !st.pending_requests.iter().any(|r| r.req_id == req.req_id) {
                            let vcode = parse_public_key_hex(&req.guest_pub_hex).map(|gpk| {
                                let k = st.anywhere.keypair.derive_session_key(&gpk, &phrase);
                                derive_verification_code(&k)
                            });
                            st.pending_requests.push(PendingConsentRequest {
                                req_id: req.req_id,
                                peer_ip: "Anywhere Relay".into(),
                                device_name: req.device_name.clone(),
                                os_label: req.os_label,
                                mode: "anywhere".into(),
                                summary: "Wants to connect and share files".into(),
                                total_bytes: 0,
                                file_count: 0,
                                status: "pending".into(),
                                issued_session_token: None,
                                source: "relay".into(),
                                guest_pub_hex: Some(req.guest_pub_hex),
                                room_phrase: Some(phrase.clone()),
                                verification_code: vcode,
                                caller_lan_url: None,
                                created_unix: now,
                            });
                            st.notification_seq = st.notification_seq.wrapping_add(1);
                            st.last_notification = Some(("Connection request".into(), format!("{} wants to connect", req.device_name)));
                            st.timeline.insert(0, format!("{} wants to connect", req.device_name));
                            st.timeline.truncate(20);
                            did_activity = true;
                        }
                    }
                }
                Err(err) => {
                    let should_rereg = err.to_ascii_lowercase().contains("room not found")
                        || err.to_ascii_lowercase().contains("expired");
                    {
                        let mut st = state.lock().unwrap();
                        st.anywhere.connected = false;
                        st.anywhere.last_error = Some(err);
                    }
                    if should_rereg {
                        if let Ok(new_secret) = relay_register_room(&relay_url, &phrase, &host_pub_hex, &host_dev_name, current_os_label()) {
                            let mut st = state.lock().unwrap();
                            st.anywhere.host_secret = Some(new_secret);
                            st.anywhere.connected = true;
                            st.anywhere.last_error = None;
                        }
                    }
                }
            }
        }
    }

    if poll_pending_now && tap_enabled {
        if let Some(ref tap_secret) = effective_tap_secret {
            match relay_fetch_pending(&relay_url, &tap_token, tap_secret) {
                Ok(pend) => {
                    let mut st = state.lock().unwrap();
                    st.tap_connected = true;
                    st.tap_last_error = None;
                    let now = unix_now();
                    for req in pend {
                        if !st.pending_requests.iter().any(|r| r.req_id == req.req_id) {
                            let vcode = parse_public_key_hex(&req.guest_pub_hex).map(|gpk| {
                                let k = st.anywhere.keypair.derive_session_key(&gpk, &tap_token);
                                derive_verification_code(&k)
                            });
                            st.pending_requests.push(PendingConsentRequest {
                                req_id: req.req_id,
                                peer_ip: "Tap Link".into(),
                                device_name: req.device_name.clone(),
                                os_label: req.os_label,
                                mode: "anywhere".into(),
                                summary: "Tapped your link to connect".into(),
                                total_bytes: 0,
                                file_count: 0,
                                status: "pending".into(),
                                issued_session_token: None,
                                source: "relay_tap".into(),
                                guest_pub_hex: Some(req.guest_pub_hex),
                                room_phrase: Some(tap_token.clone()),
                                verification_code: vcode,
                                caller_lan_url: None,
                                created_unix: now,
                            });
                            st.notification_seq = st.notification_seq.wrapping_add(1);
                            st.last_notification = Some(("Tap link request".into(), format!("{} wants to connect", req.device_name)));
                            st.timeline.insert(0, format!("{} tapped your link", req.device_name));
                            st.timeline.truncate(20);
                            did_activity = true;
                        }
                    }
                }
                Err(err) => {
                    let mut st = state.lock().unwrap();
                    st.tap_last_error = Some(err);
                }
            }
        }
    }

    for (session_id, key, since, sess_phrase) in sessions {
        let Ok(frames) = relay_poll_frames(&relay_url, &sess_phrase, &session_id, since) else {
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
            let (should_ping_nearby, host_sec_for_ping) = {
                let st = state.lock().unwrap();
                let due = st.nearby_visible
                    && st.anywhere.enabled
                    && unix_now().saturating_sub(st.last_nearby_ping_unix) >= 15;
                (due, st.anywhere.host_secret.clone())
            };
            if should_ping_nearby {
                if let Some(ref hs) = host_sec_for_ping {
                    if relay_ping_nearby(&relay_url, &phrase, hs, &host_dev_name, current_os_label()).is_ok() {
                        state.lock().unwrap().last_nearby_ping_unix = unix_now();
                    }
                }
            }
            let rpc_resp = handle_anywhere_rpc(state, &session_id, &rpc_req);
            if rpc_resp["op"].as_str() != Some("rtc_queued") {
                if let Ok(resp_bytes) = serde_json::to_vec(&rpc_resp) {
                    if let Ok(sealed) = seal_frame(&key, &resp_bytes) {
                        let _ = relay_send_frame(&relay_url, &sess_phrase, &session_id, &B64.encode(&sealed));
                    }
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

    // Active Cross-Internet Reverse Drop Box rooms (`drop-<code>`) — auto-approve into isolated write-only drop_sessions
    let drop_links_snap: Vec<(String, String, bool, Option<String>)> = {
        let st = state.lock().unwrap();
        let now = unix_now();
        st.share_links
            .iter()
            .filter(|l| l.mode == "drop_box" && !l.consumed && l.expires_unix.map(|e| e > now).unwrap_or(true))
            .filter_map(|l| {
                l.relay_phrase.as_ref().map(|ph| {
                    (
                        l.code.clone(),
                        ph.clone(),
                        l.pin_hash.is_some(),
                        st.drop_relay_secrets.get(&l.code).cloned(),
                    )
                })
            })
            .collect()
    };

    for (code, dphrase, requires_pin, sec_opt) in drop_links_snap {
        let effective_sec = match sec_opt {
            Some(s) => Some(s),
            None => match relay_register_room(&relay_url, &dphrase, &host_pub_hex, &host_dev_name, current_os_label()) {
                Ok(sec) => {
                    state.lock().unwrap().drop_relay_secrets.insert(code.clone(), sec.clone());
                    Some(sec)
                }
                Err(_) => None,
            },
        };
        if poll_pending_now {
            if let Some(ref dsec) = effective_sec {
                if let Ok(pend) = relay_fetch_pending(&relay_url, &dphrase, dsec) {
                    for req in pend {
                        if let Ok(Some(ghex)) = relay_approve_request(&relay_url, &dphrase, dsec, &req.req_id, true) {
                            if let Some(gpk) = parse_public_key_hex(&ghex) {
                                let mut st = state.lock().unwrap();
                                let key = st.anywhere.keypair.derive_session_key(&gpk, &dphrase);
                                st.drop_sessions.insert(
                                    req.req_id.clone(),
                                    DropBoxSession {
                                        code: code.clone(),
                                        key,
                                        last_guest_seq: 0,
                                        unlocked: !requires_pin,
                                        created_unix: unix_now(),
                                    },
                                );
                                did_activity = true;
                            }
                        }
                    }
                }
            }
        }
        let d_sessions: Vec<(String, [u8; 32], u64)> = {
            let st = state.lock().unwrap();
            st.drop_sessions
                .iter()
                .filter(|(_, s)| s.code == code)
                .map(|(sid, s)| (sid.clone(), s.key, s.last_guest_seq))
                .collect()
        };
        for (sid, key, since) in d_sessions {
            let Ok(frames) = relay_poll_frames(&relay_url, &dphrase, &sid, since) else {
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
                let Ok(raw_ct) = B64.decode(&frame.payload_b64) else { continue };
                let Ok(plain) = open_frame(&key, &raw_ct) else { continue };
                let Ok(rpc_req) = serde_json::from_slice::<serde_json::Value>(&plain) else { continue };
                let rpc_resp = handle_drop_box_rpc(state, &sid, &rpc_req);
                if let Ok(resp_bytes) = serde_json::to_vec(&rpc_resp) {
                    if let Ok(sealed) = seal_frame(&key, &resp_bytes) {
                        let _ = relay_send_frame(&relay_url, &dphrase, &sid, &B64.encode(&sealed));
                    }
                }
            }
            if let Some(sess) = state.lock().unwrap().drop_sessions.get_mut(&sid) {
                if max_seq > sess.last_guest_seq {
                    sess.last_guest_seq = max_seq;
                }
            }
        }
    }

    // Active First-Time Pickup rooms (`pickup-<code>`) — surface approval prompt (ZERO filenames leaked before sender approval)
    let pickup_snap: Vec<(String, String, String, Option<String>)> = {
        let st = state.lock().unwrap();
        let now = unix_now();
        st.outbox_packages
            .iter()
            .filter(|p| {
                p.target_kind == "first_time_pickup"
                    && p.release_policy == "ask_approval"
                    && matches!(p.status.as_str(), "waiting" | "ready_for_approval")
                    && p.expires_unix.map(|e| e > now).unwrap_or(true)
            })
            .filter_map(|p| {
                p.pickup_code.as_ref().map(|pc| {
                    (
                        p.id.clone(),
                        pc.clone(),
                        p.relay_base_url.clone().unwrap_or_else(|| st.anywhere.relay_url.clone()),
                        p.pickup_host_secret.clone(),
                    )
                })
            })
            .collect()
    };

    for (pkg_id, pcode, p_relay, sec_opt) in pickup_snap {
        let pphrase = format!("pickup-{}", pcode);
        let eff_sec = match sec_opt {
            Some(s) => Some(s),
            None => match relay_register_room(&p_relay, &pphrase, &host_pub_hex, &host_dev_name, current_os_label()) {
                Ok(sec) => {
                    let mut st = state.lock().unwrap();
                    if let Some(pkg) = st.outbox_packages.iter_mut().find(|x| x.id == pkg_id) {
                        pkg.pickup_host_secret = Some(sec.clone());
                    }
                    Some(sec)
                }
                Err(_) => None,
            },
        };
        if poll_pending_now {
            if let Some(ref psec) = eff_sec {
                if let Ok(pend) = relay_fetch_pending(&p_relay, &pphrase, psec) {
                    for req in pend {
                        if let Ok(Some(ghex)) = relay_approve_request(&p_relay, &pphrase, psec, &req.req_id, true) {
                            if let Some(gpk) = parse_public_key_hex(&ghex) {
                                let mut st = state.lock().unwrap();
                                let key = st.anywhere.keypair.derive_session_key(&gpk, &pphrase);
                                let vcode = derive_verification_code(&key);
                                let guest_pub_copy = ghex.clone();
                                st.pickup_sessions.insert(
                                    req.req_id.clone(),
                                    PickupRelaySession {
                                        package_id: pkg_id.clone(),
                                        pickup_code: pcode.clone(),
                                        key,
                                        last_guest_seq: 0,
                                        device_name: req.device_name.clone(),
                                        os_label: req.os_label.clone(),
                                        verification_code: vcode.clone(),
                                        guest_pub_hex: ghex,
                                        created_unix: unix_now(),
                                    },
                                );
                                if let Some(pkg) = st.outbox_packages.iter_mut().find(|x| x.id == pkg_id) {
                                    let lbl = pkg.label.clone();
                                    pkg.pending_requester = Some(outbox::PendingPickupRequester {
                                        req_id: req.req_id.clone(),
                                        device_name: req.device_name.clone(),
                                        os_label: req.os_label.clone(),
                                        session_id: Some(req.req_id.clone()),
                                        guest_pub_hex: Some(guest_pub_copy),
                                        verification_code: Some(vcode),
                                        caller_lan_url: None,
                                        requested_unix: unix_now(),
                                    });
                                    pkg.status = "ready_for_approval".into();
                                    pkg.last_notified_unix = unix_now();
                                    st.notification_seq = st.notification_seq.wrapping_add(1);
                                    st.last_notification = Some((
                                        format!("{} is ready for pickup", req.device_name),
                                        format!("Tap to approve & select items from {}", lbl),
                                    ));
                                    persist_state(&st);
                                }
                                did_activity = true;
                            }
                        }
                    }
                }
            }
        }
        let ps_list: Vec<(String, [u8; 32], u64)> = {
            let st = state.lock().unwrap();
            st.pickup_sessions
                .iter()
                .filter(|(_, s)| s.package_id == pkg_id)
                .map(|(sid, s)| (sid.clone(), s.key, s.last_guest_seq))
                .collect()
        };
        for (sid, key, since) in ps_list {
            let Ok(frames) = relay_poll_frames(&p_relay, &pphrase, &sid, since) else {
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
                let Ok(raw_ct) = B64.decode(&frame.payload_b64) else { continue };
                let Ok(plain) = open_frame(&key, &raw_ct) else { continue };
                let Ok(rpc_req) = serde_json::from_slice::<serde_json::Value>(&plain) else { continue };
                let op = rpc_req["op"].as_str().unwrap_or("");
                let rid = rpc_req["id"].clone();
                let resp = match op {
                    "pickup_hello" => {
                        let st = state.lock().unwrap();
                        if let Some(pkg) = st.outbox_packages.iter().find(|x| x.id == pkg_id) {
                            serde_json::json!({
                                "op": "pickup_hello_ok",
                                "ok": true,
                                "id": rid,
                                "waiting": pkg.status != "completed",
                                "senderName": st.identity.device_name,
                                "label": pkg.label,
                                "storageMode": pkg.storage_mode,
                                "holdCode": pkg.hold_code,
                            })
                        } else {
                            serde_json::json!({ "op": "error", "ok": false, "id": rid, "error": "Pickup package removed." })
                        }
                    }
                    "pickup_poll" => {
                        let st = state.lock().unwrap();
                        if let Some(pkg) = st.outbox_packages.iter().find(|x| x.id == pkg_id) {
                            if !pkg.pickup_released_items.is_empty() {
                                serde_json::json!({
                                    "op": "pickup_release",
                                    "ok": true,
                                    "id": rid,
                                    "packageId": pkg.id,
                                    "items": pkg.pickup_released_items,
                                })
                            } else {
                                serde_json::json!({ "op": "pickup_waiting", "ok": true, "id": rid, "waiting": true })
                            }
                        } else {
                            serde_json::json!({ "op": "error", "ok": false, "id": rid, "error": "Pickup package removed." })
                        }
                    }
                    _ => handle_anywhere_rpc(state, &sid, &rpc_req),
                };
                if let Ok(rbytes) = serde_json::to_vec(&resp) {
                    if let Ok(sealed) = seal_frame(&key, &rbytes) {
                        let _ = relay_send_frame(&p_relay, &pphrase, &sid, &B64.encode(&sealed));
                    }
                }
            }
            if let Some(s) = state.lock().unwrap().pickup_sessions.get_mut(&sid) {
                if max_seq > s.last_guest_seq {
                    s.last_guest_seq = max_seq;
                }
            }
        }
    }

    did_activity
}

pub fn spawn_anywhere_worker(state: Arc<Mutex<DaemonState>>) {
    thread::spawn(move || {
        let mut tick: u64 = 0;
        let mut last_active_ms: u64 = 0;
        loop {
            let (enabled, has_sessions) = {
                let st = state.lock().unwrap();
                let now = unix_now();
                let has_drops = st.share_links.iter().any(|l| {
                    l.mode == "drop_box"
                        && !l.consumed
                        && l.relay_phrase.is_some()
                        && l.expires_unix.map(|e| e > now).unwrap_or(true)
                });
                let has_pickups = st.outbox_packages.iter().any(|p| {
                    p.target_kind == "first_time_pickup"
                        && p.release_policy == "ask_approval"
                        && matches!(p.status.as_str(), "waiting" | "ready_for_approval")
                        && p.expires_unix.map(|e| e > now).unwrap_or(true)
                });
                let has = !st.anywhere.active_sessions.is_empty()
                    || !st.drop_sessions.is_empty()
                    || !st.pickup_sessions.is_empty();
                (st.anywhere.enabled || st.tap_enabled || has_drops || has_pickups || has, has)
            };
            if !enabled {
                thread::sleep(Duration::from_millis(1200));
                continue;
            }
            let poll_pending = tick % 4 == 0;
            let active = anywhere_worker_tick(&state, poll_pending);
            tick = tick.wrapping_add(1);
            let now_ms = unix_now_ms();
            if active {
                last_active_ms = now_ms;
                continue;
            } else if now_ms.saturating_sub(last_active_ms) < 2000 {
                thread::sleep(Duration::from_millis(20));
            } else if has_sessions {
                thread::sleep(Duration::from_millis(800));
            } else {
                thread::sleep(Duration::from_millis(2000));
            }
        }
    });
}

/// Pushes a file directly to a peer's `/api/turbo/chunk` endpoint using `TCP_NODELAY`,
/// `1 MiB` buffers, and up to 4 parallel TCP streams for files > 10 MiB.
fn parse_lan_host_port(lan_url: &str) -> Result<(String, u16, String), String> {
    let clean_base = lan_url.trim().trim_end_matches('/');
    let (_, rest) = clean_base
        .split_once("://")
        .ok_or_else(|| "Invalid peer lanUrl".to_string())?;
    let host_port = rest.split('/').next().unwrap_or(rest).to_string();
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(4310)),
        None => (host_port.clone(), 80),
    };
    Ok((host, port, host_port))
}

#[allow(clippy::too_many_arguments)]
fn send_turbo_chunk_keepalive(
    tcp: &mut TcpStream,
    host_port: &str,
    transfer_id: &str,
    rel_path: &str,
    space_id: &str,
    offset: u64,
    total_bytes: u64,
    is_final: bool,
    sender_name: &str,
    auth_tok: &str,
    payload: &[u8],
) -> Result<(), String> {
    let space_q = if space_id.is_empty() {
        String::new()
    } else {
        format!("&space={}", pct_encode(space_id))
    };
    let path_q = format!(
        "/api/turbo/chunk?transferId={}&relPath={}&offset={}&totalBytes={}&final={}&sender={}{}",
        transfer_id,
        pct_encode(rel_path),
        offset,
        total_bytes,
        if is_final { "1" } else { "0" },
        pct_encode(sender_name),
        space_q
    );
    let auth_hdr = if auth_tok.is_empty() {
        String::new()
    } else {
        format!(
            "Cookie: blueink_session={}\r\nX-BlueInk-Device-Token: {}\r\n",
            auth_tok, auth_tok
        )
    };
    let hdr = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
        path_q,
        host_port,
        payload.len(),
        auth_hdr
    );
    tcp.write_all(hdr.as_bytes()).map_err(|e| e.to_string())?;
    if !payload.is_empty() {
        tcp.write_all(payload).map_err(|e| e.to_string())?;
    }
    tcp.flush().map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    let _ = tcp.read_to_end(&mut resp);
    let status_line = String::from_utf8_lossy(&resp).lines().next().unwrap_or("").to_string();
    if !status_line.contains("200") {
        return Err(format!("Peer rejected chunk: {}", status_line));
    }
    Ok(())
}

/// Streams a local file straight to a peer PC's `/api/turbo/chunk` in 1 MiB slices with zero temp copy.
#[allow(clippy::too_many_arguments)]
fn push_stream_lan_zero_copy(
    state: &Arc<Mutex<DaemonState>>,
    lan_url: &str,
    rel_path: &str,
    space_id: &str,
    total_bytes: u64,
    sender_name: &str,
    auth_tok: &str,
    src_file: Option<(File, Option<u64>)>,
) -> Result<u64, String> {
    let Some((mut f, _)) = src_file else {
        return Err("Missing source file".into());
    };
    let (host, port, host_port) = parse_lan_host_port(lan_url)?;
    let addr = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS error: {}", e))?
        .next()
        .ok_or_else(|| "Peer unreachable".to_string())?;
    let transfer_id = format!("zc_{}", random_short_code(8));
    let tx_id = format!("turbo_tx_{}", transfer_id);
    let fname = Path::new(rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();
    upsert_active_transfer(state, &tx_id, &fname, "outgoing", &host, 0, total_bytes, "lan_turbo");
    let mut buf = vec![0u8; 1024 * 1024];
    let mut offset: u64 = 0;
    loop {
        let mut filled = 0usize;
        while filled < buf.len() {
            match f.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) => {
                    finish_active_transfer(state, &tx_id);
                    return Err(e.to_string());
                }
            }
        }
        let is_final = filled < buf.len() || offset + (filled as u64) >= total_bytes;
        let mut tcp = connect_turbo_tcp(&addr)?;
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));
        send_turbo_chunk_keepalive(
            &mut tcp,
            &host_port,
            &transfer_id,
            rel_path,
            space_id,
            offset,
            total_bytes,
            is_final,
            sender_name,
            auth_tok,
            &buf[..filled],
        )
        .inspect_err(|_| {
            finish_active_transfer(state, &tx_id);
        })?;
        offset += filled as u64;
        upsert_active_transfer(state, &tx_id, &fname, "outgoing", &host, offset, total_bytes, "lan_turbo");
        if is_final {
            break;
        }
    }
    finish_active_transfer(state, &tx_id);
    Ok(offset)
}

/// Zero-copy proxy: reads an incoming HTTP request body in 1 MiB slices and forwards each slice
/// straight into the peer PC's `/api/turbo/chunk` without writing any temp file to phone storage.
#[allow(clippy::too_many_arguments)]
fn push_http_body_lan_zero_copy<R: Read>(
    stream: &mut R,
    head: &HttpHead,
    state: &Arc<Mutex<DaemonState>>,
    lan_url: &str,
    rel_path: &str,
    space_id: &str,
    total_hint: u64,
    sender_name: &str,
    auth_tok: &str,
) -> Result<u64, String> {
    let (host, port, host_port) = parse_lan_host_port(lan_url)?;
    let addr = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS error: {}", e))?
        .next()
        .ok_or_else(|| "Peer unreachable".to_string())?;
    let transfer_id = format!("zc_{}", random_short_code(8));
    let tx_id = format!("turbo_tx_{}", transfer_id);
    let fname = Path::new(rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();
    upsert_active_transfer(state, &tx_id, &fname, "outgoing", &host, 0, total_hint, "lan_turbo");

    let content_len = head.content_length;
    let is_chunked = head.is_chunked();
    let mut init_pos = 0usize;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut offset: u64 = 0;
    let mut read_total: u64 = 0;
    let mut eof = false;

    if is_chunked {
        let mut raw_leftover = head.initial_body.clone();
        let read_line = |s: &mut R, leftover: &mut Vec<u8>| -> Result<String, String> {
            loop {
                if let Some(pos) = leftover.iter().position(|&b| b == b'\n') {
                    let line = String::from_utf8_lossy(&leftover[..=pos]).to_string();
                    leftover.drain(..=pos);
                    return Ok(line);
                }
                let mut tmp = [0u8; 4096];
                let n = s.read(&mut tmp).map_err(|e| e.to_string())?;
                if n == 0 {
                    return Err("Unexpected EOF in chunked body".into());
                }
                leftover.extend_from_slice(&tmp[..n]);
            }
        };
        let mut chunk_buf: Vec<u8> = Vec::with_capacity(1024 * 1024);
        loop {
            let sz_line = read_line(stream, &mut raw_leftover)?;
            let sz_hex = sz_line.trim().split(';').next().unwrap_or("0");
            let clen = usize::from_str_radix(sz_hex, 16).map_err(|_| "Invalid chunk size".to_string())?;
            if clen == 0 {
                let mut tcp = connect_turbo_tcp(&addr)?;
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
                let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));
                send_turbo_chunk_keepalive(
                    &mut tcp,
                    &host_port,
                    &transfer_id,
                    rel_path,
                    space_id,
                    offset,
                    offset + chunk_buf.len() as u64,
                    true,
                    sender_name,
                    auth_tok,
                    &chunk_buf,
                )?;
                offset += chunk_buf.len() as u64;
                break;
            }
            let mut rem = clen;
            while rem > 0 {
                if !raw_leftover.is_empty() {
                    let take = rem.min(raw_leftover.len());
                    chunk_buf.extend_from_slice(&raw_leftover[..take]);
                    raw_leftover.drain(..take);
                    rem -= take;
                } else {
                    let mut tmp = vec![0u8; rem.min(256 * 1024)];
                    let n = stream.read(&mut tmp).map_err(|e| e.to_string())?;
                    if n == 0 {
                        return Err("Truncated chunked upload".into());
                    }
                    chunk_buf.extend_from_slice(&tmp[..n]);
                    rem -= n;
                }
                if chunk_buf.len() >= 1024 * 1024 {
                    let mut tcp = connect_turbo_tcp(&addr)?;
                    let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
                    let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));
                    send_turbo_chunk_keepalive(
                        &mut tcp,
                        &host_port,
                        &transfer_id,
                        rel_path,
                        space_id,
                        offset,
                        total_hint.max(offset + chunk_buf.len() as u64),
                        false,
                        sender_name,
                        auth_tok,
                        &chunk_buf,
                    )?;
                    offset += chunk_buf.len() as u64;
                    chunk_buf.clear();
                    upsert_active_transfer(state, &tx_id, &fname, "outgoing", &host, offset, total_hint.max(offset), "lan_turbo");
                }
            }
            let _ = read_line(stream, &mut raw_leftover)?;
        }
        finish_active_transfer(state, &tx_id);
        return Ok(offset);
    }

    while !eof {
        let mut filled = 0usize;
        while filled < buf.len() && read_total < content_len {
            let want = (content_len - read_total).min((buf.len() - filled) as u64) as usize;
            if init_pos < head.initial_body.len() {
                let take = want.min(head.initial_body.len() - init_pos);
                buf[filled..filled + take].copy_from_slice(&head.initial_body[init_pos..init_pos + take]);
                init_pos += take;
                filled += take;
                read_total += take as u64;
            } else {
                match stream.read(&mut buf[filled..filled + want]) {
                    Ok(0) => {
                        eof = true;
                        break;
                    }
                    Ok(n) => {
                        filled += n;
                        read_total += n as u64;
                    }
                    Err(e) => {
                        finish_active_transfer(state, &tx_id);
                        return Err(e.to_string());
                    }
                }
            }
        }
        let is_final = read_total >= content_len || eof;
        let mut tcp = connect_turbo_tcp(&addr)?;
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));
        send_turbo_chunk_keepalive(
            &mut tcp,
            &host_port,
            &transfer_id,
            rel_path,
            space_id,
            offset,
            content_len.max(total_hint),
            is_final,
            sender_name,
            auth_tok,
            &buf[..filled],
        )
        .inspect_err(|_| {
            finish_active_transfer(state, &tx_id);
        })?;
        offset += filled as u64;
        upsert_active_transfer(state, &tx_id, &fname, "outgoing", &host, offset, content_len.max(total_hint), "lan_turbo");
        if is_final {
            break;
        }
    }
    finish_active_transfer(state, &tx_id);
    Ok(offset)
}

pub fn push_file_lan_turbo(
    state: &Arc<Mutex<DaemonState>>,
    lan_url: &str,
    file_path: &Path,
    rel_path: &str,
    total_bytes: u64,
    sender_name: &str,
    cookie: &str,
) -> Result<(), String> {
    let clean_base = lan_url.trim().trim_end_matches('/');
    let (_, rest) = clean_base
        .split_once("://")
        .ok_or_else(|| "Invalid peer lanUrl".to_string())?;
    let host_port = rest.split('/').next().unwrap_or(rest);
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(4310)),
        None => (host_port.to_string(), 80),
    };
    let transfer_id = format!("t_{}", random_short_code(8));
    let fname = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();

    let send_slice = |offset: u64, len: u64, is_final: bool| -> Result<(), String> {
        let addr = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|e| format!("DNS error: {}", e))?
            .next()
            .ok_or_else(|| "Peer unreachable".to_string())?;
        let mut tcp = connect_turbo_tcp(&addr)?;
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));

        let path_q = format!(
            "/api/turbo/chunk?transferId={}&relPath={}&offset={}&totalBytes={}&final={}&sender={}",
            transfer_id,
            pct_encode(rel_path),
            offset,
            total_bytes,
            if is_final { "1" } else { "0" },
            pct_encode(sender_name)
        );
        let cookie_hdr = if cookie.is_empty() {
            String::new()
        } else {
            format!("Cookie: {}\r\n", cookie)
        };
        let hdr = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
            path_q, host_port, len, cookie_hdr
        );
        tcp.write_all(hdr.as_bytes()).map_err(|e| e.to_string())?;
        if len > 0 {
            let mut f = File::open(file_path).map_err(|e| e.to_string())?;
            f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
            let mut rem = len;
            let mut buf = vec![0u8; 1024 * 1024];
            while rem > 0 {
                let want = rem.min(buf.len() as u64) as usize;
                let n = f.read(&mut buf[..want]).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                tcp.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                rem -= n as u64;
            }
        }
        tcp.flush().map_err(|e| e.to_string())?;
        let mut resp = Vec::new();
        let _ = tcp.read_to_end(&mut resp);
        let status_line = String::from_utf8_lossy(&resp).lines().next().unwrap_or("").to_string();
        if !status_line.contains("200") {
            return Err(format!("Peer rejected chunk: {}", status_line));
        }
        Ok(())
    };

    let tx_id = format!("turbo_tx_{}", transfer_id);
    if total_bytes <= 10 * 1024 * 1024 {
        upsert_active_transfer(state, &tx_id, &fname, "outgoing", &host, 0, total_bytes, "lan_turbo");
        send_slice(0, total_bytes, true)?;
        finish_active_transfer(state, &tx_id);
        return Ok(());
    }

    let streams: u64 = 4;
    let slice_sz = total_bytes.div_ceil(streams);
    let mut handles = Vec::new();
    for i in 0..streams {
        let start = i * slice_sz;
        if start >= total_bytes {
            break;
        }
        let len = (total_bytes - start).min(slice_sz);
        let host_c = host.clone();
        let host_port_c = host_port.to_string();
        let rel_c = rel_path.to_string();
        let sender_c = sender_name.to_string();
        let cookie_c = cookie.to_string();
        let tid_c = transfer_id.clone();
        let fp_c = file_path.to_path_buf();
        handles.push(thread::spawn(move || -> Result<(), String> {
            let addr = (host_c.as_str(), port)
                .to_socket_addrs()
                .map_err(|e| e.to_string())?
                .next()
                .ok_or_else(|| "Peer unreachable".to_string())?;
            let mut tcp = connect_turbo_tcp(&addr)?;
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
            let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));
            let path_q = format!(
                "/api/turbo/chunk?transferId={}&relPath={}&offset={}&totalBytes={}&final=0&sender={}",
                tid_c,
                pct_encode(&rel_c),
                start,
                total_bytes,
                pct_encode(&sender_c)
            );
            let cookie_hdr = if cookie_c.is_empty() {
                String::new()
            } else {
                format!("Cookie: {}\r\n", cookie_c)
            };
            let hdr = format!(
                "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
                path_q, host_port_c, len, cookie_hdr
            );
            tcp.write_all(hdr.as_bytes()).map_err(|e| e.to_string())?;
            let mut f = File::open(&fp_c).map_err(|e| e.to_string())?;
            f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
            let mut rem = len;
            let mut buf = vec![0u8; 1024 * 1024];
            while rem > 0 {
                let want = rem.min(buf.len() as u64) as usize;
                let n = f.read(&mut buf[..want]).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                tcp.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                rem -= n as u64;
            }
            tcp.flush().map_err(|e| e.to_string())?;
            let mut resp = Vec::new();
            let _ = tcp.read_to_end(&mut resp);
            let status_line = String::from_utf8_lossy(&resp).lines().next().unwrap_or("").to_string();
            if !status_line.contains("200") {
                return Err(format!("Peer rejected parallel chunk: {}", status_line));
            }
            Ok(())
        }));
    }
    upsert_active_transfer(state, &tx_id, &fname, "outgoing", &host, 0, total_bytes, "lan_turbo");
    for h in handles {
        h.join().map_err(|_| "Turbo stream panicked".to_string())??;
    }
    send_slice(total_bytes, 0, true)?;
    finish_active_transfer(state, &tx_id);
    Ok(())
}

fn pct_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Starts the full BlueInk daemon using an explicit [`DaemonStartConfig`] (allowing Android/iOS
/// to supply app-private data dirs, non-privileged port `4310`, and friendly device name).
pub fn start_daemon_with_config(cfg: DaemonStartConfig) -> Result<DaemonHandle, String> {
    let preferred_port = if cfg!(any(target_os = "android", target_os = "ios")) {
        cfg.preferred_port.or(Some(4310))
    } else {
        cfg.preferred_port
    };
    let (listener, bound_port, is_default_http) = bind_http_listener(preferred_port)?;
    let state_dir = cfg.state_dir.unwrap_or_else(default_state_dir);
    let root_dir = cfg.received_dir.unwrap_or_else(default_shared_dir);
    let _ = fs::create_dir_all(&state_dir);
    let _ = fs::create_dir_all(&root_dir);
    let enable_tls = cfg.enable_tls;
    let open_browser = cfg.open_browser;

    let (tls_config, tls_fingerprint) = if enable_tls {
        let lan_ip = pick_best_lan_ip(None);
        let host = cfg
            .device_name
            .clone()
            .or_else(|| env::var("COMPUTERNAME").ok())
            .or_else(|| env::var("HOSTNAME").ok())
            .unwrap_or_else(|| "blueink".into());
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
        root_dir.clone(),
        Some(state_dir),
        enable_tls,
        tls_fingerprint,
    );
    initial.received_dir = root_dir;
    if let Some(name) = cfg.device_name.filter(|s| !s.trim().is_empty()) {
        initial.identity = DeviceIdentity::from_secret_bytes(&name, initial.identity.secret_bytes());
    }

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
    autosync::spawn_autosync_worker(Arc::clone(&state));

    // Lightweight 2.5s background network watcher so hotspot / Wi-Fi / USB-tether IP switches
    // propagate live in < 4 seconds with zero restart.
    let net_watch_state = Arc::clone(&state);
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(2500));
        let _ = refresh_network_if_changed(&net_watch_state);
    });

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

/// Convenience wrapper starting the BlueInk daemon with default paths.
pub fn start_daemon(preferred_port: Option<u16>, enable_tls: bool, open_browser: bool) -> Result<DaemonHandle, String> {
    start_daemon_with_config(DaemonStartConfig {
        preferred_port,
        enable_tls,
        open_browser,
        ..DaemonStartConfig::default()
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
        {
            let mut st = state.lock().unwrap();
            st.mount.root_dir = base.clone();
            st.received_dir = base.clone();
            st.spaces.push(SharedSpace {
                id: "test_sp".into(),
                name: "Test".into(),
                root_path: base.to_string_lossy().to_string(),
                permission: "drop_two_way".into(),
                created_unix: unix_now(),
            });
        }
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
    fn anywhere_worker_enforces_zero_exposure_and_two_way_push() {
        let relay_port = relay::spawn_relay_server_for_tests();
        let relay_url = format!("http://127.0.0.1:{}", relay_port);
        let phrase = "pair-482910";

        let base = env::temp_dir().join(format!("blueink_aw_{}", random_hex(4)));
        let shared = env::temp_dir().join(format!("blueink_sh_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&shared).unwrap();
        fs::write(shared.join("hello.txt"), b"shared folder file!").unwrap();
        fs::write(base.join("outbound.txt"), b"pushed from pc to phone!").unwrap();

        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));

        // Zero folders exposed by default!
        assert!(state.lock().unwrap().spaces.is_empty());

        let host_pub_hex = {
            let mut st = state.lock().unwrap();
            st.received_dir = base.clone();
            st.anywhere.phrase = phrase.into();
            st.anywhere.relay_url = relay_url.clone();
            st.anywhere.enabled = true;
            st.anywhere.keypair.public_hex()
        };

        let host_secret = relay_register_room(&relay_url, phrase, &host_pub_hex, "Test-PC", "windows").unwrap();
        state.lock().unwrap().anywhere.host_secret = Some(host_secret.clone());

        let guest = blueink_core::RelayKeypair::generate();
        let (_, join_resp) = relay::http_json_request(
            "POST",
            &format!("{}/relay/room/{}/join", relay_url, phrase),
            None,
            Some(&serde_json::json!({
                "guestPubKeyHex": guest.public_hex(),
                "deviceName": "Galaxy S23",
                "osLabel": "mobile",
            })),
        )
        .unwrap();
        let req_id = join_resp["reqId"].as_str().unwrap().to_string();
        let host_pub_bytes = parse_public_key_hex(join_resp["hostPubKeyHex"].as_str().unwrap()).unwrap();
        let guest_key = guest.derive_session_key(&host_pub_bytes, phrase);

        assert!(anywhere_worker_tick(&state, true));
        assert_eq!(state.lock().unwrap().pending_requests.len(), 1);
        assert_eq!(state.lock().unwrap().pending_requests[0].device_name, "Galaxy S23");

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

        let dev_id = "dev_test1".to_string();
        {
            let mut st = state.lock().unwrap();
            st.anywhere.active_sessions.insert(
                req_id.clone(),
                AnywhereSession {
                    key: host_key,
                    last_guest_seq: 0,
                    device_name: "Galaxy S23".into(),
                    os_label: "mobile".into(),
                    phrase: phrase.to_string(),
                },
            );
            st.paired_devices.push(PairedDevice {
                id: dev_id.clone(),
                name: "Galaxy S23".into(),
                os_label: "mobile".into(),
                transport: "relay".into(),
                guest_pub_hex: None,
                session_token_hash: None,
                relay_session_id: Some(req_id.clone()),
                verification_code: None,
                allow_clipboard: false,
                auto_open_links: false,
                allowed_folder_ids: Vec::new(),
                paired_unix: unix_now(),
                last_seen_unix: unix_now(),
            });
        }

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

        // 1. Default guest LIST sees ZERO folders
        send_guest(serde_json::json!({ "op": "list", "id": 1 }));
        assert!(anywhere_worker_tick(&state, false));
        let empty_list = poll_host();
        assert_eq!(empty_list["spaces"].as_array().unwrap().len(), 0);
        assert_eq!(empty_list["files"].as_array().unwrap().len(), 0);

        // 2. Guest inbox upload writes to received_dir without needing any shared folder
        send_guest(serde_json::json!({
            "op": "upload_chunk",
            "id": 2,
            "inbox": true,
            "relPath": "note.txt",
            "offset": 0,
            "dataB64": B64.encode(b"uploaded from phone"),
            "final": true
        }));
        assert!(anywhere_worker_tick(&state, false));
        let up_res = poll_host();
        assert_eq!(up_res["ok"], true);
        assert_eq!(fs::read(base.join("note.txt")).unwrap(), b"uploaded from phone");
        assert_eq!(state.lock().unwrap().transfer_history[0].direction, "received");

        // 3. Host pushes file to device -> guest ping sees offer -> download_offer retrieves bytes
        state.lock().unwrap().outbound_offers.push(OutboundOffer {
            offer_id: "off_1".into(),
            device_id: dev_id.clone(),
            file_name: "outbound.txt".into(),
            file_path: base.join("outbound.txt"),
            size_bytes: 24,
            mime: "text/plain".into(),
            created_unix: unix_now(),
            status: "pending".into(),
            burn_after_read: false,
            delete_file_on_burn: false,
        });
        send_guest(serde_json::json!({ "op": "ping", "id": 3 }));
        assert!(anywhere_worker_tick(&state, false));
        let pong = poll_host();
        assert_eq!(pong["pendingOffers"][0]["offerId"], "off_1");
        send_guest(serde_json::json!({ "op": "download_offer", "id": 4, "offerId": "off_1", "offset": 0, "length": 1024 }));
        assert!(anywhere_worker_tick(&state, false));
        let off_dl = poll_host();
        assert_eq!(B64.decode(off_dl["dataB64"].as_str().unwrap()).unwrap(), b"pushed from pc to phone!");

        // 4. Grant one folder explicitly -> guest sees ONLY that folder & can download
        {
            let mut st = state.lock().unwrap();
            st.spaces.push(SharedSpace {
                id: "sp_docs".into(),
                name: "Project Files".into(),
                root_path: shared.to_string_lossy().to_string(),
                permission: "read_download".into(),
                created_unix: unix_now(),
            });
            st.paired_devices[0].allowed_folder_ids.push("sp_docs".into());
        }
        send_guest(serde_json::json!({ "op": "list", "id": 5 }));
        assert!(anywhere_worker_tick(&state, false));
        let granted_list = poll_host();
        assert_eq!(granted_list["spaces"].as_array().unwrap().len(), 1);
        assert_eq!(granted_list["files"][0]["name"], "hello.txt");

        send_guest(serde_json::json!({ "op": "download", "id": 6, "spaceId": "sp_docs", "path": "hello.txt", "offset": 0, "length": 1024 }));
        assert!(anywhere_worker_tick(&state, false));
        let dl_res = poll_host();
        assert_eq!(B64.decode(dl_res["dataB64"].as_str().unwrap()).unwrap(), b"shared folder file!");

        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&shared);
    }

    #[test]
    fn schema_v1_downloads_migration_clears_exposed_folders() {
        let state_dir = env::temp_dir().join(format!("blueink_mig_{}", random_hex(4)));
        let rec_dir = env::temp_dir().join(format!("blueink_rec_{}", random_hex(4)));
        fs::create_dir_all(&state_dir).unwrap();
        fs::create_dir_all(&rec_dir).unwrap();
        let key = crypto_store::load_or_create_master_key(&state_dir);
        let legacy = PersistedState {
            identity_secret_hex: bytes_to_hex(&[0x42; 32]),
            session_hashes: ["abc".to_string()].into_iter().collect(),
            shared_dir: rec_dir.to_string_lossy().to_string(),
            clipboard: "old".into(),
            local_phrase: "oldphrase".into(),
            anywhere_phrase: "old-room".into(),
            relay_url: DEFAULT_RELAY_URL.into(),
            selected_adapter_ip: None,
            spaces: vec![SharedSpace {
                id: "space_main".into(),
                name: "Downloads".into(),
                root_path: rec_dir.to_string_lossy().to_string(),
                permission: "drop_two_way".into(),
                created_unix: 1,
            }],
            share_links: vec![],
            state_schema_version: 0,
            paired_devices: vec![],
            transfer_history: vec![],
            clipboard_history: vec![],
            tap_token: String::new(),
            tap_enabled: false,
            nearby_visible: true,
            hooks: vec![],
            sync_rules: vec![],
            lan_peers: HashMap::new(),
            outbox_packages: vec![],
        };
        crypto_store::write_encrypted_state(&state_dir.join("state.enc"), &legacy, &key);
        let migrated = build_initial_state_with_store(0, false, rec_dir.clone(), Some(state_dir.clone()), false, None);
        assert!(migrated.spaces.is_empty());
        assert!(migrated.session_hashes.is_empty());
        let _ = fs::remove_dir_all(&state_dir);
        let _ = fs::remove_dir_all(&rec_dir);
    }

    #[test]
    fn reconnecting_same_device_deduplicates_and_preserves_permissions() {
        let base = env::temp_dir().join(format!("blueink_dedup_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_state = Arc::clone(&state);
        let srv = thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((s, p)) = listener.accept() {
                    serve_tcp_connection(s, Some(p), Arc::clone(&srv_state), None);
                }
            }
        });

        let gpk = bytes_to_hex(&[0x11; 32]);
        {
            let mut st = state.lock().unwrap();
            st.anywhere.phrase = "pair-111111".into();
            st.anywhere.host_secret = None;
            st.paired_devices.push(PairedDevice {
                id: "dev_keep".into(),
                name: "My Phone".into(),
                os_label: "mobile".into(),
                transport: "relay".into(),
                guest_pub_hex: Some(gpk.clone()),
                session_token_hash: None,
                relay_session_id: Some("old_sess".into()),
                verification_code: None,
                allow_clipboard: false,
                auto_open_links: false,
                allowed_folder_ids: vec!["sp_1".into()],
                paired_unix: 100,
                last_seen_unix: 100,
            });
            st.pending_requests.push(PendingConsentRequest {
                req_id: "new_sess".into(),
                peer_ip: "Anywhere Relay".into(),
                device_name: "Different Raw Name".into(),
                os_label: "mobile".into(),
                mode: "anywhere".into(),
                summary: "Reconnect".into(),
                total_bytes: 0,
                file_count: 0,
                status: "pending".into(),
                issued_session_token: None,
                source: "relay".into(),
                guest_pub_hex: Some(gpk),
                room_phrase: Some("pair-111111".into()),
                verification_code: None,
                caller_lan_url: None,
                created_unix: unix_now(),
            });
        }

        let body = r#"{"reqId":"new_sess","accept":true}"#;
        let mut s1 = TcpStream::connect(addr).unwrap();
        s1.write_all(format!("POST /api/pair/respond HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).as_bytes()).unwrap();
        let mut r1 = Vec::new();
        s1.read_to_end(&mut r1).unwrap();
        assert!(String::from_utf8_lossy(&r1).starts_with("HTTP/1.1 200 OK"));

        let st = state.lock().unwrap();
        assert_eq!(st.paired_devices.len(), 1);
        assert_eq!(st.paired_devices[0].id, "dev_keep");
        assert_eq!(st.paired_devices[0].name, "My Phone");
        assert_eq!(st.paired_devices[0].relay_session_id.as_deref(), Some("new_sess"));
        assert_eq!(st.paired_devices[0].allowed_folder_ids, vec!["sp_1".to_string()]);
        assert!(!st.paired_devices[0].allow_clipboard);
        drop(st);

        // Close second unused listener connection by making a quick GET
        let mut s2 = TcpStream::connect(addr).unwrap();
        s2.write_all(b"GET /api/devices HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut r2 = Vec::new();
        s2.read_to_end(&mut r2).unwrap();
        srv.join().unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn startup_dedupes_legacy_duplicate_devices() {
        let state_dir = env::temp_dir().join(format!("blueink_sdup_{}", random_hex(4)));
        let rec_dir = env::temp_dir().join(format!("blueink_srec_{}", random_hex(4)));
        fs::create_dir_all(&state_dir).unwrap();
        fs::create_dir_all(&rec_dir).unwrap();
        let key = crypto_store::load_or_create_master_key(&state_dir);
        let ps = PersistedState {
            identity_secret_hex: bytes_to_hex(&[0x55; 32]),
            session_hashes: HashSet::new(),
            shared_dir: rec_dir.to_string_lossy().to_string(),
            clipboard: "hello".into(),
            local_phrase: "testphrase".into(),
            anywhere_phrase: "pair-222222".into(),
            relay_url: DEFAULT_RELAY_URL.into(),
            selected_adapter_ip: None,
            spaces: vec![],
            share_links: vec![],
            state_schema_version: 2,
            paired_devices: vec![
                PairedDevice {
                    id: "d1".into(),
                    name: "Xiaomi Phone".into(),
                    os_label: "mobile".into(),
                    transport: "relay".into(),
                    guest_pub_hex: None,
                    session_token_hash: None,
                    relay_session_id: Some("r1".into()),
                    verification_code: None,
                    allow_clipboard: false,
                    auto_open_links: false,
                    allowed_folder_ids: vec!["sp_a".into()],
                    paired_unix: 10,
                    last_seen_unix: 20,
                },
                PairedDevice {
                    id: "d2".into(),
                    name: "xiaomi phone".into(),
                    os_label: "mobile".into(),
                    transport: "relay".into(),
                    guest_pub_hex: None,
                    session_token_hash: None,
                    relay_session_id: Some("r2".into()),
                    verification_code: None,
                    allow_clipboard: true,
                    auto_open_links: false,
                    allowed_folder_ids: vec!["sp_b".into()],
                    paired_unix: 30,
                    last_seen_unix: 99,
                },
            ],
            transfer_history: vec![],
            clipboard_history: vec![],
            tap_token: String::new(),
            tap_enabled: false,
            nearby_visible: true,
            hooks: vec![],
            sync_rules: vec![],
            lan_peers: HashMap::new(),
            outbox_packages: vec![],
        };
        crypto_store::write_encrypted_state(&state_dir.join("state.enc"), &ps, &key);
        let loaded = build_initial_state_with_store(0, false, rec_dir.clone(), Some(state_dir.clone()), false, None);
        assert_eq!(loaded.paired_devices.len(), 1);
        assert_eq!(loaded.paired_devices[0].relay_session_id.as_deref(), Some("r2"));
        assert!(loaded.paired_devices[0].allow_clipboard);
        assert_eq!(loaded.paired_devices[0].allowed_folder_ids.len(), 2);
        let _ = fs::remove_dir_all(&state_dir);
        let _ = fs::remove_dir_all(&rec_dir);
    }

    #[test]
    fn disconnect_rpc_marks_device_offline_and_clipboard_syncs_in_pong() {
        let base = env::temp_dir().join(format!("blueink_disc_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));
        {
            let mut st = state.lock().unwrap();
            st.paired_devices.push(PairedDevice {
                id: "dev_d".into(),
                name: "Pixel".into(),
                os_label: "mobile".into(),
                transport: "relay".into(),
                guest_pub_hex: Some(bytes_to_hex(&[0x22; 32])),
                session_token_hash: None,
                relay_session_id: Some("sess_d".into()),
                verification_code: None,
                allow_clipboard: true,
                auto_open_links: false,
                allowed_folder_ids: vec![],
                paired_unix: unix_now(),
                last_seen_unix: unix_now(),
            });
            st.anywhere.active_sessions.insert(
                "sess_d".into(),
                AnywhereSession {
                    key: [7u8; 32],
                    last_guest_seq: 0,
                    device_name: "Pixel".into(),
                    os_label: "mobile".into(),
                    phrase: "pair-999999".into(),
                },
            );
            push_clipboard_entry(&mut st, "https://example.com", "My-PC");
        }
        let pong = handle_anywhere_rpc(&state, "sess_d", &serde_json::json!({ "op": "ping", "id": 1 }));
        assert_eq!(pong["clipboardText"], "https://example.com");
        assert!(pong["clipboardSeq"].as_u64().unwrap() >= 2);

        let set_res = handle_anywhere_rpc(&state, "sess_d", &serde_json::json!({ "op": "clipboard_set", "id": 2, "text": "from phone" }));
        assert_eq!(set_res["ok"], true);
        assert_eq!(state.lock().unwrap().clipboard_history[0].sender_name, "Pixel");

        let disc = handle_anywhere_rpc(&state, "sess_d", &serde_json::json!({ "op": "disconnect", "id": 3 }));
        assert_eq!(disc["ok"], true);
        assert_eq!(state.lock().unwrap().paired_devices[0].last_seen_unix, 0);
        assert!(state.lock().unwrap().anywhere.active_sessions.is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn starting_new_pair_session_keeps_existing_relay_sessions_alive() {
        let base = env::temp_dir().join(format!("blueink_keep_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));
        let port = relay::spawn_relay_server_for_tests();
        let relay_url = format!("http://127.0.0.1:{}", port);
        let phrase1 = "pair-303030";
        let host_pub_hex = {
            let mut st = state.lock().unwrap();
            st.anywhere.enabled = true;
            st.anywhere.phrase = phrase1.into();
            st.anywhere.relay_url = relay_url.clone();
            st.anywhere.keypair.public_hex()
        };
        let host_secret = relay_register_room(&relay_url, phrase1, &host_pub_hex, "PC", "windows").unwrap();
        state.lock().unwrap().anywhere.host_secret = Some(host_secret.clone());

        let guest = blueink_core::RelayKeypair::generate();
        let (_, join_resp) = relay::http_json_request(
            "POST",
            &format!("{}/relay/room/{}/join", relay_url, phrase1),
            None,
            Some(&serde_json::json!({
                "guestPubKeyHex": guest.public_hex(),
                "deviceName": "Phone-1",
                "osLabel": "mobile",
            })),
        )
        .unwrap();
        let req_id = join_resp["reqId"].as_str().unwrap().to_string();
        let host_pub_bytes = parse_public_key_hex(join_resp["hostPubKeyHex"].as_str().unwrap()).unwrap();
        let guest_key = guest.derive_session_key(&host_pub_bytes, phrase1);
        let guest_hex_ack = relay_approve_request(&relay_url, phrase1, &host_secret, &req_id, true).unwrap().unwrap();
        let host_key = state.lock().unwrap().anywhere.keypair.derive_session_key(&parse_public_key_hex(&guest_hex_ack).unwrap(), phrase1);

        {
            let mut st = state.lock().unwrap();
            st.anywhere.active_sessions.insert(
                req_id.clone(),
                AnywhereSession {
                    key: host_key,
                    last_guest_seq: 0,
                    device_name: "Phone-1".into(),
                    os_label: "mobile".into(),
                    phrase: phrase1.into(),
                },
            );
            // Simulate starting a brand new pairing code for Device #2
            st.anywhere.phrase = "pair-404040".into();
        }

        // Device #1 sends a ping on phrase1 — daemon MUST still answer on phrase1!
        let ct = seal_frame(&guest_key, &serde_json::to_vec(&serde_json::json!({ "op": "ping", "id": 77 })).unwrap()).unwrap();
        relay::http_json_request(
            "POST",
            &format!("{}/relay/room/{}/send", relay_url, phrase1),
            None,
            Some(&serde_json::json!({ "sessionId": req_id, "fromRole": "guest", "payloadB64": B64.encode(&ct) })),
        )
        .unwrap();
        assert!(anywhere_worker_tick(&state, false));
        let (_, poll) = relay::http_json_request(
            "GET",
            &format!("{}/relay/room/{}/poll?sessionId={}&from=host&since=0", relay_url, phrase1, req_id),
            None,
            None,
        )
        .unwrap();
        let fr = poll["frames"].as_array().unwrap().last().unwrap();
        let plain = open_frame(&guest_key, &B64.decode(fr["payload_b64"].as_str().unwrap()).unwrap()).unwrap();
        let msg: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(msg["id"], 77);
        assert_eq!(msg["ok"], true);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn tap_link_room_accepts_and_rotates_independently_of_ephemeral_pair_code() {
        let base = env::temp_dir().join(format!("blueink_tap_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));
        let port = relay::spawn_relay_server_for_tests();
        let relay_url = format!("http://127.0.0.1:{}", port);
        let tap_tok = {
            let mut st = state.lock().unwrap();
            st.anywhere.enabled = false;
            st.anywhere.relay_url = relay_url.clone();
            st.tap_enabled = true;
            st.tap_token.clone()
        };
        assert!(tap_tok.starts_with("tap-"));

        // First worker tick auto-registers the tap room
        let _ = anywhere_worker_tick(&state, true);
        assert!(state.lock().unwrap().tap_connected);

        let guest = blueink_core::RelayKeypair::generate();
        let (_, jr) = relay::http_json_request(
            "POST",
            &format!("{}/relay/room/{}/join", relay_url, tap_tok),
            None,
            Some(&serde_json::json!({
                "guestPubKeyHex": guest.public_hex(),
                "deviceName": "NFC-Phone",
                "osLabel": "mobile",
            })),
        )
        .unwrap();
        let req_id = jr["reqId"].as_str().unwrap().to_string();
        assert!(anywhere_worker_tick(&state, true));
        let st = state.lock().unwrap();
        let found = st.pending_requests.iter().find(|r| r.req_id == req_id).unwrap();
        assert_eq!(found.source, "relay_tap");
        assert_eq!(found.room_phrase.as_deref(), Some(tap_tok.as_str()));
        drop(st);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn lan_peer_connect_blocks_public_ssrf_and_pairs_with_local_peer() {
        assert!(is_safe_lan_peer_url("http://192.168.1.42:4310"));
        assert!(is_safe_lan_peer_url("http://10.0.0.5"));
        assert!(is_safe_lan_peer_url("http://172.16.4.10:4310"));
        assert!(is_safe_lan_peer_url("http://imonline.local"));
        assert!(is_safe_lan_peer_url("http://127.0.0.1:4310"));
        assert!(!is_safe_lan_peer_url("http://169.254.169.254/latest/meta-data"));
        assert!(!is_safe_lan_peer_url("https://example.com"));
        assert!(!is_safe_lan_peer_url("http://8.8.8.8:80"));
        assert!(!is_safe_lan_peer_url("file:///etc/passwd"));
    }

    #[test]
    fn clipboard_image_chunked_roundtrip_over_1mb_and_fifo_pruning() {
        let base = env::temp_dir().join(format!("blueink_cimg_{}", random_hex(4)));
        fs::create_dir_all(&base).unwrap();
        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));
        {
            let mut st = state.lock().unwrap();
            st.paired_devices.push(PairedDevice {
                id: "dev_img".into(),
                name: "Pixel".into(),
                os_label: "mobile".into(),
                transport: "relay".into(),
                guest_pub_hex: None,
                session_token_hash: None,
                relay_session_id: Some("sess_img".into()),
                verification_code: Some(derive_verification_code(&[0x42u8; 32])),
                allow_clipboard: true,
                auto_open_links: false,
                allowed_folder_ids: vec![],
                paired_unix: unix_now(),
                last_seen_unix: unix_now(),
            });
            st.anywhere.active_sessions.insert(
                "sess_img".into(),
                AnywhereSession {
                    key: [0x42u8; 32],
                    last_guest_seq: 0,
                    device_name: "Pixel".into(),
                    os_label: "mobile".into(),
                    phrase: "pair-777777".into(),
                },
            );
        }

        // Build a synthetic >1.2 MB valid-header PNG buffer
        let mut fake_png = Vec::with_capacity(1_250_000);
        fake_png.extend_from_slice(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR");
        for i in 0..(1_250_000 - fake_png.len()) {
            fake_png.push(((i * 31 + 7) & 0xff) as u8);
        }

        let start = handle_anywhere_rpc(
            &state,
            "sess_img",
            &serde_json::json!({
                "op": "clipboard_image_start",
                "id": 1,
                "uploadId": "up_1mb",
                "mime": "image/png",
                "sizeBytes": fake_png.len(),
                "fileName": "screenshot.png"
            }),
        );
        assert_eq!(start["ok"], true);

        for (seq, chunk) in fake_png.chunks(ANYWHERE_CHUNK_BYTES).enumerate() {
            let r = handle_anywhere_rpc(
                &state,
                "sess_img",
                &serde_json::json!({
                    "op": "clipboard_image_chunk",
                    "id": 10 + seq,
                    "uploadId": "up_1mb",
                    "seq": seq,
                    "dataB64": B64.encode(chunk)
                }),
            );
            assert_eq!(r["ok"], true);
        }

        let fin = handle_anywhere_rpc(
            &state,
            "sess_img",
            &serde_json::json!({
                "op": "clipboard_image_finish",
                "id": 99,
                "uploadId": "up_1mb"
            }),
        );
        assert_eq!(fin["ok"], true);
        let image_id = fin["imageId"].as_str().unwrap().to_string();

        // Download back in 128 KB encrypted chunks and confirm byte-for-byte parity
        let mut reassembled = Vec::new();
        let mut offset = 0u64;
        loop {
            let dl = handle_anywhere_rpc(
                &state,
                "sess_img",
                &serde_json::json!({
                    "op": "clipboard_image_get",
                    "id": 200 + offset,
                    "imageId": image_id,
                    "offset": offset,
                    "chunkSize": ANYWHERE_CHUNK_BYTES
                }),
            );
            assert_eq!(dl["ok"], true);
            let bytes = B64.decode(dl["dataB64"].as_str().unwrap()).unwrap();
            reassembled.extend_from_slice(&bytes);
            offset += bytes.len() as u64;
            if dl["eof"].as_bool() == Some(true) {
                break;
            }
        }
        assert_eq!(reassembled, fake_png);

        // Verify FIFO cap deletes oldest image files beyond MAX_CLIPBOARD_IMAGES_STORED
        {
            let mut st = state.lock().unwrap();
            let tiny_png = b"\x89PNG\r\n\x1a\n1234";
            for i in 0..(MAX_CLIPBOARD_IMAGES_STORED + 2) {
                let _ = save_clipboard_image(&mut st, tiny_png, "PC", Some(&format!("img_{}.png", i))).unwrap();
            }
            let img_count = st.clipboard_history.iter().filter(|e| e.kind == "image").count();
            assert_eq!(img_count, MAX_CLIPBOARD_IMAGES_STORED);
        }

        // Verify refresh_network_if_changed updates stale lan_ip cleanly
        {
            let mut st = state.lock().unwrap();
            st.lan_ip = "198.51.100.9".into();
        }
        let changed = refresh_network_if_changed(&state);
        assert!(changed.is_some());
        assert_ne!(state.lock().unwrap().lan_ip, "198.51.100.9");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn resumable_part_upload_and_blake3_atomic_rename() {
        let base = env::temp_dir().join(format!("blueink_resume_test_{}", unix_now()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let st_init = build_initial_state_with_store(0, false, base.clone(), None, false, None);
        let recv_dir = base.join("received");
        fs::create_dir_all(&recv_dir).unwrap();
        let state = Arc::new(Mutex::new(st_init));
        {
            let mut st = state.lock().unwrap();
            st.received_dir = recv_dir.clone();
            st.anywhere.active_sessions.insert(
                "sess_r1".into(),
                AnywhereSession {
                    key: [0x11; 32],
                    last_guest_seq: 0,
                    device_name: "Phone".into(),
                    os_label: "mobile".into(),
                    phrase: "pair-123456".into(),
                },
            );
        }

        // 200 KB payload split at 128 KB to simulate mid-transfer drop + resume
        let payload: Vec<u8> = (0..(200 * 1024)).map(|i| ((i * 31 + 7) & 0xff) as u8).collect();
        let expected_hex = blake3::hash(&payload).to_hex().to_string();
        let split = 128 * 1024;

        let r1 = handle_anywhere_rpc(
            &state,
            "sess_r1",
            &serde_json::json!({
                "op": "upload_chunk",
                "id": 1,
                "inbox": true,
                "relPath": "big_video.bin",
                "offset": 0,
                "final": false,
                "dataB64": B64.encode(&payload[..split]),
            }),
        );
        assert_eq!(r1["ok"], true);
        assert!(part_path_for(&recv_dir.join("big_video.bin")).is_file());
        assert!(!recv_dir.join("big_video.bin").exists());

        // Query resume offset via upload_status
        let st_res = handle_anywhere_rpc(
            &state,
            "sess_r1",
            &serde_json::json!({
                "op": "upload_status",
                "id": 2,
                "inbox": true,
                "relPath": "big_video.bin",
            }),
        );
        assert_eq!(st_res["exists"], true);
        assert_eq!(st_res["bytesWritten"].as_u64().unwrap(), split as u64);

        // Resume remaining bytes with BLAKE3 check
        let r2 = handle_anywhere_rpc(
            &state,
            "sess_r1",
            &serde_json::json!({
                "op": "upload_chunk",
                "id": 3,
                "inbox": true,
                "relPath": "big_video.bin",
                "offset": split,
                "final": true,
                "expectedBlake3": expected_hex,
                "dataB64": B64.encode(&payload[split..]),
            }),
        );
        assert_eq!(r2["ok"], true);
        assert_eq!(r2["done"], true);
        assert!(!part_path_for(&recv_dir.join("big_video.bin")).exists());
        let saved = fs::read(recv_dir.join("big_video.bin")).unwrap();
        assert_eq!(saved, payload);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn folder_zip_offer_and_prepare_folder_zip_enforces_permissions() {
        let base = env::temp_dir().join(format!("blueink_fzip_test_{}", unix_now()));
        let _ = fs::remove_dir_all(&base);
        let shared = base.join("shared");
        let sub = shared.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(shared.join("alpha.txt"), b"hello-alpha").unwrap();
        fs::write(sub.join("beta.txt"), b"hello-beta-nested").unwrap();

        let st_init = build_initial_state_with_store(0, false, base.clone(), None, false, None);
        let state = Arc::new(Mutex::new(st_init));
        {
            let mut st = state.lock().unwrap();
            st.received_dir = base.join("recv");
            st.spaces.push(SharedSpace {
                id: "sp_zip".into(),
                name: "Projects".into(),
                root_path: shared.to_string_lossy().to_string(),
                permission: "view_only".into(),
                created_unix: 1,
            });
            st.paired_devices.push(PairedDevice {
                id: "dev_zip".into(),
                name: "Phone".into(),
                os_label: "mobile".into(),
                transport: "relay".into(),
                guest_pub_hex: None,
                session_token_hash: None,
                relay_session_id: Some("sess_zip".into()),
                verification_code: None,
                allow_clipboard: false,
                auto_open_links: false,
                allowed_folder_ids: vec!["sp_zip".into()],
                paired_unix: 1,
                last_seen_unix: unix_now(),
            });
        }

        // view_only must reject folder ZIP download
        let denied = handle_anywhere_rpc(
            &state,
            "sess_zip",
            &serde_json::json!({ "op": "prepare_folder_zip", "id": 1, "spaceId": "sp_zip", "sub": "" }),
        );
        assert_eq!(denied["ok"], false);

        // read_download must produce a valid ZIP containing nested files
        {
            let mut st = state.lock().unwrap();
            st.spaces[0].permission = "read_download".into();
        }
        let ok_res = handle_anywhere_rpc(
            &state,
            "sess_zip",
            &serde_json::json!({ "op": "prepare_folder_zip", "id": 2, "spaceId": "sp_zip", "sub": "" }),
        );
        assert_eq!(ok_res["ok"], true);
        let offer_id = ok_res["offerId"].as_str().unwrap().to_string();
        assert_eq!(ok_res["fileName"].as_str().unwrap(), "Projects.zip");

        let zip_path = {
            let st = state.lock().unwrap();
            st.outbound_offers.iter().find(|o| o.offer_id == offer_id).unwrap().file_path.clone()
        };
        let mut archive = zip::ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
        let mut beta = String::new();
        archive.by_name("sub/beta.txt").unwrap().read_to_string(&mut beta).unwrap();
        assert_eq!(beta, "hello-beta-nested");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn v2_drop_box_handoff_and_burn_after_read_work() {
        // 1. Instant Handoff strict URL validation
        assert!(validate_handoff_url("https://blueink.redlineseal.com/drop/abc123").is_ok());
        assert!(validate_handoff_url("http://192.168.1.10:4310/").is_ok());
        assert!(validate_handoff_url("javascript:alert(1)").is_err());
        assert!(validate_handoff_url("file:///C:/Windows/System32").is_err());
        assert!(validate_handoff_url("data:text/html,hi").is_err());

        let base = env::temp_dir().join(format!("blueink_v2_test_{}", random_hex(4)));
        let drop_dir = base.join("dropbox");
        fs::create_dir_all(&drop_dir).unwrap();
        let state = Arc::new(Mutex::new(build_initial_state_with_store(
            0, false, base.clone(), None, false, None,
        )));
        {
            let mut st = state.lock().unwrap();
            st.received_dir = base.join("recv");
            st.spaces.push(SharedSpace {
                id: "sp_drop".into(),
                name: "Inbox".into(),
                root_path: drop_dir.to_string_lossy().to_string(),
                permission: "drop_two_way".into(),
                created_unix: unix_now(),
            });
            st.share_links.push(ScopedShareLink {
                code: "drp123".into(),
                space_id: "sp_drop".into(),
                rel_path: String::new(),
                permission: "drop_two_way".into(),
                pin_hash: Some(hash_session_token("4321")),
                expires_unix: Some(unix_now() + 3600),
                mode: "drop_box".into(),
                burn_after_read: false,
                consumed: false,
                max_upload_bytes: Some(1024),
                received_bytes: 0,
                relay_phrase: Some("drop-drp123".into()),
                created_unix: unix_now(),
            });
            st.drop_sessions.insert(
                "dsess_1".into(),
                DropBoxSession {
                    code: "drp123".into(),
                    key: [0x33; 32],
                    last_guest_seq: 0,
                    unlocked: false,
                    created_unix: unix_now(),
                },
            );
        }

        // 2. Drop Box rejects listing (403) even when locked/unlocked and accepts upload only after PIN unlock
        let locked_up = handle_drop_box_rpc(
            &state,
            "dsess_1",
            &serde_json::json!({ "op": "upload_chunk", "id": 1, "relPath": "a.txt", "offset": 0, "final": true, "dataB64": B64.encode(b"hi") }),
        );
        assert_eq!(locked_up["status"], 401);

        let bad_pin = handle_drop_box_rpc(&state, "dsess_1", &serde_json::json!({ "op": "drop_unlock", "id": 2, "pin": "0000" }));
        assert_eq!(bad_pin["ok"], false);
        let good_pin = handle_drop_box_rpc(&state, "dsess_1", &serde_json::json!({ "op": "drop_unlock", "id": 3, "pin": "4321" }));
        assert_eq!(good_pin["ok"], true);

        let list_denied = handle_drop_box_rpc(&state, "dsess_1", &serde_json::json!({ "op": "list", "id": 4 }));
        assert_eq!(list_denied["ok"], false);
        assert_eq!(list_denied["status"], 403);

        let ok_up = handle_drop_box_rpc(
            &state,
            "dsess_1",
            &serde_json::json!({ "op": "upload_chunk", "id": 5, "relPath": "notes/hello.txt", "offset": 0, "final": true, "dataB64": B64.encode(b"blind-drop-ok") }),
        );
        assert_eq!(ok_up["ok"], true);
        assert_eq!(fs::read(drop_dir.join("notes/hello.txt")).unwrap(), b"blind-drop-ok");

        // Quota exceeded must return 413
        let big = vec![0x61u8; 1025];
        let over_quota = handle_drop_box_rpc(
            &state,
            "dsess_1",
            &serde_json::json!({ "op": "upload_chunk", "id": 6, "relPath": "big.bin", "offset": 0, "final": true, "dataB64": B64.encode(&big) }),
        );
        assert_eq!(over_quota["ok"], false);
        assert_eq!(over_quota["status"], 413);

        // 3. Burn-After-Read volatile secret succeeds ONCE, returns 410 Gone on second read
        {
            let mut st = state.lock().unwrap();
            st.paired_devices.push(PairedDevice {
                id: "dev_b".into(),
                name: "Phone".into(),
                os_label: "android".into(),
                transport: "relay".into(),
                guest_pub_hex: None,
                session_token_hash: None,
                relay_session_id: Some("sess_b".into()),
                verification_code: None,
                allow_clipboard: true,
                auto_open_links: false,
                allowed_folder_ids: vec![],
                paired_unix: unix_now(),
                last_seen_unix: unix_now(),
            });
        }
        let created = handle_anywhere_rpc(
            &state,
            "sess_b",
            &serde_json::json!({ "op": "clipboard_set", "id": 10, "text": "ONE-TIME-PASS", "burnAfterRead": true }),
        );
        assert_eq!(created["ok"], true);
        let burn_id = created["burnId"].as_str().unwrap().to_string();
        let read1 = handle_anywhere_rpc(&state, "sess_b", &serde_json::json!({ "op": "burn_read", "id": 11, "burnId": burn_id }));
        assert_eq!(read1["ok"], true);
        assert_eq!(read1["text"], "ONE-TIME-PASS");
        let read2 = handle_anywhere_rpc(&state, "sess_b", &serde_json::json!({ "op": "burn_read", "id": 12, "burnId": burn_id }));
        assert_eq!(read2["ok"], false);
        assert_eq!(read2["status"], 410);

        // 4. Handoff RPC blocks javascript: and queues https://
        let bad_ho = handle_anywhere_rpc(&state, "sess_b", &serde_json::json!({ "op": "handoff_url", "id": 13, "url": "javascript:alert(1)" }));
        assert_eq!(bad_ho["ok"], false);
        assert_eq!(bad_ho["status"], 400);
        let ok_ho = handle_anywhere_rpc(&state, "sess_b", &serde_json::json!({ "op": "handoff_url", "id": 14, "url": "https://blueink.redlineseal.com" }));
        assert_eq!(ok_ho["ok"], true);
        assert_eq!(state.lock().unwrap().incoming_handoffs.len(), 1);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn v201_chunked_upload_smart_zip_active_transfers_and_turbo_work() {
        let base = env::temp_dir().join(format!("blueink_v201_{}", random_hex(4)));
        let recv_dir = base.join("recv");
        let zip_src = base.join("zip_src");
        fs::create_dir_all(&recv_dir).unwrap();
        fs::create_dir_all(&zip_src).unwrap();

        // 1. Chunked upload fix (never writes 0 bytes)
        let mut headers = HashMap::new();
        headers.insert("transfer-encoding".into(), "chunked".into());
        let chunked_bytes = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let head = HttpHead {
            method: "POST".into(),
            full_path: "/api/upload".into(),
            headers,
            initial_body: Vec::new(),
            content_length: 0,
        };
        let mut cur = Cursor::new(chunked_bytes.to_vec());
        let dest = recv_dir.join("chunked.txt");
        let (written, _) = stream_body_to_file_with_progress(&mut cur, &head, &dest, 1024 * 1024, |_| {}).unwrap();
        assert_eq!(written, 11);
        assert_eq!(fs::read_to_string(&dest).unwrap(), "hello world");

        // 2. Smart ZIP uses Stored for media and Deflated for text
        assert!(is_precompressed_ext(Path::new("video.mp4")));
        assert!(is_precompressed_ext(Path::new("photo.JPG")));
        assert!(!is_precompressed_ext(Path::new("notes.txt")));
        fs::write(zip_src.join("clip.mp4"), vec![7u8; 4096]).unwrap();
        fs::write(zip_src.join("readme.txt"), b"hello ".repeat(500)).unwrap();
        let out_zip = base.join("smart.zip");
        let zsz = create_folder_zip_file(&zip_src, &out_zip).unwrap();
        assert!(zsz > 4096);

        // 3. Active transfers live tracking & cleanup
        let state = Arc::new(Mutex::new(build_initial_state_with_store(0, false, recv_dir.clone(), None, false, None)));
        state.lock().unwrap().received_dir = recv_dir.clone();
        upsert_active_transfer(&state, "tx_1", "movie.mp4", "incoming", "Phone", 512, 2048, "lan_turbo");
        assert_eq!(state.lock().unwrap().active_transfers.len(), 1);
        assert_eq!(state.lock().unwrap().active_transfers["tx_1"].bytes_done, 512);
        finish_active_transfer(&state, "tx_1");
        assert!(state.lock().unwrap().active_transfers.is_empty());

        // 4. Parallel out-of-order LAN Turbo chunks assemble byte-for-byte
        let payload = vec![0xABu8; 32 * 1024];
        let payload_path = base.join("src.bin");
        fs::write(&payload_path, &payload).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv_state = Arc::clone(&state);
        thread::spawn(move || {
            for inc in listener.incoming().flatten() {
                let peer = inc.peer_addr().ok();
                let st = Arc::clone(&srv_state);
                thread::spawn(move || serve_tcp_connection(inc, peer, st, None));
            }
        });
        push_file_lan_turbo(
            &state,
            &format!("http://127.0.0.1:{}", port),
            &payload_path,
            "nested_sync/turbo_test.bin",
            payload.len() as u64,
            "TestPhone",
            "",
        )
        .unwrap();
        assert_eq!(fs::read(recv_dir.join("nested_sync").join("turbo_test.bin")).unwrap(), payload);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_two_daemon_offline_lan_full_flow_zero_copy() {
        let base = env::temp_dir().join(format!("blueink_2d_lan_{}", random_hex(4)));
        let pc_recv = base.join("pc_recv");
        let pc_share = base.join("pc_share");
        let phone_recv = base.join("phone_recv");
        fs::create_dir_all(&pc_recv).unwrap();
        fs::create_dir_all(&pc_share).unwrap();
        fs::create_dir_all(&phone_recv).unwrap();
        fs::write(pc_share.join("hello.txt"), b"from-pc-shared-folder").unwrap();

        let pc_state = Arc::new(Mutex::new(build_initial_state_with_store(0, false, pc_recv.clone(), None, false, None)));
        let phone_state = Arc::new(Mutex::new(build_initial_state_with_store(0, false, phone_recv.clone(), None, false, None)));
        let space_id = {
            let mut st = pc_state.lock().unwrap();
            st.received_dir = pc_recv.clone();
            st.identity = DeviceIdentity::from_secret_bytes("Desk-PC", st.identity.secret_bytes());
            let sid = "sp_docs".to_string();
            st.spaces.push(SharedSpace {
                id: sid.clone(),
                name: "Docs".into(),
                root_path: pc_share.to_string_lossy().to_string(),
                permission: "drop_two_way".into(),
                created_unix: unix_now(),
            });
            sid
        };
        {
            let mut st = phone_state.lock().unwrap();
            st.received_dir = phone_recv.clone();
            st.identity = DeviceIdentity::from_secret_bytes("Pixel-Phone", st.identity.secret_bytes());
        }

        let pc_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pc_port = pc_listener.local_addr().unwrap().port();
        let pc_url = format!("http://127.0.0.1:{}", pc_port);
        let pc_srv = Arc::clone(&pc_state);
        thread::spawn(move || {
            for inc in pc_listener.incoming().flatten() {
                let peer = inc.peer_addr().ok();
                let st = Arc::clone(&pc_srv);
                thread::spawn(move || serve_tcp_connection(inc, peer, st, None));
            }
        });

        let phone_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let phone_port = phone_listener.local_addr().unwrap().port();
        let phone_url = format!("http://127.0.0.1:{}", phone_port);
        let phone_srv = Arc::clone(&phone_state);
        thread::spawn(move || {
            for inc in phone_listener.incoming().flatten() {
                let peer = inc.peer_addr().ok();
                let st = Arc::clone(&phone_srv);
                thread::spawn(move || serve_tcp_connection(inc, peer, st, None));
            }
        });

        // 1. Phone initiates offline LAN pairing to PC
        let (c1, j1) = relay::http_json_request(
            "POST",
            &format!("{}/api/mobile/connect-lan", phone_url),
            None,
            Some(&serde_json::json!({ "lanUrl": pc_url, "deviceName": "Pixel-Phone" })),
        )
        .unwrap();
        assert_eq!(c1, 200);
        assert_eq!(j1["status"], "pending");
        let req_id = j1["reqId"].as_str().unwrap().to_string();

        // 2. PC accepts pairing request (and shares sp_docs)
        let (c2, j2) = relay::http_json_request(
            "POST",
            &format!("{}/api/pair/respond", pc_url),
            None,
            Some(&serde_json::json!({ "reqId": req_id, "accept": true })),
        )
        .unwrap();
        assert_eq!(c2, 200);
        let dev_id = j2["device"]["id"].as_str().unwrap().to_string();
        {
            let mut st = pc_state.lock().unwrap();
            if let Some(d) = st.paired_devices.iter_mut().find(|x| x.id == dev_id) {
                d.allowed_folder_ids.push(space_id.clone());
            }
        }

        // 3. Phone polls until accepted and captures session token
        let (c3, j3) = relay::http_json_request(
            "GET",
            &format!("{}/api/mobile/poll-lan?lanUrl={}", phone_url, pct_encode(&pc_url)),
            None,
            None,
        )
        .unwrap();
        assert_eq!(c3, 200);
        assert_eq!(j3["status"], "accepted");
        assert_eq!(j3["authenticated"], true);

        // 4. Phone pushes a file + nested folder file with ZERO .turbo_stage full pre-copy
        let nested_payload = b"nested-zero-copy-payload-123456".repeat(200);
        let (c4, _, _) = relay::http_request_raw(
            "POST",
            &format!(
                "{}/api/mobile/push-lan?lanUrl={}&relPath={}&totalBytes={}",
                phone_url,
                pct_encode(&pc_url),
                pct_encode("Project/docs/report.bin"),
                nested_payload.len()
            ),
            &[("Content-Type", "application/octet-stream")],
            Some(&nested_payload),
        )
        .unwrap();
        assert_eq!(c4, 200);
        assert!(!phone_recv.join(".turbo_stage").exists(), "Zero-copy push must NOT create .turbo_stage!");
        assert_eq!(fs::read(pc_recv.join("Project").join("docs").join("report.bin")).unwrap(), nested_payload);

        // 5. PC queues an offer for Phone -> Phone polls PC inbox & downloads via /api/mobile/lan-proxy + lan-download
        let offer_bytes = b"hello-from-pc-inbox".to_vec();
        let offer_path = pc_recv.join("pc_out.txt");
        fs::write(&offer_path, &offer_bytes).unwrap();
        {
            let mut st = pc_state.lock().unwrap();
            st.outbound_offers.push(OutboundOffer {
                offer_id: "off_1".into(),
                device_id: dev_id.clone(),
                file_name: "pc_out.txt".into(),
                file_path: offer_path,
                size_bytes: offer_bytes.len() as u64,
                mime: "text/plain".into(),
                created_unix: unix_now(),
                status: "pending".into(),
                burn_after_read: false,
                delete_file_on_burn: false,
            });
        }
        let (c5, j5) = relay::http_json_request(
            "POST",
            &format!("{}/api/mobile/lan-proxy", phone_url),
            None,
            Some(&serde_json::json!({ "lanUrl": pc_url, "method": "GET", "path": "/api/device/inbox" })),
        )
        .unwrap();
        assert_eq!(c5, 200);
        assert_eq!(j5["offers"].as_array().unwrap().len(), 1);
        let (c6, _, dl_bytes) = relay::http_request_raw(
            "GET",
            &format!(
                "{}/api/mobile/lan-download?lanUrl={}&path={}",
                phone_url,
                pct_encode(&pc_url),
                pct_encode("/api/device/offer/off_1")
            ),
            &[],
            None,
        )
        .unwrap();
        assert_eq!(c6, 200);
        assert_eq!(dl_bytes, offer_bytes);

        // 6. Phone browses PC shared spaces and files via /api/mobile/lan-proxy
        let (c7, j7) = relay::http_json_request(
            "POST",
            &format!("{}/api/mobile/lan-proxy", phone_url),
            None,
            Some(&serde_json::json!({ "lanUrl": pc_url, "method": "GET", "path": "/api/spaces" })),
        )
        .unwrap();
        assert_eq!(c7, 200);
        assert_eq!(j7["spaces"].as_array().unwrap()[0]["id"], space_id);

        // 7. Phone sends clipboard & https:// handoff URL to PC (and rejects javascript:)
        let (c8, j8) = relay::http_json_request(
            "POST",
            &format!("{}/api/mobile/lan-proxy", phone_url),
            None,
            Some(&serde_json::json!({
                "lanUrl": pc_url,
                "method": "POST",
                "path": "/api/clipboard",
                "body": { "text": "synced-from-phone" }
            })),
        )
        .unwrap();
        assert_eq!(c8, 200);
        assert_eq!(j8["ok"], true);
        assert_eq!(pc_state.lock().unwrap().clipboard, "synced-from-phone");

        let (c_bad, _) = relay::http_json_request(
            "POST",
            &format!("{}/api/mobile/lan-proxy", phone_url),
            None,
            Some(&serde_json::json!({
                "lanUrl": pc_url,
                "method": "POST",
                "path": "/api/handoff",
                "body": { "url": "javascript:alert(1)" }
            })),
        )
        .unwrap();
        assert_eq!(c_bad, 400);

        let (c9, j9) = relay::http_json_request(
            "POST",
            &format!("{}/api/mobile/lan-proxy", phone_url),
            None,
            Some(&serde_json::json!({
                "lanUrl": pc_url,
                "method": "POST",
                "path": "/api/handoff",
                "body": { "url": "https://blueink.redlineseal.com" }
            })),
        )
        .unwrap();
        assert_eq!(c9, 200);
        assert_eq!(j9["ok"], true);
        assert_eq!(pc_state.lock().unwrap().incoming_handoffs[0].url, "https://blueink.redlineseal.com");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_bidirectional_pc_to_phone_lan_pair() {
        let base = env::temp_dir().join(format!("blueink_bidir_{}", random_hex(4)));
        let pc_dir = base.join("pc");
        let ph_dir = base.join("ph");
        fs::create_dir_all(&pc_dir).unwrap();
        fs::create_dir_all(&ph_dir).unwrap();

        let pc_state = Arc::new(Mutex::new(build_initial_state_with_store(0, false, pc_dir.clone(), None, false, None)));
        let ph_state = Arc::new(Mutex::new(build_initial_state_with_store(0, false, ph_dir.clone(), None, false, None)));
        let pc_sec = pc_state.lock().unwrap().identity.secret_bytes();
        let ph_sec = ph_state.lock().unwrap().identity.secret_bytes();
        pc_state.lock().unwrap().identity = DeviceIdentity::from_secret_bytes("Desk-PC", pc_sec);
        ph_state.lock().unwrap().identity = DeviceIdentity::from_secret_bytes("Pixel-Phone", ph_sec);

        let pc_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pc_port = pc_listener.local_addr().unwrap().port();
        let pc_url = format!("http://127.0.0.1:{}", pc_port);
        pc_state.lock().unwrap().port = pc_port;
        let pc_srv = Arc::clone(&pc_state);
        thread::spawn(move || {
            for inc in pc_listener.incoming().flatten() {
                let peer = inc.peer_addr().ok();
                let st = Arc::clone(&pc_srv);
                thread::spawn(move || serve_tcp_connection(inc, peer, st, None));
            }
        });

        let ph_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ph_port = ph_listener.local_addr().unwrap().port();
        let ph_url = format!("http://127.0.0.1:{}", ph_port);
        ph_state.lock().unwrap().port = ph_port;
        let ph_srv = Arc::clone(&ph_state);
        thread::spawn(move || {
            for inc in ph_listener.incoming().flatten() {
                let peer = inc.peer_addr().ok();
                let st = Arc::clone(&ph_srv);
                thread::spawn(move || serve_tcp_connection(inc, peer, st, None));
            }
        });

        // 1. PC initiates LAN connect to Phone
        let (c1, j1) = relay::http_json_request(
            "POST",
            &format!("{}/api/peers/connect", pc_url),
            None,
            Some(&serde_json::json!({ "lanUrl": ph_url, "peerName": "Pixel-Phone", "osLabel": "android" })),
        )
        .unwrap();
        assert_eq!(c1, 200);
        let req_id = j1["reqId"].as_str().unwrap().to_string();

        // 2. Phone sees pending request with callerLanUrl pointing back to PC
        let (c2, j2) = relay::http_json_request("GET", &format!("{}/api/pair/pending", ph_url), None, None).unwrap();
        assert_eq!(c2, 200);
        let pend = j2["pending"].as_array().unwrap();
        assert_eq!(pend.len(), 1);
        assert_eq!(pend[0]["reqId"], req_id);
        assert!(pend[0]["callerLanUrl"].as_str().unwrap().contains(&pc_port.to_string()));

        // 3. Phone accepts
        let (c3, _) = relay::http_json_request(
            "POST",
            &format!("{}/api/pair/respond", ph_url),
            None,
            Some(&serde_json::json!({ "reqId": req_id, "accept": true })),
        )
        .unwrap();
        assert_eq!(c3, 200);

        // 4. PC polls -> accepted, session token captured, and paired_devices updated in-app!
        let (c4, j4) = relay::http_json_request(
            "GET",
            &format!("{}/api/peers/poll?lanUrl={}&reqId={}", pc_url, pct_encode(&ph_url), req_id),
            None,
            None,
        )
        .unwrap();
        assert_eq!(c4, 200);
        assert_eq!(j4["status"], "accepted");
        assert_eq!(pc_state.lock().unwrap().paired_devices.len(), 1);
        assert_eq!(pc_state.lock().unwrap().paired_devices[0].name, "Pixel-Phone");
        assert!(pc_state.lock().unwrap().lan_peers.get(&ph_url).unwrap().session_token.is_some());

        let _ = fs::remove_dir_all(&base);
    }
}
