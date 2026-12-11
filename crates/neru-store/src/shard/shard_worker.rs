use super::ShardCommand;
use crate::dispatch::ShardRequest;
use crate::shard::shard_core::ShardCore;
use crate::store::SetInput;
use crate::{SetOutcome, StoreConfig, StoreError};
use crossfire::{RecvTimeoutError, Rx, mpsc};
use std::io;
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime};

pub(crate) struct ShardWorker {
    pub(crate) core: Arc<RwLock<ShardCore>>,
    pub(crate) thread: JoinHandle<()>,
}

/// Prepares a shard and starts its dedicated worker thread.
pub(crate) fn spawn_shard(
    index: usize,
    inbox: Rx<mpsc::Array<ShardRequest>>,
    config: StoreConfig,
    clock: Instant,
) -> io::Result<ShardWorker> {
    let mut shard = ShardCore::with_config(config);
    shard
        .try_reserve_entries(config.initial_entries_per_shard)
        .map_err(io::Error::other)?;
    let core = Arc::new(RwLock::new(shard));
    let worker_core = Arc::clone(&core);
    let thread = thread::Builder::new()
        .name(format!("neru-shard-{index}"))
        .spawn(move || run_shard_loop(inbox, worker_core, clock))?;
    Ok(ShardWorker { core, thread })
}

/// Handles queued commands and bounded expiration passes.
pub(super) fn run_shard_loop(
    inbox: Rx<mpsc::Array<ShardRequest>>,
    core: Arc<RwLock<ShardCore>>,
    clock: Instant,
) {
    loop {
        let wait = {
            let mut shard = core.write().unwrap();
            let now = clock.elapsed();
            if shard
                .next_deadline()
                .is_some_and(|deadline| deadline <= now)
            {
                shard.purge_due(now);
            }
            shard.next_deadline().map(|deadline| {
                deadline
                    .saturating_sub(clock.elapsed())
                    .min(shard.maintenance_interval)
            })
        };
        let received = match wait {
            Some(wait) => inbox.recv_timeout(wait),
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };

        let request = match received {
            Ok(request) => request,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        let mut shard = core.write().unwrap();
        match request.command {
            ShardCommand::Set {
                input,
                options,
                reply,
            } => {
                let result = match input {
                    SetInput::Prepared { key, mut value } => {
                        debug_assert_eq!(options, Default::default());
                        shard
                            .set_prepared(&key, &mut value, Some(clock.elapsed()))
                            .map(|()| SetOutcome {
                                applied: true,
                                previous: None,
                            })
                    }
                    input => shard.set_with_options(
                        input.key(),
                        input.value(),
                        options,
                        clock.elapsed(),
                        SystemTime::now,
                    ),
                };
                drop(shard);
                let _ = reply.try_send(result);
            }
            ShardCommand::Get { key, reply } => {
                let result = shard.get(key.as_ref(), clock.elapsed());
                drop(shard);
                let _ = reply.try_send(result);
            }
            ShardCommand::Del { key, reply } => {
                let result = shard.del(key.as_ref(), clock.elapsed());
                drop(shard);
                let _ = reply.try_send(result);
            }
            ShardCommand::Ttl { key, reply } => {
                let result = shard.ttl(key.as_ref(), clock.elapsed());
                drop(shard);
                let _ = reply.try_send(result);
            }
            ShardCommand::Expire {
                key,
                ttl,
                condition,
                reply,
            } => {
                let now = clock.elapsed();
                let result = now
                    .checked_add(ttl)
                    .ok_or(StoreError::InvalidTtl)
                    .map(|deadline| shard.expire_at(key.as_ref(), now, deadline, condition));

                drop(shard);
                let _ = reply.try_send(result);
            }
            ShardCommand::Stats { reply } => {
                let result = shard.stats();
                drop(shard);
                let _ = reply.try_send(result);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SetOptions;
    use bytes::Bytes;
    use crossfire::spsc;
    use std::time::Duration;

    #[test]
    fn worker_returns_a_lease_that_outlives_the_thread() {
        let timeout = Duration::from_secs(2);
        let (sender, inbox) = mpsc::bounded_async_blocking(8);
        let sender = sender.into_blocking();
        let worker = spawn_shard(0, inbox, StoreConfig::default(), Instant::now()).unwrap();

        let value = Bytes::from(vec![0, 255, 42]);

        let (applied, completion) = spsc::bounded_blocking_async(1);
        assert!(
            sender
                .send_timeout(
                    ShardCommand::Set {
                        input: SetInput::Parts {
                            key: Bytes::from_static(b"k"),
                            value,
                        },
                        options: SetOptions::default(),
                        reply: applied,
                    }
                    .into(),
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
                    }
                    .into(),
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
        worker.thread.join().unwrap();

        assert_eq!(lease.as_ref(), &[0, 255, 42]);
    }
}
