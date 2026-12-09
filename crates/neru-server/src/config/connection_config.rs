use serde::Deserialize;
use std::num::NonZeroUsize;

/// Bounds for reading requests and buffering replies on a connection.
#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ConnectionConfig {
    /// Maximum wire size of one RESP2 request frame.
    pub(crate) max_frame_bytes: NonZeroUsize,

    /// Maximum number of replies accumulated before a flush.
    pub(crate) replies_per_batch: NonZeroUsize,

    /// Stops dispatch after this many reply bytes accumulate, allowing one large reply.
    pub(crate) pending_reply_bytes: NonZeroUsize,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            max_frame_bytes: NonZeroUsize::new(512 * 1024 * 1024).unwrap(),
            replies_per_batch: NonZeroUsize::new(64).unwrap(),
            pending_reply_bytes: NonZeroUsize::new(256 * 1024).unwrap(),
        }
    }
}
