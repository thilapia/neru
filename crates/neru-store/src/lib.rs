//! Implementation of the adaptable KV Store.
//!
//! The implementation present in this crate is `sync` to allow the store to run in both standalone
//! and WASM targets.

mod entry;
mod error;
mod shard;
mod store;

pub use entry::Entry;
pub use error::StoreError;
pub use store::{Store, Ttl};
