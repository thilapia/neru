//! An in-memory key-value store with dedicated shard threads and async commands.
//!
//! Each shard enforces its own backing-byte limit. Read leases can keep immutable
//! values alive after their keys are replaced, deleted, or expired.

mod config;
mod dispatch;
mod shard;
mod storage;
mod store;

pub use config::{EvictionPolicy, StoreConfig};
pub use storage::{Entry, ReadLease, Ttl};
pub use store::{
    ExpireCondition, SetCondition, SetExpiry, SetOptions, SetOutcome, ShardStats, Store, StoreError,
};
