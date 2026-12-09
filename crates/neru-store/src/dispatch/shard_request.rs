use super::request_permit::RequestPermit;
use crate::shard::ShardCommand;

/// A command and the optional byte reservation that travels with it.
pub(crate) struct ShardRequest {
    /// Command to execute on the shard owner.
    pub(crate) command: ShardCommand,

    /// Capacity released when the command is processed or discarded.
    _permit: Option<RequestPermit>,
}

impl ShardRequest {
    /// Creates a request with its admission permit, if a byte limit is enabled.
    pub(crate) fn new(command: ShardCommand, permit: Option<RequestPermit>) -> Self {
        Self {
            command,
            _permit: permit,
        }
    }
}

#[cfg(test)]
impl From<ShardCommand> for ShardRequest {
    fn from(command: ShardCommand) -> Self {
        Self::new(command, None)
    }
}
