use bytes::Bytes;
use neru_store::Store;
use redis_protocol::resp2::types::{
    BytesFrame,
    BytesFrame::{BulkString, Error, Null},
};
use std::sync::Arc;

pub(super) fn execute(store: &Store, args: &[BytesFrame]) -> BytesFrame {
    let [BulkString(key)] = args else {
        return Error("ERR wrong number or type of arguments for 'get' command".into());
    };

    store.get(key).map_or(Null, |entry| {
        BulkString(Bytes::from_owner(Arc::clone(entry.value())))
    })
}
