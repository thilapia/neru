use crate::storage::Ttl;
use crate::{ReadLease, StoreError};
use bytes::Bytes;
use crossfire::{Tx, spsc};
use std::time::Duration;

/// Commands that can be executed against a shard.
pub(crate) enum ShardCommand {
    Set {
        key: Bytes,
        value: Bytes,
        ttl: Option<Duration>,
        reply: Tx<spsc::Array<Result<(), StoreError>>>,
    },
    Get {
        key: Bytes,
        reply: Tx<spsc::Array<Option<ReadLease>>>,
    },
    Del {
        key: Bytes,
        reply: Tx<spsc::Array<bool>>,
    },
    Ttl {
        key: Bytes,
        reply: Tx<spsc::Array<Ttl>>,
    },
    Expire {
        key: Bytes,
        ttl: Duration,
        reply: Tx<spsc::Array<Result<bool, StoreError>>>,
    },
}
