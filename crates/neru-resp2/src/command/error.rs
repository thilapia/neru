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

    /// A command received the wrong number or type of arguments.
    #[error("wrong number or type of arguments for '{0}' command")]
    InvalidArguments(
        /// The command name in lowercase.
        &'static str,
    ),

    #[error("syntax error")]
    Syntax,
}
