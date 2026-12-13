pub mod cache;
pub mod chunker;
pub mod crdt;
pub mod identity;
pub mod transport;
pub mod vfs;

pub use cache::{CacheEntry, CachePlan, PredictiveCacheManager};
pub use chunker::{ChunkDescriptor, FileManifest};
pub use crdt::{BinaryConflictResolution, WorkspaceCrdt};
pub use identity::{DeviceIdentity, PairingTicket, TrustedPeer, TrustedPeerRegistry};
pub use transport::{LinkCandidate, SmartSwitchRouter, TransportTier};
pub use vfs::{GhostDriveEntry, GhostDriveMount, HydrationState, VfsAdapterKind};
