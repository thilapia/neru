mod error;
mod expire_condition;
mod set_condition;
mod set_expiry;
mod set_input;
mod set_options;
mod set_outcome;
mod shard_stats;

pub use error::StoreError;
pub use expire_condition::ExpireCondition;
pub use set_condition::SetCondition;
pub use set_expiry::SetExpiry;
pub(crate) use set_input::SetInput;
pub use set_options::SetOptions;
pub use set_outcome::SetOutcome;
pub use shard_stats::ShardStats;

use crate::dispatch::{RequestBudget, RequestPermit, ShardRequest, ShardRouter};
use crate::shard::{ShardCommand, ShardCore, spawn_shard};
use crate::storage::Ttl;
use crate::{ReadLease, StoreConfig};
use bytes::Bytes;
use crossfire::{MAsyncTx, Tx, mpsc, spsc};
use std::io;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::sync::{Arc, RwLock, RwLockWriteGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Shared handle to an in-memory store with one worker thread per shard.
///
/// Small operations can use an uncontended shard directly. Workers handle queued operations and
/// expiration maintenance. Dropping the final handle closes the inboxes and joins the workers.
pub struct Store {
    /// Selects the shard inbox for each binary key.
    router: ShardRouter,

    /// Bounded command senders indexed by shard.
    inboxes: Vec<MAsyncTx<mpsc::Array<ShardRequest>>>,

    /// Optional byte admission budgets indexed by shard.
    request_budgets: Option<Vec<Arc<RequestBudget>>>,

    /// Shard state shared with the workers for uncontended operations.
    shards: Vec<Arc<RwLock<ShardCore>>>,

    /// Common epoch used by both inline commands and expiration maintenance.
    clock: Instant,

    /// Worker handles joined when the store shuts down.
    workers: Vec<JoinHandle<()>>,
}

impl Store {
    /// Limits hashing and copying on the caller's task.
    const INLINE_PAYLOAD_BYTES: u64 = 16 * 1024;

    /// Gives a short, concurrent write a chance to finish before paying for a worker handoff.
    fn try_inline_write(&self, shard: usize) -> Option<RwLockWriteGuard<'_, ShardCore>> {
        for _ in 0..32 {
            if let Ok(core) = self.shards[shard].try_write() {
                return Some(core);
            }
            std::hint::spin_loop();
        }
        None
    }

    /// Starts the configured shards with up to `queue_depth` buffered commands per inbox.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if initial capacity cannot be reserved or a worker cannot be started.
    pub fn start(mut config: StoreConfig, queue_depth: NonZeroUsize) -> io::Result<Arc<Self>> {
        config.queue_depth = queue_depth;
        Self::start_configured(config)
    }

    /// Starts the shard workers using the queue depth in the configuration.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if initial capacity cannot be reserved or a worker cannot be started.
    pub fn start_configured(config: StoreConfig) -> io::Result<Arc<Self>> {
        let shard_count = config.shard_count;
        let mut store = Self {
            router: ShardRouter::new(shard_count),
            inboxes: Vec::with_capacity(shard_count.get()),
            request_budgets: config.queued_request_bytes_per_shard.map(|limit| {
                (0..shard_count.get())
                    .map(|_| RequestBudget::new(limit))
                    .collect()
            }),
            workers: Vec::with_capacity(shard_count.get()),
            shards: Vec::with_capacity(shard_count.get()),
            clock: Instant::now(),
        };

        for index in 0..shard_count.get() {
            let (sender, receiver) = mpsc::bounded_async_blocking(config.queue_depth.get());

            let worker = spawn_shard(index, receiver, config, store.clock)?;

            store.inboxes.push(sender);
            store.shards.push(worker.core);
            store.workers.push(worker.thread);
        }

        Ok(Arc::new(store))
    }

    /// Stores a persistent value, clearing any previous TTL on success.
    ///
    /// Returns when the shard acknowledges the write. A byte-limit rejection preserves the previous
    /// value and its deadline.
    pub async fn set(&self, key: Bytes, value: Bytes) -> Result<(), StoreError> {
        self.set_with_options(key, value, SetOptions::default())
            .await
            .map(|_| ())
    }

    /// Stores a value with a lifetime measured from when the shard applies the write.
    ///
    /// A zero lifetime or unrepresentable deadline returns [`StoreError::InvalidTtl`].
    pub async fn set_with_ttl(
        &self,
        key: Bytes,
        value: Bytes,
        ttl: Duration,
    ) -> Result<(), StoreError> {
        self.set_with_options(
            key,
            value,
            SetOptions {
                expiry: SetExpiry::Relative(ttl),
                ..SetOptions::default()
            },
        )
        .await
        .map(|_| ())
    }

    /// Evaluates a SET condition, captures the previous value if requested, and applies the
    /// write and its expiration together on the same shard.
    pub async fn set_with_options(
        &self,
        key: Bytes,
        value: Bytes,
        options: SetOptions,
    ) -> Result<SetOutcome, StoreError> {
        self.submit_set(SetInput::Parts { key, value }, options)
            .await
    }

    /// Submits a write by moving one buffer containing both arguments to its shard.
    ///
    /// The queue budget counts the frame's length. The storage budget counts the compact key and
    /// value backing admitted by the shard.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidArgumentRange`] if either range lies outside the frame.
    ///
    /// Other errors are the same as for [`Self::set_with_options`].
    pub async fn set_from_frame(
        &self,
        frame: Bytes,
        key: Range<usize>,
        value: Range<usize>,
        options: SetOptions,
    ) -> Result<SetOutcome, StoreError> {
        if frame.get(key.clone()).is_none() || frame.get(value.clone()).is_none() {
            return Err(StoreError::InvalidArgumentRange);
        }

        self.submit_set(SetInput::Frame { frame, key, value }, options)
            .await
    }

    /// Routes a SET using the key borrowed from its input buffers.
    async fn submit_set(
        &self,
        mut input: SetInput,
        options: SetOptions,
    ) -> Result<SetOutcome, StoreError> {
        let shard = self.router.shard_index(input.key());
        // Frame-backed SETs are admitted at their original size, before compaction.
        let bytes = input.payload_bytes();
        let permit = self.admit(shard, bytes).await?;
        if options == SetOptions::default() && bytes <= Self::INLINE_PAYLOAD_BYTES {
            if input.value().len() >= 1024 {
                if let Some(mut core) = self.try_inline_write(shard)
                    && core.try_reuse_value(input.key(), input.value())
                {
                    return Ok(SetOutcome {
                        applied: true,
                        previous: None,
                    });
                }
                input = input.prepare();
            }
            if let Some(mut core) = self.try_inline_write(shard) {
                let applied = match &mut input {
                    SetInput::Prepared { key, value } => {
                        core.set_prepared(key, value, None).is_ok()
                    }
                    input => core.try_set_inline(input.key(), input.value()),
                };
                if applied {
                    return Ok(SetOutcome {
                        applied: true,
                        previous: None,
                    });
                }
            }
        }
        self.submit(shard, permit, |reply| ShardCommand::Set {
            input,
            options,
            reply,
        })
        .await?
    }

    /// Returns a lease for a live value, or `None` if the key is missing or expired.
    pub async fn get(&self, key: Bytes) -> Result<Option<ReadLease>, StoreError> {
        self.submit_inline_key(
            key,
            |shard, key| {
                let core = shard.try_read().ok()?;
                Some(core.get(key, self.clock.elapsed()))
            },
            |key, reply| ShardCommand::Get { key, reply },
        )
        .await
    }

    /// Removes a key and returns whether it was live at the time of removal.
    pub async fn del(&self, key: Bytes) -> Result<bool, StoreError> {
        self.submit_inline_key(
            key,
            |shard, key| {
                // A miss can finish alongside other readers. Recheck under exclusive
                // access before removing a resident key, including an expired entry.
                if let Ok(core) = shard.try_read()
                    && !core.contains_resident(key)
                {
                    return Some(false);
                }
                let mut core = shard.try_write().ok()?;
                Some(core.del(key, self.clock.elapsed()))
            },
            |key, reply| ShardCommand::Del { key, reply },
        )
        .await
    }

    /// Returns the expiration status of a key when its shard handles the query.
    pub async fn ttl(&self, key: Bytes) -> Result<Ttl, StoreError> {
        self.submit_inline_key(
            key,
            |shard, key| {
                let core = shard.try_read().ok()?;
                Some(core.ttl(key, self.clock.elapsed()))
            },
            |key, reply| ShardCommand::Ttl { key, reply },
        )
        .await
    }

    /// Sets a live key's lifetime from the time the shard handles the command.
    ///
    /// A zero lifetime deletes the key immediately. A missing or expired key returns `false`.
    pub async fn expire(&self, key: Bytes, ttl: Duration) -> Result<bool, StoreError> {
        self.expire_with_condition(key, ttl, ExpireCondition::Always)
            .await
    }

    /// Evaluates a condition on a live key and changes its expiration on the same shard.
    ///
    /// A zero lifetime deletes the key only if the condition succeeds.
    pub async fn expire_with_condition(
        &self,
        key: Bytes,
        ttl: Duration,
        condition: ExpireCondition,
    ) -> Result<bool, StoreError> {
        let shard = self.router.shard_index(&key);
        let permit = self.admit(shard, key.len() as u64).await?;
        self.submit(shard, permit, |reply| ShardCommand::Expire {
            key,
            ttl,
            condition,
            reply,
        })
        .await?
    }

    /// Returns one snapshot per shard in routing order.
    ///
    /// Each shard takes its snapshot when it handles its own request.
    pub async fn stats(&self) -> Result<Vec<ShardStats>, StoreError> {
        let mut snapshots = Vec::with_capacity(self.inboxes.len());

        for shard in 0..self.inboxes.len() {
            let mut snapshot = self
                .submit(shard, None, |reply| ShardCommand::Stats { reply })
                .await?;
            snapshot.queued_request_bytes = self
                .request_budgets
                .as_ref()
                .map(|budgets| budgets[shard].used());
            snapshots.push(snapshot);
        }

        Ok(snapshots)
    }

    /// Reserves the original payload until inline execution or queued processing finishes.
    async fn admit(&self, shard: usize, bytes: u64) -> Result<Option<RequestPermit>, StoreError> {
        match &self.request_budgets {
            Some(budgets) if bytes != 0 => Ok(Some(budgets[shard].acquire(bytes).await?)),
            _ => Ok(None),
        }
    }

    /// Tries an admitted single-key operation once before transferring it to the worker.
    async fn submit_inline_key<T: Send + 'static>(
        &self,
        key: Bytes,
        inline: impl FnOnce(&RwLock<ShardCore>, &[u8]) -> Option<T>,
        make_command: impl FnOnce(Bytes, Tx<spsc::Array<T>>) -> ShardCommand,
    ) -> Result<T, StoreError> {
        let shard = self.router.shard_index(&key);
        let bytes = key.len() as u64;
        let permit = self.admit(shard, bytes).await?;
        if bytes <= Self::INLINE_PAYLOAD_BYTES
            && let Some(result) = inline(&self.shards[shard], &key)
        {
            return Ok(result);
        }
        self.submit(shard, permit, |reply| make_command(key, reply))
            .await
    }

    /// Transfers an admitted request to the worker and awaits its reply.
    async fn submit<T: Send + 'static>(
        &self,
        shard: usize,
        permit: Option<RequestPermit>,
        make_command: impl FnOnce(Tx<spsc::Array<T>>) -> ShardCommand,
    ) -> Result<T, StoreError> {
        let (reply, completion) = spsc::bounded_blocking_async(1);
        let command = make_command(reply);

        self.inboxes[shard]
            .send(ShardRequest::new(command, permit))
            .await
            .map_err(|_| StoreError::InboxClosed)?;

        completion.recv().await.map_err(|_| StoreError::ReplyLost)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.inboxes.clear();

        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU64;
    use std::task::{Context, Poll, Waker};

    #[tokio::test]
    async fn plain_set_preserves_a_read_lease_on_same_size_overwrite() {
        let store = Store::start_configured(StoreConfig::default()).unwrap();
        let key = Bytes::from_static(b"key");
        let first = Bytes::from_static(&[1; 4096]);
        let second = Bytes::from_static(&[2; 4096]);
        store.set(key.clone(), second.clone()).await.unwrap();
        let held = store.get(key.clone()).await.unwrap().unwrap();
        store.set(key.clone(), first.clone()).await.unwrap();
        assert_eq!(held.as_ref(), second.as_ref());
        assert_eq!(
            store.get(key).await.unwrap().unwrap().as_ref(),
            first.as_ref()
        );
    }

    #[tokio::test]
    async fn metadata_commands_respect_admission_and_queue_on_contention() {
        let store = Store::start_configured(StoreConfig {
            queued_request_bytes_per_shard: NonZeroU64::new(2),
            ..StoreConfig::default()
        })
        .unwrap();
        let key = Bytes::from_static(b"k");
        store
            .set(key.clone(), Bytes::from_static(b"v"))
            .await
            .unwrap();
        let oversized = Bytes::from_static(b"abc");
        assert!(matches!(
            store.ttl(oversized.clone()).await,
            Err(StoreError::RequestTooLarge)
        ));
        assert!(matches!(
            store.del(oversized).await,
            Err(StoreError::RequestTooLarge)
        ));
        let mut ttl = std::pin::pin!(store.ttl(key.clone()));
        let mut del = std::pin::pin!(store.del(key.clone()));
        {
            let _locked = store.shards[store.router.shard_index(&key)]
                .write()
                .unwrap();
            let mut cx = Context::from_waker(Waker::noop());
            assert!(ttl.as_mut().poll(&mut cx).is_pending());
            assert!(del.as_mut().poll(&mut cx).is_pending());
        }
        assert_eq!(ttl.await.unwrap(), Ttl::Persistent);
        assert!(del.await.unwrap());
        assert_eq!(store.ttl(key.clone()).await.unwrap(), Ttl::Missing);
        assert!(!store.del(key).await.unwrap());
    }

    #[tokio::test]
    async fn inline_reads_complete_while_another_reader_holds_the_shard() {
        let mut store = Store::start_configured(StoreConfig {
            shard_count: NonZeroUsize::MIN,
            ..StoreConfig::default()
        })
        .unwrap();
        let key = Bytes::from_static(b"k");
        store
            .set(key.clone(), Bytes::from_static(b"value"))
            .await
            .unwrap();
        // The startup maintenance pass takes a write lock. Stop the sole
        // worker so a legitimately waiting writer cannot affect this test.
        let store = Arc::get_mut(&mut store).unwrap();
        store.inboxes.clear();
        store.workers.pop().unwrap().join().unwrap();
        let _reader = store.shards[0].read().unwrap();
        let mut cx = Context::from_waker(Waker::noop());
        let mut get = std::pin::pin!(store.get(key.clone()));
        assert!(
            matches!(get.as_mut().poll(&mut cx), Poll::Ready(Ok(Some(value))) if value.as_ref() == b"value")
        );
        let mut ttl = std::pin::pin!(store.ttl(key));
        assert!(matches!(
            ttl.as_mut().poll(&mut cx),
            Poll::Ready(Ok(Ttl::Persistent))
        ));
        let mut del = std::pin::pin!(store.del(Bytes::from_static(b"missing")));
        assert!(matches!(del.as_mut().poll(&mut cx), Poll::Ready(Ok(false))));
    }

    #[tokio::test]
    async fn contended_get_and_set_wait_for_the_shard() {
        let store = Store::start_configured(StoreConfig::default()).unwrap();
        let key = Bytes::from_static(b"k");
        let shard = store.router.shard_index(&key);
        let value = Bytes::from_static(&[0xff; 4096]);
        let mut set = std::pin::pin!(store.set(key.clone(), value.clone()));
        {
            let _locked = store.shards[shard].write().unwrap();
            let mut cx = Context::from_waker(Waker::noop());
            assert!(matches!(set.as_mut().poll(&mut cx), Poll::Pending));
        }
        set.await.unwrap();

        let mut get = std::pin::pin!(store.get(key));
        {
            let _locked = store.shards[shard].write().unwrap();
            let mut cx = Context::from_waker(Waker::noop());
            assert!(matches!(get.as_mut().poll(&mut cx), Poll::Pending));
        }
        assert_eq!(get.await.unwrap().unwrap().as_ref(), value.as_ref());
    }

    #[tokio::test]
    async fn budgeted_get_waits_for_capacity_even_when_the_shard_is_idle() {
        let store = Store::start_configured(StoreConfig {
            queued_request_bytes_per_shard: NonZeroU64::new(1),
            ..StoreConfig::default()
        })
        .unwrap();
        let budget = &store.request_budgets.as_ref().unwrap()[0];
        let held = budget.acquire(1).await.unwrap();
        assert!(matches!(
            store.get(Bytes::from_static(b"ab")).await,
            Err(StoreError::RequestTooLarge)
        ));
        let key = Bytes::from_static(b"k");
        let mut waiting = Box::pin(store.get(key.clone()));
        assert!(
            waiting
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        drop(waiting);
        assert_eq!(budget.used(), 1);
        drop(held);
        assert!(store.get(key).await.unwrap().is_none());
        assert_eq!(
            store.stats().await.unwrap()[0].queued_request_bytes,
            Some(0)
        );
    }

    #[tokio::test]
    async fn contended_prepared_set_keeps_the_original_frame_permit_after_cancellation() {
        let frame = Bytes::from(vec![b'x'; 2048]);
        let store = Store::start_configured(StoreConfig {
            queued_request_bytes_per_shard: NonZeroU64::new(frame.len() as u64),
            ..StoreConfig::default()
        })
        .unwrap();
        let mut set = Box::pin(store.set_from_frame(frame, 0..1, 8..1032, SetOptions::default()));
        {
            let _locked = store.shards[0].write().unwrap();
            assert!(
                set.as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                    .is_pending()
            );
            drop(set);
            assert_eq!(store.request_budgets.as_ref().unwrap()[0].used(), 2048);
        }
        // The stats request follows the abandoned SET in the worker's FIFO.
        let stats = store.stats().await.unwrap()[0];
        assert_eq!(stats.queued_request_bytes, Some(0));
        assert_eq!(stats.charged_bytes, 1025);
        let value = store.get(Bytes::from_static(b"x")).await.unwrap().unwrap();
        assert_eq!(value.as_ref(), &[b'x'; 1024]);
    }

    #[tokio::test]
    async fn set_from_frame_checks_ranges_and_accounts_for_request_and_storage_separately() {
        let store = Store::start_configured(StoreConfig {
            byte_limit_per_shard: NonZeroU64::new(3).unwrap(),
            queued_request_bytes_per_shard: NonZeroU64::new(9),
            ..StoreConfig::default()
        })
        .unwrap();
        let options = SetOptions::default();
        let frame = Bytes::from_static(b"x\0|\xffy|end");
        let key = Bytes::from_static(b"\0");

        assert!(matches!(
            store
                .set_from_frame(frame.clone(), 1..2, 3..10, options)
                .await,
            Err(StoreError::InvalidArgumentRange)
        ));
        assert!(matches!(
            store
                .set_from_frame(Bytes::from_static(b"x\0|\xffy|extra"), 1..2, 3..5, options)
                .await,
            Err(StoreError::RequestTooLarge)
        ));
        assert!(store.get(key.clone()).await.unwrap().is_none());

        assert!(
            store
                .set_from_frame(frame, 1..2, 3..5, options)
                .await
                .unwrap()
                .applied
        );
        let value = store.get(key).await.unwrap().unwrap();
        assert_eq!(value.as_ref(), b"\xffy");
        let stats = &store.stats().await.unwrap()[0];
        assert_eq!(stats.charged_bytes, 3);
        assert_eq!(stats.queued_request_bytes, Some(0));
    }

    #[tokio::test]
    async fn concurrent_expire_nx_updates_once_and_zero_honors_its_condition() {
        use crate::ExpireCondition::{Greater, Less, NoExpiry};

        let store = Store::start_configured(StoreConfig::default()).unwrap();
        let key = Bytes::from_static(b"k");
        store
            .set(key.clone(), Bytes::from_static(b"v"))
            .await
            .unwrap();
        let ttl = Duration::from_secs(60);
        let (first, second) = tokio::join!(
            store.expire_with_condition(key.clone(), ttl, NoExpiry),
            store.expire_with_condition(key.clone(), ttl, NoExpiry),
        );
        assert_ne!(first.unwrap(), second.unwrap());

        assert!(
            !store
                .expire_with_condition(
                    key.clone(),
                    Duration::ZERO,
                    Greater {
                        require_expiry: false
                    }
                )
                .await
                .unwrap()
        );
        assert!(
            store
                .expire_with_condition(
                    key.clone(),
                    Duration::ZERO,
                    Less {
                        require_expiry: true
                    }
                )
                .await
                .unwrap()
        );
        assert!(store.get(key.clone()).await.unwrap().is_none());
        assert!(
            !store
                .expire_with_condition(key, ttl, NoExpiry)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn concurrent_conditional_sets_have_one_winner() {
        use crate::{SetCondition, SetOptions};

        let store = Store::start_configured(StoreConfig::default()).unwrap();
        let key = Bytes::from_static(b"winner");
        let options = SetOptions {
            condition: SetCondition::IfMissing,
            return_previous: true,
            ..SetOptions::default()
        };
        let (first, second) = tokio::join!(
            store.set_with_options(key.clone(), Bytes::from_static(b"first"), options),
            store.set_with_options(key.clone(), Bytes::from_static(b"second"), options),
        );
        let (first, second) = (first.unwrap(), second.unwrap());
        assert_ne!(first.applied, second.applied);
        let (winner, loser, expected) = if first.applied {
            (first, second, b"first".as_slice())
        } else {
            (second, first, b"second".as_slice())
        };
        assert!(winner.previous.is_none());
        assert_eq!(loser.previous.unwrap().as_ref(), expected);
        assert_eq!(store.get(key).await.unwrap().unwrap().as_ref(), expected);
    }

    #[test]
    fn unrepresentable_initial_capacity_returns_a_startup_error() {
        let result = Store::start_configured(StoreConfig {
            initial_entries_per_shard: usize::MAX,
            ..StoreConfig::default()
        });
        assert!(result.is_err());
    }

    #[test]
    fn configured_queue_depth_applies_to_every_shard() {
        let config = StoreConfig {
            shard_count: NonZeroUsize::new(2).unwrap(),
            queue_depth: NonZeroUsize::new(3).unwrap(),
            ..StoreConfig::default()
        };

        let store = Store::start_configured(config).unwrap();
        assert_eq!(store.inboxes.len(), 2);
        assert!(
            store
                .inboxes
                .iter()
                .all(|inbox| inbox.capacity() == Some(3))
        );
    }

    #[tokio::test]
    async fn one_store_can_read_and_write_keys_on_different_shards() {
        let store = Store::start(
            StoreConfig {
                shard_count: NonZeroUsize::new(2).unwrap(),
                ..StoreConfig::default()
            },
            NonZeroUsize::new(8).unwrap(),
        )
        .unwrap();

        let first = Bytes::from_static(b"first");
        let first_shard = store.router.shard_index(&first);
        let second = (0..256)
            .map(|index| Bytes::from(format!("key-{index}")))
            .find(|key| store.router.shard_index(key) != first_shard)
            .expect("a key routed to the other shard");

        store
            .set(first.clone(), Bytes::from_static(b"a"))
            .await
            .unwrap();
        store
            .set(second.clone(), Bytes::from_static(b"b"))
            .await
            .unwrap();

        assert_eq!(store.get(first).await.unwrap().unwrap().as_ref(), b"a");
        assert_eq!(store.get(second).await.unwrap().unwrap().as_ref(), b"b");
    }

    #[tokio::test]
    async fn stats_report_each_shards_budget_in_routing_order() {
        let store = Store::start(
            StoreConfig {
                shard_count: NonZeroUsize::new(2).unwrap(),
                byte_limit_per_shard: NonZeroU64::new(4).unwrap(),
                ..StoreConfig::default()
            },
            NonZeroUsize::MIN,
        )
        .unwrap();

        let key_for_shard = |index| {
            (0..=u8::MAX)
                .map(|byte| [byte])
                .find(|key| store.router.shard_index(key) == index)
                .map(|key| Bytes::copy_from_slice(&key))
                .expect("a key routed to the requested shard")
        };
        let first = key_for_shard(0);
        let second = key_for_shard(1);

        store.set(first, Bytes::from_static(b"abc")).await.unwrap();
        store.set(second, Bytes::from_static(b"x")).await.unwrap();

        assert_eq!(
            store.stats().await.unwrap(),
            [
                ShardStats {
                    byte_limit: 4,
                    charged_bytes: 4,
                    resident_entries: 1,
                    expired_entries: 0,
                    evicted_entries: 0,
                    rejected_writes: 0,
                    queued_request_bytes: None,
                },
                ShardStats {
                    byte_limit: 4,
                    charged_bytes: 2,
                    resident_entries: 1,
                    expired_entries: 0,
                    evicted_entries: 0,
                    rejected_writes: 0,
                    queued_request_bytes: None,
                },
            ]
        );
    }

    #[tokio::test]
    async fn clock_gives_a_recently_read_key_a_second_chance() {
        let store = Store::start_configured(StoreConfig {
            byte_limit_per_shard: NonZeroU64::new(4).unwrap(),
            eviction_policy: crate::EvictionPolicy::Clock,
            ..StoreConfig::default()
        })
        .unwrap();
        let first = Bytes::from_static(b"a");
        let second = Bytes::from_static(b"b");
        let third = Bytes::from_static(b"c");
        let fourth = Bytes::from_static(b"d");
        let value = Bytes::from_static(b"x");

        store.set(first.clone(), value.clone()).await.unwrap();
        store.set(second.clone(), value.clone()).await.unwrap();
        store.set(third.clone(), value.clone()).await.unwrap();
        assert!(store.get(first).await.unwrap().is_none());

        drop(store.get(second.clone()).await.unwrap().unwrap());
        store.set(fourth, value).await.unwrap();

        assert!(store.get(second).await.unwrap().is_some());
        assert!(store.get(third).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn clock_keeps_all_live_keys_when_the_write_cannot_fit() {
        let store = Store::start_configured(StoreConfig {
            byte_limit_per_shard: NonZeroU64::new(6).unwrap(),
            eviction_policy: crate::EvictionPolicy::Clock,
            ..StoreConfig::default()
        })
        .unwrap();
        let first = Bytes::from_static(b"a");
        let second = Bytes::from_static(b"b");
        let incoming = Bytes::from_static(b"c");
        let value = Bytes::from_static(b"xx");
        store.set(first.clone(), value.clone()).await.unwrap();
        store.set(second.clone(), value).await.unwrap();
        let lease = store.get(first.clone()).await.unwrap().unwrap();

        assert!(matches!(
            store
                .set(incoming.clone(), Bytes::from_static(b"xxx"))
                .await,
            Err(StoreError::MemoryLimitReached)
        ));
        assert!(store.get(first.clone()).await.unwrap().is_some());
        assert!(store.get(second.clone()).await.unwrap().is_some());
        assert!(store.get(incoming.clone()).await.unwrap().is_none());
        assert_eq!(lease.as_ref(), b"xx");
        let stats = store.stats().await.unwrap()[0];
        assert_eq!(stats.evicted_entries, 0);
        assert_eq!(stats.rejected_writes, 1);

        drop(lease);
        store
            .set(incoming, Bytes::from_static(b"xxx"))
            .await
            .unwrap();
        assert!(store.get(first).await.unwrap().is_none());
        assert!(store.get(second).await.unwrap().is_none());
        let stats = store.stats().await.unwrap()[0];
        assert_eq!(stats.evicted_entries, 2);
        assert_eq!(stats.rejected_writes, 1);
    }

    #[tokio::test]
    async fn request_larger_than_its_inbox_budget_is_rejected() {
        let store = Store::start_configured(StoreConfig {
            queued_request_bytes_per_shard: NonZeroU64::new(4),
            ..StoreConfig::default()
        })
        .unwrap();
        let key = Bytes::from_static(b"k");

        assert!(matches!(
            store.set(key.clone(), Bytes::from_static(b"abcd")).await,
            Err(StoreError::RequestTooLarge)
        ));
        assert!(store.get(key.clone()).await.unwrap().is_none());
        store.set(key, Bytes::from_static(b"abc")).await.unwrap();
        assert_eq!(
            store.stats().await.unwrap()[0].queued_request_bytes,
            Some(0)
        );
    }

    #[tokio::test]
    async fn deleting_a_key_preserves_an_earlier_lease() {
        let store = Store::start(StoreConfig::default(), NonZeroUsize::MIN).unwrap();
        let key = Bytes::from_static(b"\x00\xff");

        store
            .set(key.clone(), Bytes::from(vec![0, 255, 42]))
            .await
            .unwrap();
        let lease = store.get(key.clone()).await.unwrap().unwrap();

        assert!(store.del(key.clone()).await.unwrap());
        assert!(store.get(key.clone()).await.unwrap().is_none());
        assert!(!store.del(key).await.unwrap());
        assert_eq!(lease.as_ref(), &[0, 255, 42]);
    }

    #[tokio::test]
    async fn ttl_reports_missing_remaining_and_persistent() {
        let store = Store::start(StoreConfig::default(), NonZeroUsize::MIN).unwrap();
        let key = Bytes::from_static(b"session");
        let lifetime = Duration::from_secs(3600);

        assert_eq!(store.ttl(key.clone()).await.unwrap(), Ttl::Missing);

        store
            .set_with_ttl(key.clone(), Bytes::from_static(b"temporary"), lifetime)
            .await
            .unwrap();
        let remaining = store.ttl(key.clone()).await.unwrap();
        assert!(
            matches!(remaining, Ttl::Remaining(time) if time > Duration::ZERO && time <= lifetime)
        );

        store
            .set(key.clone(), Bytes::from_static(b"permanent"))
            .await
            .unwrap();
        assert_eq!(store.ttl(key).await.unwrap(), Ttl::Persistent);
    }

    #[tokio::test]
    async fn invalid_ttl_preserves_the_current_value() {
        let store = Store::start(StoreConfig::default(), NonZeroUsize::MIN).unwrap();
        let key = Bytes::from_static(b"session");

        store
            .set_with_ttl(
                key.clone(),
                Bytes::from_static(b"original"),
                Duration::from_secs(60),
            )
            .await
            .unwrap();

        let result = store
            .set_with_ttl(
                key.clone(),
                Bytes::from_static(b"replacement"),
                Duration::ZERO,
            )
            .await;

        assert!(matches!(result, Err(StoreError::InvalidTtl)));
        assert_eq!(store.get(key).await.unwrap().unwrap().as_ref(), b"original");
    }

    #[tokio::test]
    async fn deleted_value_stays_charged_until_its_lease_drops() {
        let store = Store::start(
            StoreConfig {
                byte_limit_per_shard: NonZeroU64::new(6).unwrap(),
                ..StoreConfig::default()
            },
            NonZeroUsize::MIN,
        )
        .unwrap();
        let key = Bytes::from_static(b"k");
        let value = Bytes::from_static(b"hello");

        store.set(key.clone(), value.clone()).await.unwrap();
        let lease = store.get(key.clone()).await.unwrap().unwrap();
        assert!(store.del(key.clone()).await.unwrap());

        let snapshot = store.stats().await.unwrap()[0];
        assert_eq!(snapshot.byte_limit, 6);
        assert_eq!(snapshot.resident_entries, 0);
        assert_eq!(snapshot.charged_bytes, 5);

        assert!(matches!(
            store.set(key.clone(), value.clone()).await,
            Err(StoreError::MemoryLimitReached)
        ));
        assert_eq!(lease.as_ref(), b"hello");

        drop(lease);

        assert_eq!(store.stats().await.unwrap()[0].charged_bytes, 0);
        store.set(key, value).await.unwrap();
    }
}
