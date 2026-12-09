use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("the shard inbox is closed")]
    InboxClosed,

    #[error("the shard stopped before delivering a reply")]
    ReplyLost,
}
