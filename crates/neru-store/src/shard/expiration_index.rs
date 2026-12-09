use bytes::Bytes;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// Tracks shard keys in expiration order.
#[derive(Default)]
pub(super) struct ExpirationIndex {
    /// Maps each deadline to a nonempty set of keys.
    by_deadline: BTreeMap<Duration, BTreeSet<Bytes>>,
}

impl ExpirationIndex {
    /// Adds a key to the set for `deadline`.
    pub(super) fn insert(&mut self, deadline: Duration, key: Bytes) {
        self.by_deadline.entry(deadline).or_default().insert(key);
    }

    /// Removes a key from `deadline` if present and drops the set if it becomes empty.
    pub(super) fn remove(&mut self, deadline: Duration, key: &[u8]) {
        let Some(keys) = self.by_deadline.get_mut(&deadline) else {
            return;
        };

        keys.remove(key);
        if keys.is_empty() {
            self.by_deadline.remove(&deadline);
        }
    }

    /// Returns the earliest deadline, or `None` if the index is empty.
    pub(super) fn next_deadline(&self) -> Option<Duration> {
        self.by_deadline
            .first_key_value()
            .map(|(&deadline, _)| deadline)
    }

    /// Removes and returns the earliest `(deadline, key)` due at or before `now`.
    ///
    /// Breaks deadline ties by key byte order and returns [None] if nothing is due.
    pub(super) fn pop_due(&mut self, now: Duration) -> Option<(Duration, Bytes)> {
        let mut bucket = self.by_deadline.first_entry()?;
        let deadline = *bucket.key();
        if deadline > now {
            return None;
        }

        let key = bucket
            .get_mut()
            .pop_first()
            .expect("the expiration index never stores empty buckets");

        if bucket.get().is_empty() {
            bucket.remove();
        }

        Some((deadline, key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pops_keys_at_their_deadline_including_shared_deadlines() {
        let mut index = ExpirationIndex::default();
        let due = Duration::from_secs(5);
        let later = Duration::from_secs(10);

        index.insert(later, Bytes::from_static(b"later"));
        index.insert(due, Bytes::from_static(b"a"));
        index.insert(due, Bytes::from_static(b"b"));

        assert_eq!(index.next_deadline(), Some(due));
        assert!(index.pop_due(due - Duration::from_millis(1)).is_none());

        assert_eq!(index.pop_due(due), Some((due, Bytes::from_static(b"a"))));
        assert_eq!(index.pop_due(due), Some((due, Bytes::from_static(b"b"))));
        assert!(index.pop_due(due).is_none());
        assert_eq!(index.next_deadline(), Some(later));
    }

    #[test]
    fn rescheduling_a_key_removes_its_old_deadline() {
        let mut index = ExpirationIndex::default();
        let key = Bytes::from_static(b"session");
        let old = Duration::from_secs(5);
        let new = Duration::from_secs(10);

        index.insert(old, key.clone());
        index.remove(old, key.as_ref());
        index.insert(new, key.clone());

        assert!(index.pop_due(old).is_none());
        assert_eq!(index.pop_due(new), Some((new, key)));
        assert_eq!(index.next_deadline(), None);
    }
}
