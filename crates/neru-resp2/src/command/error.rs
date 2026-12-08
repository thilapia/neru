use thiserror::Error;

/// Errors reserved for command decoding.
#[derive(Debug, Error)]
pub enum CommandError {
    #[error("expected an array of bulk strings")]
    ExpectedArray,

    #[error("expected a command name")]
    ExpectedCommandName,

    #[error("unknown command")]
    UnknownCommand,

    #[error("wrong number or type of arguments")]
    InvalidArguments,

    #[error("syntax error")]
    Syntax,
}
