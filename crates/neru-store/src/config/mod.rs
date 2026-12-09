use serde::Deserialize;
use std::num::{NonZeroU64, NonZeroUsize};

/// General configuration for the store.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct StoreConfig {
    /// Number of shards to create.
    pub shard_count: NonZeroUsize,

    /// Maximum charged backing storage, in bytes, for each shard.
    pub byte_limit_per_shard: NonZeroU64,
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            shard_count: NonZeroUsize::new(1).unwrap(),
            byte_limit_per_shard: NonZeroU64::new(64 * 1024 * 1024).unwrap(),
        }
    }
}
