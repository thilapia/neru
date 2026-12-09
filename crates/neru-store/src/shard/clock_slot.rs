use bytes::Bytes;

/// One resident key in the CLOCK ring.
pub(super) struct ClockSlot {
    /// Shared handle to the map's canonical key.
    pub(super) key: Bytes,

    /// Whether reads or overwrites have touched the key since the last visit.
    pub(super) referenced: bool,

    /// Whether the current planning pass already selected this slot.
    pub(super) selected: bool,
}
