use serde::Deserialize;
use std::num::{NonZeroU64, NonZeroUsize};

/// General configuration for the store.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default)]
pub struct StoreConfig {
    /// Number of shards to create.
    pub shard_count: NonZeroUsize,

    /// Maximum charged backing storage, in bytes, for each shard.
    pub byte_limit_per_shard: NonZeroU64,

    /// Maximum buffered commands per shard when using the configured queue depth.
    pub queue_depth: NonZeroUsize,

    /// Maximum logical key and value bytes admitted to each shard inbox, if enabled.
    pub queued_request_bytes_per_shard: Option<NonZeroU64>,

    /// Maximum expired entries removed in one maintenance or admission pass.
    pub expiration_batch_limit: NonZeroUsize,

    /// Policy for live entries when reclamation of expired entries is insufficient.
    pub eviction_policy: EvictionPolicy,

    /// Maximum CLOCK slots visited during one write admission.
    pub eviction_scan_limit: NonZeroUsize,
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            shard_count: NonZeroUsize::new(1).unwrap(),
            byte_limit_per_shard: NonZeroU64::new(64 * 1024 * 1024).unwrap(),
            queue_depth: NonZeroUsize::new(64).unwrap(),
            queued_request_bytes_per_shard: None,
            expiration_batch_limit: NonZeroUsize::new(64).unwrap(),
            eviction_policy: EvictionPolicy::default(),
            eviction_scan_limit: NonZeroUsize::new(128).unwrap(),
        }
    }
}
mod eviction_policy;

pub use eviction_policy::EvictionPolicy;
