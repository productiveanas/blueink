use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const HASH_FAST_THRESHOLD_BYTES: u64 = 64 * 1024 * 1024; // 64 MiB

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn generate_pickup_code() -> String {
    use rand_core::{OsRng, RngCore};
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut b = [0u8; 8];
    OsRng.fill_bytes(&mut b);
    b.iter()
        .map(|x| ALPHABET[(*x as usize) % ALPHABET.len()] as char)
        .collect()
}

pub fn generate_outbox_id() -> String {
    use rand_core::{OsRng, RngCore};
    let mut b = [0u8; 8];
    OsRng.fill_bytes(&mut b);
    format!("obx_{}", hex::encode(b))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxItem {
    pub id: String,
    pub kind: String, // "file" | "folder" | "text" | "url"
    pub name: String,
    #[serde(default)]
    pub rel_path: String,
    #[serde(default)]
    pub source_path: Option<String>,
    #[serde(default)]
    pub blake3_hex: Option<String>,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub modified_unix: Option<u64>,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub blob_id: Option<String>,
    #[serde(default)]
    pub file_dek_b64: Option<String>,
    #[serde(default = "default_item_status")]
    pub status: String, // "queued" | "missing" | "modified" | "sent" | "skipped"
}

fn default_item_status() -> String {
    "queued".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPickupRequester {
    pub req_id: String,
    pub device_name: String,
    pub os_label: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub guest_pub_hex: Option<String>,
    #[serde(default)]
    pub verification_code: Option<String>,
    #[serde(default)]
    pub caller_lan_url: Option<String>,
    pub requested_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxPackage {
    pub id: String,
    pub label: String,
    pub target_kind: String, // "paired_device" | "first_time_pickup"
    #[serde(default)]
    pub target_device_id: Option<String>,
    #[serde(default)]
    pub target_device_name: Option<String>,
    pub storage_mode: String, // "local" | "encrypted_hold"
    pub release_policy: String, // "ask_approval" | "auto_deliver"
    #[serde(default)]
    pub burn_after_read: bool,
    #[serde(default)]
    pub pickup_code: Option<String>,
    #[serde(default)]
    pub pickup_url: Option<String>,
    #[serde(default)]
    pub hold_code: Option<String>,
    #[serde(default)]
    pub hold_delete_token: Option<String>,
    #[serde(default)]
    pub relay_base_url: Option<String>,
    #[serde(default)]
    pub pickup_host_secret: Option<String>,
    #[serde(default)]
    pub pickup_released_items: Vec<serde_json::Value>,
    #[serde(default)]
    pub items: Vec<OutboxItem>,
    pub status: String, // "waiting" | "ready_for_approval" | "sending" | "completed" | "cancelled" | "expired"
    pub created_unix: u64,
    #[serde(default)]
    pub expires_unix: Option<u64>,
    #[serde(default)]
    pub pending_requester: Option<PendingPickupRequester>,
    #[serde(default)]
    pub last_notified_unix: u64,
    #[serde(default)]
    pub stage_dir: Option<String>,
}

pub fn quick_file_hash(path: &Path) -> Option<(u64, u64, Option<String>)> {
    let meta = fs::metadata(path).ok()?;
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if !meta.is_file() || size > HASH_FAST_THRESHOLD_BYTES {
        return Some((size, mtime, None));
    }
    let mut f = File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
            }
            Err(_) => return Some((size, mtime, None)),
        }
    }
    Some((size, mtime, Some(hasher.finalize().to_hex().to_string())))
}

/// Checks local file/folder paths before presenting the approval checklist.
/// Flags moved/deleted files as `"missing"` and edited files as `"modified"`.
pub fn refresh_outbox_integrity(pkg: &mut OutboxPackage) {
    if pkg.storage_mode == "encrypted_hold" {
        return;
    }
    for item in &mut pkg.items {
        if item.status == "sent" || item.status == "skipped" {
            continue;
        }
        if item.kind != "file" && item.kind != "folder" {
            continue;
        }
        let Some(ref src) = item.source_path else {
            item.status = "missing".into();
            continue;
        };
        let p = Path::new(src);
        if !p.exists() {
            item.status = "missing".into();
            continue;
        }
        if item.kind == "folder" {
            item.status = "queued".into();
            continue;
        }
        if let Some((cur_size, cur_mtime, cur_hash)) = quick_file_hash(p) {
            let hash_changed = match (&item.blake3_hex, &cur_hash) {
                (Some(old), Some(new)) => old != new,
                _ => false,
            };
            let size_changed = item.size_bytes > 0 && cur_size != item.size_bytes;
            let mtime_changed = item
                .modified_unix
                .map(|m| m > 0 && cur_mtime != m && item.blake3_hex.is_none())
                .unwrap_or(false);
            if hash_changed || size_changed || mtime_changed {
                item.status = "modified".into();
            } else {
                item.status = "queued".into();
            }
        }
    }
}

