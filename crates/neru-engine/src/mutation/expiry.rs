use std::time::{Duration, Instant, SystemTime};

/// Specifies a new expiration for a record.
///
/// Expiration requests are resolved into monotonic deadlines when the mutation executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expiry {
    /// Expires the record after the given duration.
    After(Duration),

    /// Expires the record at the given wall-clock timestamp.
    At(SystemTime),
}

/// Determines how a put operation affects record expiration.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PutExpiry {
    /// Removes any existing expiration deadline.
    #[default]
    Clear,

    /// Preserves the deadline of the current live record.
    ///
    /// New records are created without expiration.
    Keep,

    /// Establishes a new expiration deadline.
    Set(Expiry),
}

/// A condition evaluated when establishing a new expiration deadline.
///
/// A live record without expiration is treated as having an infinite deadline for ordering
/// comparisons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeadlineCondition {
    /// Allows any proposed deadline.
    Any,

    /// Allows a deadline only when the record has no expiration.
    Absent,

    /// Allows a deadline only when the record already expires.
    Present,

    /// Allows only a deadline earlier than the current deadline.
    Earlier,

    /// Allows only a deadline after than the current deadline.
    Later,
}

impl DeadlineCondition {
    /// Evaluates whether a proposed deadline satisfies this condition.
    ///
    /// The current deadline must belong to a live record. A value of `None` represents a record
    /// without expiration.
    #[inline]
    #[must_use]
    pub fn allows(self, current: Option<Instant>, proposed: Instant) -> bool {
        match self {
            Self::Any => true,
            Self::Absent => current.is_none(),
            Self::Present => current.is_some(),
            Self::Earlier => current.is_none_or(|deadline| proposed < deadline),
            Self::Later => current.is_some_and(|deadline| proposed > deadline),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_expiry_defaults_to_clear() {
        assert_eq!(PutExpiry::default(), PutExpiry::Clear);
    }

    #[test]
    fn deadline_conditions_follow_their_truth_table() {
        let now = Instant::now();

        let current = now + Duration::from_secs(60);

        let earlier = now + Duration::from_secs(30);
        let later = now + Duration::from_secs(90);

        let cases = [
            (DeadlineCondition::Any, [true, true, true, true]),
            (DeadlineCondition::Absent, [true, false, false, false]),
            (DeadlineCondition::Present, [false, true, true, true]),
            (DeadlineCondition::Earlier, [true, true, false, false]),
            (DeadlineCondition::Later, [false, false, false, true]),
        ];

        let states = [
            (None, earlier),
            (Some(current), earlier),
            (Some(current), current),
            (Some(current), later),
        ];

        for (condition, results) in cases {
            for ((existing, proposed), expected) in states.into_iter().zip(results) {
                assert_eq!(
                    condition.allows(existing, proposed),
                    expected,
                    "condition={condition:?}, \
                 existing={existing:?}, \
                 proposed={proposed:?}",
                );
            }
        }
    }

    #[test]
    fn persistent_deadlines_are_treated_as_infinite() {
        let proposed = Instant::now() + Duration::from_secs(60);

        assert!(DeadlineCondition::Earlier.allows(None, proposed));
        assert!(!DeadlineCondition::Later.allows(None, proposed));
    }

    #[test]
    fn deadline_ordering_is_strict() {
        let deadline = Instant::now();

        assert!(!DeadlineCondition::Earlier.allows(Some(deadline), deadline));
        assert!(!DeadlineCondition::Later.allows(Some(deadline), deadline));
    }
}
