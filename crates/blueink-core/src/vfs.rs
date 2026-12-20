use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum HydrationState {
    PlaceholderZeroBytes,
    Hydrating,
    HydratedOfflineReady,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum VfsAdapterKind {
    WindowsWebDavLoopback,
    WindowsCloudFilesCldApi,
    LinuxFuse,
    MacOsFileProvider,
    AndroidSafDocumentsProvider,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GhostDriveEntry {
    pub relative_path: String,
    pub size_bytes: u64,
    pub is_dir: bool,
    pub hydration: HydrationState,
    pub blake3_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GhostDriveMount {
    pub mount_name: String,
    pub root_dir: PathBuf,
    pub adapter: VfsAdapterKind,
    pub webdav_endpoint: String,
}

impl GhostDriveMount {
    pub fn new(mount_name: impl Into<String>, root_dir: impl Into<PathBuf>, webdav_endpoint: impl Into<String>) -> Self {
        let adapter = if cfg!(target_os = "windows") {
            VfsAdapterKind::WindowsWebDavLoopback
        } else if cfg!(target_os = "macos") {
            VfsAdapterKind::MacOsFileProvider
        } else {
            VfsAdapterKind::LinuxFuse
        };
        Self {
            mount_name: mount_name.into(),
            root_dir: root_dir.into(),
            adapter,
            webdav_endpoint: webdav_endpoint.into(),
        }
    }

    /// Scans metadata only (zero file-body reads) for fast WebDAV `PROPFIND` listings.
    pub fn list_metadata(&self) -> Vec<GhostDriveEntry> {
        let mut out = Vec::new();
        Self::walk(&self.root_dir, &self.root_dir, &mut out, 0, false);
        out
    }

    /// Scans the mounted workspace root and exposes Ghost Drive entries with capped BLAKE3 previews.
    pub fn list_entries(&self) -> Vec<GhostDriveEntry> {
        let mut out = Vec::new();
        Self::walk(&self.root_dir, &self.root_dir, &mut out, 0, true);
        out
    }

    fn walk(base: &Path, dir: &Path, out: &mut Vec<GhostDriveEntry>, depth: usize, hash_small_files: bool) {
        if depth > 4 || out.len() >= 250 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for ent in entries.flatten() {
            let p = ent.path();
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            let rel = p
                .strip_prefix(base)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if p.is_dir() {
                out.push(GhostDriveEntry {
                    relative_path: rel,
                    size_bytes: 0,
                    is_dir: true,
                    hydration: HydrationState::HydratedOfflineReady,
                    blake3_preview: String::new(),
                });
                Self::walk(base, &p, out, depth + 1, hash_small_files);
            } else if let Ok(meta) = ent.metadata() {
                let len = meta.len();
                let is_small = len <= 2 * 1024 * 1024;
                let preview = if hash_small_files && is_small {
                    fs::read(&p)
                        .map(|b| blake3::hash(&b).to_hex()[0..12].to_string())
                        .unwrap_or_default()
                } else if !is_small {
                    "deferred".to_string()
                } else {
                    String::new()
                };
                out.push(GhostDriveEntry {
                    relative_path: rel,
                    size_bytes: len,
                    is_dir: false,
                    hydration: if is_small {
                        HydrationState::HydratedOfflineReady
                    } else {
                        HydrationState::PlaceholderZeroBytes
                    },
                    blake3_preview: preview,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn metadata_listing_skips_file_reads_and_caps_preview_hashing() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let base = std::env::temp_dir().join(format!("blueink_vfs_test_{}", nonce));
        let nested = base.join("docs");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("note.txt"), b"hello ghost drive").unwrap();

        let mount = GhostDriveMount::new("Test", &base, "http://127.0.0.1:4310/dav/");
        let meta = mount.list_metadata();
        assert!(meta.iter().any(|e| e.relative_path == "docs" && e.is_dir));
        let note_meta = meta.iter().find(|e| e.relative_path == "docs/note.txt").unwrap();
        assert_eq!(note_meta.blake3_preview, "");
        assert_eq!(note_meta.size_bytes, 17);

        let full = mount.list_entries();
        let note_full = full.iter().find(|e| e.relative_path == "docs/note.txt").unwrap();
        assert_eq!(note_full.blake3_preview.len(), 12);

        let _ = fs::remove_dir_all(&base);
    }
}
