/// A snapshot of one shard's resident entries and backing storage usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardStats {
    /// Configured maximum backing bytes for this shard.
    pub byte_limit: u64,

    /// Charged backing bytes, including buffers retained by outstanding leases.
    pub charged_bytes: u64,

    /// Number of entries in the map, including expired entries awaiting cleanup.
    pub resident_entries: usize,
}
