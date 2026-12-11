use super::clock_slot::ClockSlot;
use bytes::Bytes;
use std::collections::TryReserveError;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};

/// Dense second-chance ring indexed by the shard's resident entries.
pub(super) struct Clock {
    /// Slot storage. Removing a slot may move the final slot into its place.
    slots: Vec<ClockSlot>,

    /// Index to visit next.
    cursor: usize,

    /// Maximum number of slots examined in one admission attempt.
    scan_limit: usize,
}

impl Clock {
    /// Creates an empty CLOCK ring with bounded scan work.
    pub(super) fn new(scan_limit: NonZeroUsize) -> Self {
        Self {
            slots: Vec::new(),
            cursor: 0,
            scan_limit: scan_limit.get(),
        }
    }

    /// Preallocates room for the requested number of additional entries.
    pub(super) fn try_reserve(&mut self, additional: usize) -> Result<(), TryReserveError> {
        self.slots.try_reserve(additional)
    }

    /// Registers a new key and returns the slot stored in its map entry.
    pub(super) fn insert(&mut self, key: Bytes) -> usize {
        let index = self.slots.len();
        self.slots.push(ClockSlot {
            key,
            referenced: AtomicBool::new(false),
            selected: false,
        });

        index
    }

    /// Gives the entry a second chance at its next scan visit.
    pub(super) fn touch(&self, index: usize) {
        // Readers may touch the same slot concurrently. The eviction scan
        // takes the shard write lock before inspecting and clearing this bit.
        self.slots[index].referenced.store(true, Ordering::Relaxed);
    }

    /// Removes a slot and returns the key moved into its position, if any.
    pub(super) fn remove(&mut self, index: usize) -> Option<&[u8]> {
        self.slots.swap_remove(index);
        if self.cursor == self.slots.len() {
            self.cursor = if index < self.slots.len() { index } else { 0 };
        }

        self.slots.get(index).map(|slot| slot.key.as_ref())
    }

    /// Finds enough distinct reclaimable keys within at most two bounded sweeps.
    pub(super) fn plan(
        &mut self,
        mut needed: u64,
        mut reclaimable: impl FnMut(&[u8]) -> Option<u64>,
    ) -> Option<Vec<Bytes>> {
        if needed == 0 {
            return Some(Vec::new());
        }

        let len = self.slots.len();
        let mut selected = Vec::new();

        for _ in 0..self.scan_limit.min(len.saturating_mul(2)) {
            let index = self.cursor;
            self.cursor = (index + 1) % len;

            let slot = &mut self.slots[index];
            if slot.selected {
                continue;
            }

            let Some(bytes) = reclaimable(slot.key.as_ref()) else {
                continue;
            };

            if std::mem::take(slot.referenced.get_mut()) {
                continue;
            }

            slot.selected = true;
            selected.push(index);

            needed = needed.saturating_sub(bytes);
            if needed == 0 {
                break;
            }
        }

        if needed == 0 {
            Some(
                selected
                    .into_iter()
                    .map(|index| {
                        let slot = &mut self.slots[index];
                        slot.selected = false;
                        slot.key.clone()
                    })
                    .collect(),
            )
        } else {
            for index in selected {
                self.slots[index].selected = false;
            }
            None
        }
    }
}
