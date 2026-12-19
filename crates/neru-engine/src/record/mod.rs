//! A record is uniquely identified by the combination of a collection identifier and an arbitrary
//! sequence of bytes.

mod key;
mod revision;

pub use key::KeyRef;
pub use revision::Revision;
