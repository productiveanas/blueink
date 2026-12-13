use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const DEFAULT_CHUNK_SIZE: usize = 64 * 1024; // 64 KiB deterministic content-addressed chunks

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChunkDescriptor {
    pub index: usize,
    pub offset: u64,
    pub length: usize,
    pub blake3_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileManifest {
    pub path: String,
    pub total_bytes: u64,
    pub root_blake3_hex: String,
    pub chunks: Vec<ChunkDescriptor>,
}

impl FileManifest {
    /// Splits arbitrary file bytes into content-addressed BLAKE3 chunks for resumable sync.
    pub fn from_bytes(path: impl Into<String>, data: &[u8], chunk_size: usize) -> Self {
        let size = chunk_size.max(1024);
        let mut chunks = Vec::new();
        let mut root_hasher = blake3::Hasher::new();

        for (index, slice) in data.chunks(size).enumerate() {
            let h = blake3::hash(slice);
            let hex_digest = h.to_hex().to_string();
            root_hasher.update(h.as_bytes());
            chunks.push(ChunkDescriptor {
                index,
                offset: (index * size) as u64,
                length: slice.len(),
                blake3_hex: hex_digest,
            });
        }

        Self {
            path: path.into(),
            total_bytes: data.len() as u64,
            root_blake3_hex: root_hasher.finalize().to_hex().to_string(),
            chunks,
        }
    }

    /// Computes delta chunk indices missing on a receiving peer so interrupted transfers resume cleanly.
    pub fn missing_chunks(&self, have_hashes: &HashSet<String>) -> Vec<ChunkDescriptor> {
        self.chunks
            .iter()
            .filter(|c| !have_hashes.contains(&c.blake3_hex))
            .cloned()
            .collect()
    }

    /// Verifies an incoming chunk against its manifest BLAKE3 digest, rejecting any tampered byte.
    pub fn verify_chunk(&self, index: usize, payload: &[u8]) -> bool {
        let Some(desc) = self.chunks.get(index) else {
            return false;
        };
        if payload.len() != desc.length {
            return false;
        }
        blake3::hash(payload).to_hex().as_str() == desc.blake3_hex.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blake3_chunking_resumes_delta_and_rejects_corruption() {
        let data = vec![0x5Au8; 150_000];
        let manifest = FileManifest::from_bytes("projects/video.mp4", &data, DEFAULT_CHUNK_SIZE);
        assert_eq!(manifest.chunks.len(), 3);
        assert!(manifest.verify_chunk(0, &data[0..DEFAULT_CHUNK_SIZE]));

        // Flip 1 bit -> rejected immediately
        let mut tampered = data[0..DEFAULT_CHUNK_SIZE].to_vec();
        tampered[42] ^= 0x01;
        assert!(!manifest.verify_chunk(0, &tampered));

        // Delta resume skips already-cached chunk hashes
        let mut have = HashSet::new();
        have.insert(manifest.chunks[0].blake3_hex.clone());
        let missing = manifest.missing_chunks(&have);
        assert_eq!(missing.len(), 1); // chunks 0 and 1 have identical content hash, chunk 2 is tail
    }
}
