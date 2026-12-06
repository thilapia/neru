use bytes::Bytes;
use neru_store::{Entry, Store, StoreError};
use redis_protocol::resp2::types::{
    BytesFrame,
    BytesFrame::{BulkString, Error, SimpleString},
};

pub(super) fn execute(store: &Store, args: &[BytesFrame]) -> BytesFrame {
    let [BulkString(key), BulkString(value)] = args else {
        return Error("ERR expected SET key value".into());
    };

    set_value(store, key, value, 0)
}

pub(super) fn set_value(store: &Store, key: &[u8], value: &[u8], expires_at: u64) -> BytesFrame {
    let Ok(key) = std::str::from_utf8(key) else {
        return Error("ERR key must be valid UTF-8".into());
    };

    match store.set(key, Entry::new(value, expires_at)) {
        Ok(()) => SimpleString(Bytes::from_static(b"OK")),
        Err(StoreError::MemoryLimitReached) => {
            Error("OOM command not allowed when used memory > 'maxmemory'.".into())
        }
    }
}
