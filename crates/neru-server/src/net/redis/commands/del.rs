use neru_store::Store;
use redis_protocol::resp2::types::{
    BytesFrame,
    BytesFrame::{BulkString, Error, Integer},
};

pub(super) fn execute(store: &Store, args: &[BytesFrame]) -> BytesFrame {
    if let [BulkString(key)] = args {
        return Integer(i64::from(store.del(key)));
    }

    if args.is_empty() || !args.iter().all(|arg| matches!(arg, BulkString(_))) {
        return Error("ERR wrong number or type of arguments for 'del' command".into());
    }

    let deleted = args
        .iter()
        .filter(|arg| matches!(arg, BulkString(key) if store.del(key)))
        .count();

    Integer(deleted as i64)
}
