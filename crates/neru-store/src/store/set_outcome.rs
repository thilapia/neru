use crate::ReadLease;

/// Outcome of a SET with options.
pub struct SetOutcome {
    /// Whether the condition allowed the operation to take effect.
    pub applied: bool,

    /// The previous live value if requested, including when the condition failed.
    pub previous: Option<ReadLease>,
}