/// Marks expired packages and cleans up any app-private staged files.
pub fn prune_expired_outbox(packages: &mut [OutboxPackage]) {
    let now = now_unix();
    for pkg in packages.iter_mut() {
        if matches!(pkg.status.as_str(), "completed" | "cancelled" | "expired") {
            continue;
        }
        if let Some(exp) = pkg.expires_unix {
            if now > exp {
                pkg.status = "expired".into();
                if let Some(ref sd) = pkg.stage_dir {
                    let _ = fs::remove_dir_all(PathBuf::from(sd));
                }
            }
        }
    }
}

pub fn cleanup_package_stage(pkg: &OutboxPackage) {
    if let Some(ref sd) = pkg.stage_dir {
        let _ = fs::remove_dir_all(PathBuf::from(sd));
    }
}

/// Returns a sanitized view of an Outbox package for UI responses (omits raw `pickup_host_secret`
/// and `file_dek_b64` fields from general listing responses).
pub fn public_outbox_json(pkg: &OutboxPackage) -> serde_json::Value {
    let items: Vec<_> = pkg
        .items
        .iter()
        .map(|it| {
            serde_json::json!({
                "id": it.id,
                "kind": it.kind,
                "name": it.name,
                "relPath": it.rel_path,
                "sourcePath": it.source_path,
                "sizeBytes": it.size_bytes,
                "mime": it.mime,
                "text": it.text,
                "url": it.url,
                "blobId": it.blob_id,
                "status": it.status,
            })
        })
        .collect();
    let total_bytes: u64 = pkg.items.iter().map(|i| i.size_bytes).sum();
    serde_json::json!({
        "id": pkg.id,
        "label": pkg.label,
        "targetKind": pkg.target_kind,
        "targetDeviceId": pkg.target_device_id,
        "targetDeviceName": pkg.target_device_name,
        "storageMode": pkg.storage_mode,
        "releasePolicy": pkg.release_policy,
        "burnAfterRead": pkg.burn_after_read,
        "pickupCode": pkg.pickup_code,
        "pickupUrl": pkg.pickup_url,
        "holdCode": pkg.hold_code,
        "hasHold": pkg.hold_code.is_some(),
        "relayBaseUrl": pkg.relay_base_url,
        "items": items,
        "totalBytes": total_bytes,
        "status": pkg.status,
        "createdUnix": pkg.created_unix,
        "expiresUnix": pkg.expires_unix,
        "pendingRequester": pkg.pending_requester,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn integrity_check_detects_missing_and_modified_files() {
        let dir = std::env::temp_dir().join(format!("blueink_outbox_test_{}", now_unix()));
        let _ = fs::create_dir_all(&dir);
        let fp = dir.join("deck.txt");
        let mut f = File::create(&fp).unwrap();
        f.write_all(b"hello-v1").unwrap();
        drop(f);
        let (sz, mt, h) = quick_file_hash(&fp).unwrap();

        let mut pkg = OutboxPackage {
            id: generate_outbox_id(),
            label: "Test".into(),
            target_kind: "paired_device".into(),
            target_device_id: Some("dev_1".into()),
            target_device_name: Some("Phone".into()),
            storage_mode: "local".into(),
            release_policy: "ask_approval".into(),
            burn_after_read: false,
            pickup_code: None,
            pickup_url: None,
            hold_code: None,
            hold_delete_token: None,
            relay_base_url: None,
            pickup_host_secret: None,
            pickup_released_items: Vec::new(),
            items: vec![OutboxItem {
                id: "i1".into(),
                kind: "file".into(),
                name: "deck.txt".into(),
                rel_path: "deck.txt".into(),
                source_path: Some(fp.to_string_lossy().to_string()),
                blake3_hex: h,
                size_bytes: sz,
                modified_unix: Some(mt),
                mime: None,
                text: None,
                url: None,
                blob_id: None,
                file_dek_b64: None,
                status: "queued".into(),
            }],
            status: "waiting".into(),
            created_unix: now_unix(),
            expires_unix: None,
            pending_requester: None,
            last_notified_unix: 0,
            stage_dir: None,
        };

        refresh_outbox_integrity(&mut pkg);
        assert_eq!(pkg.items[0].status, "queued");

        // Modify file
        fs::write(&fp, b"hello-v2-changed").unwrap();
        refresh_outbox_integrity(&mut pkg);
        assert_eq!(pkg.items[0].status, "modified");

        // Delete file
        fs::remove_file(&fp).unwrap();
        refresh_outbox_integrity(&mut pkg);
        assert_eq!(pkg.items[0].status, "missing");

        let _ = fs::remove_dir_all(&dir);
    }
}
