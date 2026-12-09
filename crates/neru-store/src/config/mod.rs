use serde::Deserialize;
use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};

/// General configuration for the store.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default)]
pub struct StoreConfig {
    /// Number of shards to create.
    pub shard_count: NonZeroUsize,

    /// Maximum charged backing storage, in bytes, for each shard.
    pub byte_limit_per_shard: NonZeroU64,

    /// Expected initial entries reserved in each shard's indexing structures.
    pub initial_entries_per_shard: usize,

    /// Maximum buffered commands per shard when using the configured queue depth.
    pub queue_depth: NonZeroUsize,

    /// Maximum logical request payload bytes admitted to each shard inbox, if enabled.
    pub queued_request_bytes_per_shard: Option<NonZeroU64>,

    /// Maximum expired entries removed in one maintenance or admission pass.
    pub expiration_batch_limit: NonZeroUsize,

    /// Maximum timed inbox wait, in milliseconds, while a deadline is scheduled.
    pub maintenance_interval_ms: NonZeroU32,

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
            initial_entries_per_shard: 0,
            queue_depth: NonZeroUsize::new(64).unwrap(),
            queued_request_bytes_per_shard: None,
            expiration_batch_limit: NonZeroUsize::new(64).unwrap(),
            maintenance_interval_ms: NonZeroU32::new(60_000).unwrap(),
            eviction_policy: EvictionPolicy::default(),
            eviction_scan_limit: NonZeroUsize::new(128).unwrap(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::value::{Error, MapDeserializer};

    #[test]
    fn older_configs_inherit_defaults_for_the_new_controls() {
        let settings = [("shard_count", 2_u64), ("byte_limit_per_shard", 4096_u64)];
        let config =
            StoreConfig::deserialize(MapDeserializer::<_, Error>::new(settings.into_iter()))
                .unwrap();

        assert_eq!(config.shard_count.get(), 2);
        assert_eq!(config.byte_limit_per_shard.get(), 4096);
        assert_eq!(config.initial_entries_per_shard, 0);
        assert_eq!(config.eviction_policy, EvictionPolicy::NoEviction);
        assert_eq!(config.maintenance_interval_ms.get(), 60_000);
    }
}
mod eviction_policy;

pub use eviction_policy::EvictionPolicy;
