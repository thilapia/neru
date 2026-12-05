use std::sync::Arc;

#[derive(Clone)]
pub struct Entry {
    value: Arc<[u8]>,
    ttl: u64,
}

impl Entry {
    pub fn new(value: impl Into<Arc<[u8]>>, ttl: u64) -> Self {
        Self {
            value: value.into(),
            ttl,
        }
    }

    pub fn value(&self) -> &Arc<[u8]> {
        &self.value
    }

    pub fn ttl(&self) -> u64 {
        self.ttl
    }
}
