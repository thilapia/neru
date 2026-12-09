/// Determines whether a SET may change the current key.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SetCondition {
    /// Apply the write regardless of key existence.
    #[default]
    Always,

    /// Apply the write only if there is no live entry.
    IfMissing,

    /// Apply the write only if the key already has a live entry.
    IfPresent,
}
