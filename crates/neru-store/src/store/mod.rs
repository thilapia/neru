mod error;

pub use error::StoreError;

use crate::dispatch::ShardRouter;
use crate::shard::{ShardCommand, run_shard};
use crate::storage::Ttl;
use crate::{ReadLease, StoreConfig};
use bytes::Bytes;
use crossfire::{MAsyncTx, Tx, mpsc, spsc};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use std::{io, thread};

pub struct Store {
    router: ShardRouter,
    inboxes: Vec<MAsyncTx<mpsc::Array<ShardCommand>>>,
    workers: Vec<JoinHandle<()>>,
}

impl Store {
    pub fn start(config: StoreConfig, queue_depth: NonZeroUsize) -> io::Result<Arc<Self>> {
        let shard_count = config.shard_count;
        let mut store = Self {
            router: ShardRouter::new(shard_count),
            inboxes: Vec::with_capacity(shard_count.get()),
            workers: Vec::with_capacity(shard_count.get()),
        };

        for index in 0..shard_count.get() {
            let (sender, receiver) = mpsc::bounded_async_blocking(queue_depth.get());
            let worker = thread::Builder::new()
                .name(format!("neru-shard-{index}"))
                .spawn(move || run_shard(receiver))?;

            store.inboxes.push(sender);
            store.workers.push(worker);
        }

        Ok(Arc::new(store))
    }

    /// Stores a value and waits for the shard to acknowledge the write.
    pub async fn set(&self, key: Bytes, value: Bytes) -> Result<(), StoreError> {
        self.submit_set(key, value, None).await
    }

    /// Stores a value with a expiration time (TTL) and waits for the shard to acknowledge the
    /// write.
    pub async fn set_with_ttl(
        &self,
        key: Bytes,
        value: Bytes,
        ttl: Duration,
    ) -> Result<(), StoreError> {
        self.submit_set(key, value, Some(ttl)).await
    }

    /// Returns a lease for the value if the key exists.
    pub async fn get(&self, key: Bytes) -> Result<Option<ReadLease>, StoreError> {
        let shard = self.router.shard_index(key.as_ref());
        self.submit(shard, |reply| ShardCommand::Get { key, reply })
            .await
    }

    /// Removes a key and returns whether it was present.
    pub async fn del(&self, key: Bytes) -> Result<bool, StoreError> {
        let shard = self.router.shard_index(key.as_ref());
        self.submit(shard, |reply| ShardCommand::Del { key, reply })
            .await
    }

    /// Returns the TTL status for a entry in the store.
    pub async fn ttl(&self, key: Bytes) -> Result<Ttl, StoreError> {
        let shard = self.router.shard_index(key.as_ref());
        self.submit(shard, |reply| ShardCommand::Ttl { key, reply })
            .await
    }

    /// Set the expiration deadline for an entry.
    pub async fn expire(&self, key: Bytes, ttl: Duration) -> Result<bool, StoreError> {
        let shard = self.router.shard_index(key.as_ref());
        self.submit(shard, |reply| ShardCommand::Expire { key, ttl, reply })
            .await?
    }

    async fn submit<T: Send + 'static>(
        &self,
        shard: usize,
        make_command: impl FnOnce(Tx<spsc::Array<T>>) -> ShardCommand,
    ) -> Result<T, StoreError> {
        let (reply, completion) = spsc::bounded_blocking_async(1);

        self.inboxes[shard]
            .send(make_command(reply))
            .await
            .map_err(|_| StoreError::InboxClosed)?;

        completion.recv().await.map_err(|_| StoreError::ReplyLost)
    }

    async fn submit_set(
        &self,
        key: Bytes,
        value: Bytes,
        ttl: Option<Duration>,
    ) -> Result<(), StoreError> {
        let shard = self.router.shard_index(key.as_ref());

        self.submit(shard, |reply| ShardCommand::Set {
            key,
            value,
            ttl,
            reply,
        })
        .await?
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
    async fn idle_shard_releases_expired_backing() {
        struct NotifyOnDrop(Option<tokio::sync::oneshot::Sender<()>>);

        impl AsRef<[u8]> for NotifyOnDrop {
            fn as_ref(&self) -> &[u8] {
                b"temporary"
            }
        }

        impl Drop for NotifyOnDrop {
            fn drop(&mut self) {
                if let Some(sender) = self.0.take() {
                    let _ = sender.send(());
                }
            }
        }

        let store = Store::start(StoreConfig::default(), NonZeroUsize::MIN).unwrap();
        let (released, notification) = tokio::sync::oneshot::channel();

        store
            .set_with_ttl(
                Bytes::from_static(b"session"),
                Bytes::from_owner(NotifyOnDrop(Some(released))),
                Duration::from_millis(20),
            )
            .await
            .unwrap();

        tokio::time::timeout(Duration::from_secs(2), notification)
            .await
            .expect("the idle worker should release the expired value")
            .expect("the backing owner should send the notification");
    }
}
