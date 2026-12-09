/// Condition the shard must evaluate before storing the new value.
#[derive(Debug, PartialEq, Eq)]
pub enum SetCondition {
    /// Store the value regardless of key existence.
    Always,

    /// Store the value only if the key is absent.
    IfMissing,

    /// Store the value only if the key is already live.
    IfPresent,
}
