/// A snapshot of one shard's resident entries and backing storage usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardStats {
    /// Configured maximum backing bytes for this shard.
    pub byte_limit: u64,

    /// Charged backing bytes, including buffers retained by outstanding leases.
    pub charged_bytes: u64,

    /// Number of entries in the map, including expired entries awaiting cleanup.
    pub resident_entries: usize,

    /// Entries removed by scheduled or write-triggered expiration passes.
    pub expired_entries: u64,

    /// Live entries removed to admit writes under CLOCK.
    pub evicted_entries: u64,

    /// Writes rejected by the shard's backing-byte limit.
    pub rejected_writes: u64,

    /// Logical request bytes holding inbox permits, or `None` if the limit is disabled.
    pub queued_request_bytes: Option<u64>,
}
