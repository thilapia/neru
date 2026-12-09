use crate::storage::Ttl;
use crate::store::SetInput;
use crate::{ExpireCondition, ReadLease, SetOptions, SetOutcome, ShardStats, StoreError};
use bytes::Bytes;
use crossfire::{Tx, spsc};
use std::time::Duration;

/// Commands that can be executed against a shard.
pub(crate) enum ShardCommand {
    /// Evaluates SET options and writes the value if the condition allows it.
    Set {
        /// Incoming key and value to borrow on the shard.
        input: SetInput,

        /// Condition, expiration, and previous-value options for the write.
        options: SetOptions,

        /// Returns the write outcome or its rejection error.
        reply: Tx<spsc::Array<Result<SetOutcome, StoreError>>>,
    },

    /// Acquires a lease on the current live value.
    Get {
        /// Binary key to look up.
        key: Bytes,

        /// Returns the lease, or `None` if the key is missing or expired.
        reply: Tx<spsc::Array<Option<ReadLease>>>,
    },

    /// Removes a key and its expiration record.
    Del {
        /// Binary key to remove.
        key: Bytes,

        /// Reports whether the removed entry was live.
        reply: Tx<spsc::Array<bool>>,
    },
    /// Queries the expiration status of a key.
    Ttl {
        /// Binary key whose deadline to inspect.
        key: Bytes,

        /// Returns the status at the time the shard handles the command.
        reply: Tx<spsc::Array<Ttl>>,
    },

    /// Changes the deadline of a live entry.
    Expire {
        /// Binary key whose deadline to change.
        key: Bytes,

        /// New lifetime from command execution. Zero requests immediate deletion.
        ttl: Duration,

        /// Condition to evaluate against the current live entry.
        condition: ExpireCondition,

        /// Reports whether a live key was changed, or returns a deadline error.
        reply: Tx<spsc::Array<Result<bool, StoreError>>>,
    },

    /// Collects the shard's current accounting snapshot.
    Stats {
        /// Returns the snapshot after applying pending byte credits.
        reply: Tx<spsc::Array<ShardStats>>,
    },
}

impl ShardCommand {
    /// Returns the logical bytes held by the command's input buffers.
    pub(crate) fn payload_bytes(&self) -> u64 {
        match self {
            Self::Set { input, .. } => input.payload_bytes(),
            Self::Get { key, .. }
            | Self::Del { key, .. }
            | Self::Ttl { key, .. }
            | Self::Expire { key, .. } => key.len() as u64,
            Self::Stats { .. } => 0,
        }
    }
}
