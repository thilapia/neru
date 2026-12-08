use crate::ParseError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CodecError {
    #[error(transparent)]
    Parse(#[from] ParseError),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("RESP frame exceed the configured size limit")]
    FrameTooLarge,

    #[error("RESP line contains CR or LF")]
    InvalidLine,
}
