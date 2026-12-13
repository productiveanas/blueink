use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntry {
    pub path: String,
    pub size_bytes: u64,
    pub access_count: u32,
    pub last_access_unix: u64,
    pub pinned: bool,
    pub hydrated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachePlan {
    pub cap_bytes: u64,
    pub used_bytes: u64,
    pub hydrate_paths: Vec<String>,
    pub evict_paths: Vec<String>,
}

/// Predictive Cache Manager keeping top-priority active project files pre-hydrated
/// within a configurable local disk budget before the user goes offline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictiveCacheManager {
    pub cap_bytes: u64,
    pub entries: Vec<CacheEntry>,
}

impl PredictiveCacheManager {
    pub fn new(cap_bytes: u64) -> Self {
        Self {
            cap_bytes,
            entries: Vec::new(),
        }
    }

    pub fn upsert(&mut self, entry: CacheEntry) {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.path == entry.path) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
    }

    fn priority_score(e: &CacheEntry, now_unix: u64) -> f64 {
        if e.pinned {
            return f64::MAX / 2.0;
        }
        let age_hours = now_unix.saturating_sub(e.last_access_unix) as f64 / 3600.0;
        let recency = 1.0 / (1.0 + age_hours * 0.15);
        let freq = (e.access_count as f64 + 1.0).ln() + 1.0;
        let size_penalty = 1.0 / (1.0 + (e.size_bytes as f64 / (500.0 * 1024.0 * 1024.0)));
        recency * freq * size_penalty
    }

    pub fn compute_plan(&self, now_unix: u64) -> CachePlan {
        let mut ranked = self.entries.clone();
        ranked.sort_by(|a, b| {
            Self::priority_score(b, now_unix)
                .partial_cmp(&Self::priority_score(a, now_unix))
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut used = 0u64;
        let mut hydrate_paths = Vec::new();
        let mut evict_paths = Vec::new();

        for item in ranked {
            if used + item.size_bytes <= self.cap_bytes {
                used += item.size_bytes;
                if !item.hydrated {
                    hydrate_paths.push(item.path);
                }
            } else if item.hydrated && !item.pinned {
                evict_paths.push(item.path);
            }
        }

        CachePlan {
            cap_bytes: self.cap_bytes,
            used_bytes: used,
            hydrate_paths,
            evict_paths,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predictive_cache_respects_budget_and_prioritizes_pinned_and_hot_files() {
        let mut mgr = PredictiveCacheManager::new(1000);
        mgr.upsert(CacheEntry { path: "old-archive.zip".into(), size_bytes: 600, access_count: 1, last_access_unix: 100, pinned: false, hydrated: true });
        mgr.upsert(CacheEntry { path: "thesis.tex".into(), size_bytes: 400, access_count: 15, last_access_unix: 9900, pinned: true, hydrated: false });
        mgr.upsert(CacheEntry { path: "main.rs".into(), size_bytes: 450, access_count: 9, last_access_unix: 9800, pinned: false, hydrated: false });

        let plan = mgr.compute_plan(10_000);
        assert!(plan.used_bytes <= 1000);
        assert!(plan.hydrate_paths.contains(&"thesis.tex".to_string()));
        assert!(plan.hydrate_paths.contains(&"main.rs".to_string()));
        assert!(plan.evict_paths.contains(&"old-archive.zip".to_string()));
    }
}
