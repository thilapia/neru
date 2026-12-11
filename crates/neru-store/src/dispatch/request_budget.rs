use super::request_permit::RequestPermit;
use crate::StoreError;
use event_listener::Event;
use std::num::NonZeroU64;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

/// Optional byte admission shared by producers of one shard inbox.
pub(crate) struct RequestBudget {
    /// Maximum logical bytes held by admitted requests.
    limit: u64,

    /// Bytes currently reserved by request permits.
    used: AtomicU64,

    /// Set permanently before the first slow-path listener registers.
    has_waited: AtomicBool,

    /// Wakes producers when a request releases its permit.
    released: Event,
}

impl RequestBudget {
    /// Creates a byte budget with no admitted requests.
    pub(crate) fn new(limit: NonZeroU64) -> Arc<Self> {
        Arc::new(Self {
            limit: limit.get(),
            used: AtomicU64::new(0),
            has_waited: AtomicBool::new(false),
            released: Event::new(),
        })
    }

    /// Awaits enough capacity for a request, rejecting requests larger than the limit.
    pub(crate) async fn acquire(self: &Arc<Self>, bytes: u64) -> Result<RequestPermit, StoreError> {
        if bytes > self.limit {
            return Err(StoreError::RequestTooLarge);
        }

        if !self.try_reserve(bytes) {
            self.has_waited.store(true, Ordering::SeqCst);
            loop {
                let listener = self.released.listen();

                if self.try_reserve(bytes) {
                    break;
                }

                listener.await;
            }
        }

        Ok(RequestPermit::new(Arc::clone(self), bytes))
    }

    /// Returns the current number of reserved logical bytes.
    pub(crate) fn used(&self) -> u64 {
        self.used.load(Ordering::Relaxed)
    }

    /// Releases capacity and wakes waiters, which may request different byte counts.
    pub(super) fn release(&self, bytes: u64) {
        // If this observes false, the release precedes the first waiter's
        // registration and second reservation attempt in the SeqCst order.
        self.used.fetch_sub(bytes, Ordering::SeqCst);
        if self.has_waited.load(Ordering::SeqCst) {
            self.released.notify(usize::MAX);
        }
    }

    /// Tries to reserve capacity without registering a waiter.
    fn try_reserve(&self, bytes: u64) -> bool {
        self.used
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |used| {
                used.checked_add(bytes).filter(|&next| next <= self.limit)
            })
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{Future, poll_fn};
    use std::task::Poll;
    use std::time::Duration;

    #[tokio::test]
    async fn releasing_a_permit_wakes_a_waiting_producer() {
        let budget = RequestBudget::new(NonZeroU64::new(4).unwrap());
        let held = budget.acquire(4).await.unwrap();
        let mut waiting = Box::pin(budget.acquire(3));
        poll_fn(|cx| {
            assert!(waiting.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(held);

        let permit = tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(budget.used(), 3);
        drop(permit);
        assert_eq!(budget.used(), 0);
    }
}
