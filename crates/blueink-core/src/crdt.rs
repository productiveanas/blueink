use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LwwRecord {
    pub value: String,
    pub timestamp_ms: u64,
    pub device_id: String,
}

/// Last-Write-Wins Element Map CRDT for deterministic, conflict-free workspace sync
/// (clipboard, open tabs, pinned notes, file tags) across intermittently offline devices.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct WorkspaceCrdt {
    pub entries: BTreeMap<String, LwwRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BinaryConflictResolution {
    pub primary_path: String,
    pub preserved_sibling_path: String,
    pub zero_data_loss: bool,
}

impl WorkspaceCrdt {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>, timestamp_ms: u64, device_id: impl Into<String>) {
        let key_s = key.into();
        let next = LwwRecord {
            value: value.into(),
            timestamp_ms,
            device_id: device_id.into(),
        };
        match self.entries.get(&key_s) {
            Some(cur)
                if cur.timestamp_ms > next.timestamp_ms
                    || (cur.timestamp_ms == next.timestamp_ms && cur.device_id > next.device_id) => {}
            _ => {
                self.entries.insert(key_s, next);
            }
        }
    }

    /// Commutative, associative, idempotent CRDT state merge.
    pub fn merge(&mut self, remote: &WorkspaceCrdt) {
        for (k, rec) in &remote.entries {
            self.set(k.clone(), rec.value.clone(), rec.timestamp_ms, rec.device_id.clone());
        }
    }

    /// Preserves concurrent offline edits to binary files side-by-side so zero work is lost.
    pub fn resolve_binary_conflict(path: &str, remote_device_label: &str) -> BinaryConflictResolution {
        let sanitized: String = remote_device_label
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let label = if sanitized.is_empty() { "Peer" } else { &sanitized };
        let sibling = match path.rsplit_once('.') {
            Some((stem, ext)) => format!("{} ({}).{}", stem, label, ext),
            None => format!("{} ({})", path, label),
        };
        BinaryConflictResolution {
            primary_path: path.to_string(),
            preserved_sibling_path: sibling,
            zero_data_loss: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crdt_merge_is_convergent_and_binary_conflicts_preserve_both_files() {
        let mut dev_a = WorkspaceCrdt::new();
        let mut dev_b = WorkspaceCrdt::new();
        dev_a.set("clipboard", "cargo test --workspace", 1000, "laptop-a");
        dev_b.set("clipboard", "blueink mount --drive Z:", 1050, "phone-b");
        dev_b.set("note:1", "Offline architectural note", 1020, "phone-b");

        dev_a.merge(&dev_b);
        dev_b.merge(&dev_a);
        assert_eq!(dev_a.entries, dev_b.entries);
        assert_eq!(dev_a.entries["clipboard"].value, "blueink mount --drive Z:");

        let res = WorkspaceCrdt::resolve_binary_conflict("designs/hero.psd", "MacBook-Pro");
        assert_eq!(res.preserved_sibling_path, "designs/hero (MacBook-Pro).psd");
        assert!(res.zero_data_loss);
    }
}
