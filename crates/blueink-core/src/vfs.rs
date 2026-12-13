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

    /// Scans the mounted workspace root and exposes Ghost Drive entries with BLAKE3 integrity tags.
    pub fn list_entries(&self) -> Vec<GhostDriveEntry> {
        let mut out = Vec::new();
        Self::walk(&self.root_dir, &self.root_dir, &mut out, 0);
        out
    }

    fn walk(base: &Path, dir: &Path, out: &mut Vec<GhostDriveEntry>, depth: usize) {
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
                Self::walk(base, &p, out, depth + 1);
            } else if let Ok(meta) = ent.metadata() {
                let preview = fs::read(&p)
                    .map(|b| blake3::hash(&b).to_hex()[0..12].to_string())
                    .unwrap_or_default();
                out.push(GhostDriveEntry {
                    relative_path: rel,
                    size_bytes: meta.len(),
                    is_dir: false,
                    hydration: if meta.len() <= 2 * 1024 * 1024 {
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
