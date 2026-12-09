use std::time::Duration;

/// Expiration to apply when a SET succeeds.
#[derive(Debug, PartialEq, Eq)]
pub enum SetExpiry {
    /// Clear any old deadline.
    Persistent,

    /// Preserve the old deadline, if present.
    Keep,

    /// Set a lifetime relative to command execution.
    Relative(Duration),

    /// Set an absolute deadline expressed as time since the Unix epoch.
    UnixTime(Duration),
}
