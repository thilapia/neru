/// Condition the shard must evaluate before changing an existing key's expiration.
#[derive(Debug, PartialEq, Eq)]
pub enum ExpireCondition {
    /// Update any live key.
    Always,

    /// Update a live key with no deadline.
    NoExpiry,

    /// Update a live key with an existing deadline.
    HasExpiry,

    /// Update a live key only when the new deadline is later.
    Greater {
        /// Whether XX also requires a current deadline.
        require_expiry: bool,
    },

    /// Update a live key only when the new deadline is earlier.
    Less {
        /// Whether XX also requires a current deadline.
        require_expiry: bool,
    },
}
