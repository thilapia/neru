use crate::ReadLease;
use bytes::Bytes;
use crossfire::{Tx, spsc};

/// Commands that can be executed against a shard.
pub(crate) enum ShardCommand {
    Set {
        key: Bytes,
        value: Bytes,
        reply: Tx<spsc::Array<()>>,
    },
    Get {
        key: Bytes,
        reply: Tx<spsc::Array<Option<ReadLease>>>,
    },
    Del {
        key: Bytes,
        reply: Tx<spsc::Array<bool>>,
    },
}
