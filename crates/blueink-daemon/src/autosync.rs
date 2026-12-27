use crate::push_file_lan_turbo;
use crate::relay::http_json_request;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRule {
    pub id: String,
    pub name: String,
    pub local_path: String,
    #[serde(default)]
    pub peer_device_id: String,
    pub peer_lan_url: String,
    #[serde(default = "default_direction")]
    pub direction: String, // "push" | "two_way"
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_interval")]
    pub interval_secs: u64,
    #[serde(default)]
    pub last_sync_unix: Option<u64>,
    #[serde(default)]
    pub last_status: Option<String>,
    #[serde(default)]
    pub files_synced: u64,
}

fn default_direction() -> String {
    "push".into()
}
fn default_true() -> bool {
    true
}
fn default_interval() -> u64 {
    15
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncFileEntry {
    pub rel_path: String,
    pub size_bytes: u64,
    pub mtime_unix: u64,
    pub blake3_hex: String,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn should_skip_name(name: &str) -> bool {
    name == ".git"
        || name == "node_modules"
        || name == ".blueink-outbox"
        || name == ".blueink-clipboard"
        || name.ends_with(".blueink.part")
        || name.ends_with(".tmp")
}

fn hash_file_blake3(path: &Path) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
            }
            Err(_) => return None,
        }
    }
    Some(hasher.finalize().to_hex().to_string())
}

fn walk_manifest(root: &Path, dir: &Path, out: &mut Vec<SyncFileEntry>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        if should_skip_name(&name) {
            continue;
        }
        let full = ent.path();
        if full.is_dir() {
            walk_manifest(root, &full, out);
        } else if full.is_file() {
            let Ok(meta) = ent.metadata() else { continue };
            let mtime_unix = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let Ok(rel) = full.strip_prefix(root) else { continue };
            let rel_path = rel.to_string_lossy().replace('\\', "/");
            if let Some(blake3_hex) = hash_file_blake3(&full) {
                out.push(SyncFileEntry {
                    rel_path,
                    size_bytes: meta.len(),
                    mtime_unix,
                    blake3_hex,
                });
            }
        }
    }
}

/// Builds a recursive `BLAKE3` delta manifest for `root` (skipping `.git`, `node_modules`, and `.blueink.part`).
pub fn build_folder_manifest(root: &Path) -> Vec<SyncFileEntry> {
    let mut out = Vec::new();
    if root.is_dir() {
        walk_manifest(root, root, &mut out);
    }
    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    out
}

/// Generates a non-destructive conflict copy filename so differing edits are never silently overwritten.
pub fn conflict_copy_path(target: &Path, peer_label: &str, now_unix: u64) -> PathBuf {
    let safe_peer: String = peer_label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(18)
        .collect();
    let peer_tag = if safe_peer.is_empty() { "peer" } else { &safe_peer };
    let stem = target
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = target
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e))
        .unwrap_or_default();
    let fname = format!("{}.conflict-{}-{}{}", stem, peer_tag, now_unix, ext);
    target
        .parent()
        .map(|p| p.join(&fname))
        .unwrap_or_else(|| PathBuf::from(fname))
}

/// Computes which local files need pushing to match the remote `BLAKE3` manifest.
pub fn compute_push_delta<'a>(
    local: &'a [SyncFileEntry],
    remote: &[SyncFileEntry],
) -> Vec<&'a SyncFileEntry> {
    let remote_map: HashMap<&str, &SyncFileEntry> = remote
        .iter()
        .map(|e| (e.rel_path.as_str(), e))
        .collect();
    local
        .iter()
        .filter(|entry| {
            remote_map
                .get(entry.rel_path.as_str())
                .map(|r| r.blake3_hex != entry.blake3_hex)
                .unwrap_or(true)
        })
        .collect()
}

