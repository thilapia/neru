use crate::{Action, Guard, KeyRef, PutExpiry};

/// A request to mutate a single record.
///
/// The key and any replacement payload are borrowed from the caller. Constructing an edit does not
/// modify the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "an edit only takes effect when applied to an engine"]
pub struct Edit<'a> {
    /// The record targeted by this mutation.
    pub key: KeyRef<'a>,

    /// The precondition evaluated against the current live record.
    pub guard: Guard,

    /// The requested change.
    pub action: Action<'a>,

    /// Whether to retain and return the previous live record, including when the guard rejects the
    /// mutation.
    pub return_previous: bool,
}

impl<'a> Edit<'a> {
    /// Creates and unconditional mutation request.
    ///
    /// The previous record is not retained by default.
    #[inline]
    pub const fn new(key: KeyRef<'a>, action: Action<'a>) -> Self {
        Self {
            key,
            guard: Guard::Any,
            action,
            return_previous: false,
        }
    }

    /// Creates a put request that clears any existing expiration.
    #[inline]
    pub const fn put(key: KeyRef<'a>, value: &'a [u8]) -> Self {
        Self::new(
            key,
            Action::Put {
                value,
                expiry: PutExpiry::Clear,
            },
        )
    }

    /// Creates a request to remove a record.
    #[inline]
    pub const fn remove(key: KeyRef<'a>) -> Self {
        Self::new(key, Action::Remove)
    }

    /// Replaces the precondition governing this mutation.
    #[inline]
    pub const fn when(mut self, guard: Guard) -> Self {
        self.guard = guard;
        self
    }

    /// Requests the previous live record, even if the guard fails.
    #[inline]
    pub const fn returning_previous(mut self) -> Self {
        self.return_previous = true;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_is_unconditional_and_clears_expiration() {
        let key = KeyRef::new(1, b"hello");

        let edit = Edit::put(key, b"world");

        assert_eq!(edit.key, key);
        assert_eq!(edit.guard, Guard::Any);
        assert!(!edit.return_previous);

        assert_eq!(
            edit.action,
            Action::Put {
                value: b"world",
                expiry: PutExpiry::Clear,
            },
        );
    }

    #[test]
    fn remove_is_unconditional_by_default() {
        let key = KeyRef::new(1, b"hello");

        let edit = Edit::remove(key);

        assert_eq!(edit.key, key);
        assert_eq!(edit.guard, Guard::Any);
        assert_eq!(edit.action, Action::Remove);
        assert!(!edit.return_previous);
    }

    #[test]
    fn builders_preserve_the_requested_action() {
        let key = KeyRef::new(1, b"hello");
        let original = Edit::put(key, b"world");
        let conditional = original.when(Guard::Absent).returning_previous();

        assert_eq!(conditional.key, original.key);
        assert_eq!(conditional.action, original.action);

        assert_eq!(conditional.guard, Guard::Absent);
        assert!(conditional.return_previous);

        assert_eq!(original.guard, Guard::Any);
        assert!(!original.return_previous);
    }

    #[test]
    fn when_replaces_the_previous_guard() {
        let key = KeyRef::new(1, b"hello");

        let edit = Edit::put(key, b"world")
            .when(Guard::Absent)
            .when(Guard::Present);

        assert_eq!(edit.guard, Guard::Present);
    }

    #[test]
    fn edit_borrows_key_and_payload() {
        let key_bytes = Vec::from(b"document:42");
        let payload = Vec::from(b"document contents");

        let key = KeyRef::new(1, &key_bytes);

        let edit = Edit::put(key, &payload)
            .when(Guard::Absent)
            .returning_previous();

        let Action::Put { value, .. } = edit.action else {
            panic!("expected a put action");
        };

        assert_eq!(edit.key.bytes.as_ptr(), key_bytes.as_ptr());
        assert_eq!(value.as_ptr(), payload.as_ptr());
    }
}
