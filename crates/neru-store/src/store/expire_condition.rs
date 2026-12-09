use std::time::Duration;

/// Condition on the current deadline of a live key.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ExpireCondition {
    /// Change the deadline of any live key.
    #[default]
    Always,

    /// Change the deadline only if the key is persistent.
    NoExpiry,

    /// Change the deadline only if the key already expires.
    HasExpiry,

    /// Change the deadline only if the new deadline is later.
    Greater {
        /// Whether the caller also explicitly requires an existing deadline.
        require_expiry: bool,
    },

    /// Change the deadline only if the new deadline is earlier.
    Less {
        /// Whether the caller also requires an existing deadline.
        require_expiry: bool,
    },
}

impl ExpireCondition {
    /// Evaluates the condition for a live key, treating persistence as an infinite deadline.
    pub(crate) fn allows(self, current: Option<Duration>, proposed: Duration) -> bool {
        match self {
            Self::Always => true,
            Self::NoExpiry => current.is_none(),
            Self::HasExpiry => current.is_some(),
            Self::Greater { .. } => current.is_some_and(|deadline| proposed > deadline),
            Self::Less { require_expiry } => {
                current.map_or(!require_expiry, |deadline| proposed < deadline)
            }
        }
    }
}
