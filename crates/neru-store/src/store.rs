use crate::shard::Shard;
use std::sync::Arc;

pub struct Store {
    shards: Arc<[Shard]>,
}
