pub mod cache;
pub mod chunker;
pub mod crdt;
pub mod hold_crypto;
pub mod identity;
pub mod phrases;
pub mod relay_crypto;
pub mod transport;
pub mod vfs;

pub use cache::{CacheEntry, CachePlan, PredictiveCacheManager};
pub use chunker::{ChunkDescriptor, FileManifest};
pub use crdt::{BinaryConflictResolution, WorkspaceCrdt};
pub use hold_crypto::{
    decrypt_hold_stream, encrypt_hold_stream, encrypt_hold_stream_with_salt, encrypted_hold_size,
    generate_hold_key, BIH1_DEFAULT_CHUNK_SIZE, BIH1_HEADER_LEN, BIH1_MAGIC, BIH1_TAG_LEN,
};
pub use identity::{DeviceIdentity, PairingTicket, TrustedPeer, TrustedPeerRegistry};
pub use phrases::{
    random_anywhere_phrase, random_local_phrase, sanitize_anywhere_phrase, sanitize_local_phrase,
    shuffle_anywhere_phrase, shuffle_local_phrase, ANYWHERE_NOUNS, LOCAL_PHRASES,
};
pub use relay_crypto::{
    derive_verification_code, open_frame, parse_public_key_hex, seal_frame, RelayKeypair,
};
pub use transport::{LinkCandidate, SmartSwitchRouter, TransportTier};
pub use vfs::{GhostDriveEntry, GhostDriveMount, HydrationState, VfsAdapterKind};
