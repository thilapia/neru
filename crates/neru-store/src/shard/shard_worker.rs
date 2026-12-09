use super::ShardCommand;
use crate::StoreError;
use crate::shard::shard_core::ShardCore;
use crossfire::{RecvTimeoutError, Rx, mpsc};
use std::num::NonZeroU64;
use std::time::{Duration, Instant};

/// Maximum number of due entries removed before checking the inbox again.
const EXPIRATION_BATCH_LIMIT: usize = 64;

/// Caps each timed inbox wait while a deadline is scheduled.
const MAX_DEADLINE_WAIT: Duration = Duration::from_secs(60);

/// Creates a shard and runs it on the calling worker thread until the inbox closes.
pub(crate) fn run_shard(inbox: Rx<mpsc::Array<ShardCommand>>, byte_limit: NonZeroU64) {
    run_shard_loop(inbox, ShardCore::new(byte_limit));
}

/// Handles queued commands and bounded expiration passes on the owning thread.
pub(super) fn run_shard_loop(inbox: Rx<mpsc::Array<ShardCommand>>, mut shard: ShardCore) {
    let clock = Instant::now();

    loop {
        let now = clock.elapsed();
        if shard
            .next_deadline()
            .is_some_and(|deadline| deadline <= now)
        {
            shard.purge_expired(now, EXPIRATION_BATCH_LIMIT);
        }

        let received = match shard.next_deadline() {
            Some(deadline) => {
                let wait = deadline
                    .saturating_sub(clock.elapsed())
                    .min(MAX_DEADLINE_WAIT);
                inbox.recv_timeout(wait)
            }
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };

        let command = match received {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        match command {
            ShardCommand::Set {
                key,
                value,
                ttl,
                reply,
            } => {
                let expires_at = match ttl {
                    None => Ok(None),
                    Some(ttl) if ttl.is_zero() => Err(StoreError::InvalidTtl),
                    Some(ttl) => clock
                        .elapsed()
                        .checked_add(ttl)
                        .map(Some)
                        .ok_or(StoreError::InvalidTtl),
                };

                let result = expires_at.and_then(|expires_at| shard.set(key, value, expires_at));
                let _ = reply.try_send(result);
            }
            ShardCommand::Get { key, reply } => {
                let result = shard.get(key.as_ref(), clock.elapsed());
                let _ = reply.try_send(result);
            }
            ShardCommand::Del { key, reply } => {
                let result = shard.del(key.as_ref(), clock.elapsed());
                let _ = reply.try_send(result);
            }
            ShardCommand::Ttl { key, reply } => {
                let result = shard.ttl(key.as_ref(), clock.elapsed());
                let _ = reply.try_send(result);
            }
            ShardCommand::Expire { key, ttl, reply } => {
                let now = clock.elapsed();
                let result = if ttl.is_zero() {
                    Ok(shard.del(key.as_ref(), now))
                } else {
                    now.checked_add(ttl)
                        .ok_or(StoreError::InvalidTtl)
                        .map(|deadline| shard.expire_at(key.as_ref(), now, deadline))
                };

                let _ = reply.try_send(result);
            }
            ShardCommand::Stats { reply } => {
                let _ = reply.try_send(shard.stats());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use crossfire::spsc;
    use std::{thread, time::Duration};

    #[test]
    fn worker_returns_a_lease_that_outlives_the_thread() {
        let timeout = Duration::from_secs(2);
        let (sender, inbox) = mpsc::bounded_async_blocking(8);
        let sender = sender.into_blocking();
        let worker = thread::spawn(move || run_shard(inbox, NonZeroU64::MAX));

        let value = Bytes::from(vec![0, 255, 42]);

        let (applied, completion) = spsc::bounded_blocking_async(1);
        assert!(
            sender
                .send_timeout(
                    ShardCommand::Set {
                        key: Bytes::from_static(b"k"),
                        value,
                        ttl: None,
                        reply: applied,
                    },
                    timeout,
                )
                .is_ok()
        );

        completion
            .into_blocking()
            .recv_timeout(timeout)
            .expect("shard should acknowledge SET")
            .expect("shard should apply SET");

        let (reply, response) = spsc::bounded_blocking_async(1);
        assert!(
            sender
                .send_timeout(
                    ShardCommand::Get {
                        key: Bytes::from_static(b"k"),
                        reply,
                    },
                    timeout,
                )
                .is_ok()
        );

        let lease = response
            .into_blocking()
            .recv_timeout(timeout)
            .unwrap()
            .unwrap();

        drop(sender);
        worker.join().unwrap();

        assert_eq!(lease.as_ref(), &[0, 255, 42]);
    }
}
