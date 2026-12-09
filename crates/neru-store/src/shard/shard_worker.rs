use super::ShardCommand;
use crate::StoreError;
use crate::shard::shard_core::ShardCore;
use crossfire::{Rx, mpsc};
use std::time::Instant;

pub(crate) fn run_shard(inbox: Rx<mpsc::Array<ShardCommand>>) {
    let mut shard = ShardCore::new();
    let clock = Instant::now();

    while let Ok(command) = inbox.recv() {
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

                let result = expires_at.map(|expires_at| shard.set(key, value, expires_at));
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
        let worker = thread::spawn(move || run_shard(inbox));

        let value = Bytes::from(vec![0, 255, 42]);
        let original_ptr = value.as_ptr();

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
        assert_eq!(lease.as_ref().as_ptr(), original_ptr);
    }
}
