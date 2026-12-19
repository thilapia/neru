//! A record is uniquely identified by the combination of a collection identifier and an arbitrary
//! sequence of bytes.

mod key;
mod meta;
mod revision;

pub use key::KeyRef;
pub use meta::Meta;
pub use revision::Revision;
