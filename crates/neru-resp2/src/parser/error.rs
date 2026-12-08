use thiserror::Error;

#[derive(Debug, Error)]
pub enum ParseError {
    #[error("the protocol line has an incorrect line terminator")]
    InvalidTerminator,

    #[error("invalid operation type: {0}")]
    InvalidType(u8),

    #[error("the received integer is invalid")]
    InvalidInteger,

    #[error("the received length is invalid")]
    InvalidLength,
}
