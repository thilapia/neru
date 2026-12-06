use bytes::Bytes;
use redis_protocol::resp2::types::{
    BytesFrame,
    BytesFrame::{BulkString, Error, SimpleString},
};

pub(super) fn execute(args: &[BytesFrame]) -> BytesFrame {
    match args {
        [] => SimpleString(Bytes::from_static(b"PONG")),
        [BulkString(message)] => BulkString(message.clone()),
        _ => Error("ERR wrong number or type of arguments for 'ping' command".into()),
    }
}
