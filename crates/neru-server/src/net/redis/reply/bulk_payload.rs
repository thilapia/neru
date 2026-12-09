use bytes::Bytes;
use neru_store::ReadLease;

/// Owns the backing for a bulk reply until its bytes are sent.
pub(in crate::net::redis) enum BulkPayload {
    /// View into a PING request frame.
    Echo(Bytes),

    /// Leased value returned by a shard.
    Value(ReadLease),
}

impl AsRef<[u8]> for BulkPayload {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Echo(bytes) => bytes.as_ref(),
            Self::Value(lease) => lease.as_ref(),
        }
    }
}
