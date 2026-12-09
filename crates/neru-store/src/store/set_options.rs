use super::{SetCondition, SetExpiry};

/// Options evaluated together with the write on the shard.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SetOptions {
    /// Condition on the current live entry.
    pub condition: SetCondition,

    /// Expiration to apply if the condition succeeds.
    pub expiry: SetExpiry,

    /// Whether to return a lease on the previous live value.
    pub return_previous: bool,
}
