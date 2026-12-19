use crate::Revision;

/// A precondition evaluated against the current logical state of a record before applying a
/// mutation.
///
/// Expired records are considered absent, regardless of whether their physical storage has already
/// been reclaimed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// Allows the mutation regardless of record existence.
    Any,

    /// Allows the mutation only when no live record exists.
    Absent,

    /// Allows the mutation only when a live record exists.
    Present,

    /// Allows the mutation only when the current live record has exactly the specified revision.
    Matches(Revision),
}

impl Guard {
    /// Evaluates this precondition against an observed record state.
    ///
    /// The caller must represent missing and expired records as `None`.
    ///
    /// This method only evaluates the condition. Atomic validation and mutation are the
    /// responsibility of the storage engine.
    #[inline]
    #[must_use]
    pub fn allows(self, current: Option<Revision>) -> bool {
        match self {
            Self::Any => true,
            Self::Absent => current.is_none(),
            Self::Present => current.is_some(),
            Self::Matches(expected) => current == Some(expected),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Guard;
    use crate::Revision;
    use std::num::NonZeroU64;

    fn revision(sequence: u64) -> Revision {
        Revision {
            lineage: 1,
            partition: 0,
            sequence: NonZeroU64::new(sequence).unwrap(),
        }
    }

    #[test]
    fn guards_follow_their_truth_table() {
        let expected = revision(42);
        let different = revision(43);

        let cases = [
            (Guard::Any, [true, true, true]),
            (Guard::Absent, [true, false, false]),
            (Guard::Present, [false, true, true]),
            (Guard::Matches(expected), [false, true, false]),
        ];

        let states = [None, Some(expected), Some(different)];

        for (guard, results) in cases {
            for (state, allowed) in states.into_iter().zip(results) {
                assert_eq!(
                    guard.allows(state),
                    allowed,
                    "guard={guard:?}, state={state:?}",
                );
            }
        }
    }

    #[test]
    fn matching_requires_the_complete_revision() {
        let expected = revision(42);

        let different_lineage = Revision {
            lineage: 2,
            ..expected
        };

        let different_partition = Revision {
            partition: 1,
            ..expected
        };

        let guard = Guard::Matches(expected);

        assert!(!guard.allows(Some(different_lineage)));
        assert!(!guard.allows(Some(different_partition)));
    }

    #[test]
    fn stale_revision_rejects_a_recreated_record() {
        let original = revision(42);
        let recreated = revision(44);

        let guard = Guard::Matches(original);

        assert!(guard.allows(Some(original)));
        assert!(!guard.allows(None));
        assert!(!guard.allows(Some(recreated)));
    }
}
