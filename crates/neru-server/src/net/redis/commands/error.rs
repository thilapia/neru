use super::Reply;
use neru_resp2::{CommandError, CommandValidationError};
use neru_store::StoreError;

/// Maps a rejected command to a reply while keeping the connection usable.
pub(super) fn validation(error: CommandValidationError) -> Reply {
    match error {
        CommandValidationError::Command(CommandError::InvalidArguments("set")) => {
            Reply::Error("ERR expected SET key value".into())
        }
        CommandValidationError::Command(CommandError::ExpectedArray) => {
            Reply::Error("ERR expected an array of bulk strings".into())
        }
        CommandValidationError::Command(CommandError::ExpectedCommandName) => {
            Reply::Error("ERR expected a command name".into())
        }
        CommandValidationError::Command(CommandError::UnknownCommand) => {
            Reply::Error("ERR unknown command".into())
        }
        CommandValidationError::Command(CommandError::Syntax) => {
            Reply::Error("ERR syntax error".into())
        }
        CommandValidationError::InvalidInteger => {
            Reply::Error("ERR value is not an integer or out of range".into())
        }
        other => Reply::Error(format!("ERR {other}").into()),
    }
}

/// Maps a store rejection or failed dispatch to a RESP2 error line.
pub(super) fn store(error: StoreError, command: &'static str) -> Reply {
    match error {
        StoreError::InvalidTtl => validation(CommandValidationError::InvalidExpiration(command)),
        StoreError::MemoryLimitReached => {
            Reply::Error("OOM command not allowed when used memory > 'maxmemory'.".into())
        }
        StoreError::RequestTooLarge => Reply::Error("ERR request exceeds shard queue limit".into()),
        StoreError::InboxClosed | StoreError::ReplyLost => {
            Reply::Error("ERR store shard is unavailable".into())
        }
        StoreError::InvalidArgumentRange => Reply::Error("ERR invalid argument range".into()),
    }
}
