use std::time::Duration;

/// Expiration status of a key at the time of a query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ttl {
    /// The key is absent or its deadline has passed.
    Missing,

    /// The key is live and has no deadline.
    Persistent,

    /// The key is live and expires after the reported interval.
    Remaining(
        /// Positive time left on the shard's monotonic clock.
        Duration,
    ),
}
