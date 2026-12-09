use thiserror::Error;

/// An error returned when submitting or executing a store command.
#[derive(Debug, Error)]
pub enum StoreError {
    #[error("the shard inbox is closed")]
    InboxClosed,

    #[error("the shard stopped before delivering a reply")]
    ReplyLost,

    #[error("the TTL must be positive and its deadline must be representable")]
    InvalidTtl,

    #[error("the shard byte limit was reached")]
    MemoryLimitReached,

    #[error("the request is larger than the shard inbox byte limit")]
    RequestTooLarge,

    #[error("an argument range is outside the request frame")]
    InvalidArgumentRange,
}