pub fn sync_rule_once(state: &Arc<Mutex<crate::DaemonState>>, rule: &SyncRule) -> Result<u64, String> {
    let root = PathBuf::from(&rule.local_path);
    if !root.is_dir() {
        return Err(format!("Sync folder not found: {}", rule.local_path));
    }
    let clean_url = rule.peer_lan_url.trim().trim_end_matches('/');
    if !(clean_url.starts_with("http://") || clean_url.starts_with("https://")) {
        return Err("Peer URL must start with http:// or https://".into());
    }
    let local_manifest = build_folder_manifest(&root);
    let remote_manifest: Vec<SyncFileEntry> = match http_json_request(
        "GET",
        &format!("{}/api/sync/manifest?folder={}", clean_url, crate::pct_encode(&rule.name)),
        None,
        None,
    ) {
        Ok((200, v)) => serde_json::from_value(v["files"].clone()).unwrap_or_default(),
        Ok((404, _)) => Vec::new(),
        Ok((code, _)) => return Err(format!("Peer manifest returned HTTP {}", code)),
        Err(e) => return Err(format!("Peer unreachable: {}", e)),
    };

    let delta = compute_push_delta(&local_manifest, &remote_manifest);
    let host_name = state.lock().unwrap().identity.device_name.clone();
    let mut pushed: u64 = 0;
    for entry in delta {
        let local_file = root.join(&entry.rel_path);
        if !local_file.is_file() {
            continue;
        }
        let target_rel = format!("{}/{}", rule.name.trim_matches('/'), entry.rel_path);
        let remote_existing = remote_manifest.iter().find(|r| r.rel_path == entry.rel_path);
        let send_rel = if let Some(rem) = remote_existing {
            if rem.mtime_unix > entry.mtime_unix && rem.blake3_hex != entry.blake3_hex {
                let cc = conflict_copy_path(Path::new(&target_rel), &host_name, unix_now());
                cc.to_string_lossy().replace('\\', "/")
            } else {
                target_rel
            }
        } else {
            target_rel
        };
        push_file_lan_turbo(
            state,
            clean_url,
            &local_file,
            &send_rel,
            entry.size_bytes,
            &host_name,
            "",
        )?;
        pushed += 1;
    }
    Ok(pushed)
}

pub fn spawn_autosync_worker(state: Arc<Mutex<crate::DaemonState>>) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(5));
        let due_rules: Vec<SyncRule> = {
            let now = unix_now();
            let st = state.lock().unwrap();
            st.sync_rules
                .iter()
                .filter(|r| {
                    r.enabled
                        && now.saturating_sub(r.last_sync_unix.unwrap_or(0)) >= r.interval_secs.max(5)
                })
                .cloned()
                .collect()
        };
        for rule in due_rules {
            let res = sync_rule_once(&state, &rule);
            let mut st = state.lock().unwrap();
            if let Some(r) = st.sync_rules.iter_mut().find(|x| x.id == rule.id) {
                r.last_sync_unix = Some(unix_now());
                match res {
                    Ok(n) => {
                        r.files_synced = r.files_synced.saturating_add(n);
                        r.last_status = Some(if n == 0 {
                            "up to date".into()
                        } else {
                            format!("synced {} file(s)", n)
                        });
                    }
                    Err(e) => {
                        r.last_status = Some(format!("err: {}", e));
                    }
                }
            }
            crate::persist_state(&st);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_delta_and_conflict_copy_work() {
        let base = std::env::temp_dir().join(format!("blueink_sync_test_{}", unix_now()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("docs")).unwrap();
        fs::create_dir_all(base.join("node_modules")).unwrap();
        fs::write(base.join("docs/a.txt"), b"alpha").unwrap();
        fs::write(base.join("docs/b.txt"), b"beta").unwrap();
        fs::write(base.join("node_modules/ignore.js"), b"x").unwrap();
        fs::write(base.join("docs/temp.blueink.part"), b"partial").unwrap();

        let local = build_folder_manifest(&base);
        assert_eq!(local.len(), 2);
        assert_eq!(local[0].rel_path, "docs/a.txt");
        assert_eq!(local[1].rel_path, "docs/b.txt");

        let mut remote = local.clone();
        remote[1].blake3_hex = "0".repeat(64);
        let delta = compute_push_delta(&local, &remote);
        assert_eq!(delta.len(), 1);
        assert_eq!(delta[0].rel_path, "docs/b.txt");

        let cc = conflict_copy_path(Path::new("docs/notes.md"), "My Phone!", 1700000000);
        assert_eq!(
            cc.to_string_lossy().replace('\\', "/"),
            "docs/notes.conflict-my-phone-1700000000.md"
        );
        let _ = fs::remove_dir_all(&base);
    }
}
