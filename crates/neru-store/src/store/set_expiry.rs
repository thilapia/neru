use crate::StoreError;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Expiration to apply when a SET succeeds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SetExpiry {
    /// Clear any old deadline.
    #[default]
    Persistent,

    /// Preserve the existing live entry's deadline, if present.
    Keep,

    /// Set a positive lifetime measured from command execution.
    Relative(Duration),

    /// Set a nonzero Unix deadline. A deadline already reached expires the key immediately.
    UnixTime(Duration),
}

impl SetExpiry {
    /// Resolves the requested expiration onto the shard's monotonic clock.
    pub(crate) fn deadline(
        self,
        now: Duration,
        previous: Option<Duration>,
        wall_time: impl FnOnce() -> SystemTime,
    ) -> Result<Option<Duration>, StoreError> {
        let remaining = match self {
            Self::Persistent => return Ok(None),
            Self::Keep => return Ok(previous),
            Self::Relative(ttl) if !ttl.is_zero() => ttl,
            Self::UnixTime(deadline) if !deadline.is_zero() => {
                match wall_time().duration_since(UNIX_EPOCH) {
                    Ok(wall_now) => deadline.saturating_sub(wall_now),
                    Err(before_epoch) => deadline
                        .checked_add(before_epoch.duration())
                        .ok_or(StoreError::InvalidTtl)?,
                }
            }
            _ => return Err(StoreError::InvalidTtl),
        };

        now.checked_add(remaining)
            .map(Some)
            .ok_or(StoreError::InvalidTtl)
    }
}
