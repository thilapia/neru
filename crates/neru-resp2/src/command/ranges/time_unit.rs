/// Unit used by a wire expiration argument or TTL reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeUnit {
    /// Whole seconds.
    Seconds,

    /// Milliseconds.
    Milliseconds,
}
