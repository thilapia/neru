mod del;
mod get;
mod ping;
mod set;
mod setex;

use neru_store::Store;
use redis_protocol::resp2::types::{
    BytesFrame,
    BytesFrame::{Array, BulkString, Error},
};

pub(super) fn execute(store: &Store, frame: BytesFrame) -> BytesFrame {
    let Array(parts) = frame else {
        return Error("ERR expected an array of bulk strings".into());
    };

    let [BulkString(command), args @ ..] = parts.as_slice() else {
        return Error("ERR expected a command name".into());
    };

    match command.as_ref() {
        name if name.eq_ignore_ascii_case(b"PING") => ping::execute(args),
        name if name.eq_ignore_ascii_case(b"GET") => get::execute(store, args),
        name if name.eq_ignore_ascii_case(b"SET") => set::execute(store, args),
        name if name.eq_ignore_ascii_case(b"SETEX") => setex::execute(store, args),
        name if name.eq_ignore_ascii_case(b"DEL") => del::execute(store, args),
        _ => Error("ERR unknown command".into()),
    }
}
