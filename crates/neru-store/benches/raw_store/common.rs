use criterion::{Bencher, BenchmarkId, Criterion, Throughput};
use neru_store::{Entry, Store};
use std::hint::black_box;
use std::num::{NonZeroU64, NonZeroUsize};
use std::sync::Arc;

const KEY_COUNTS: [usize; 2] = [1_000, 10_000];
pub const VALUE_SIZES: &[usize] = &[64, 1_024, 4_096];
pub const SMALL_VALUE_SIZES: &[usize] = &[VALUE_SIZES[0]];
pub const NO_EXPIRATION: u64 = 0;

pub type Key = [u8; 16];

pub fn bench_datasets(
    criterion: &mut Criterion,
    name: &str,
    value_sizes: &[usize],
    mut bench: impl FnMut(&mut Bencher<'_>, &[Key], &[u8]),
) {
    let mut group = criterion.benchmark_group(name);
    for key_count in KEY_COUNTS {
        group.throughput(Throughput::Elements(key_count as u64));
        for &value_size in value_sizes {
            let id = BenchmarkId::new(format!("{key_count}_keys"), format!("{value_size}B"));
            group.bench_function(id, |b| {
                let keys = keys(0, key_count);
                let value = vec![b'x'; value_size];
                bench(b, &keys, &value);
            });
        }
    }
}

pub fn keys(first_id: usize, count: usize) -> Vec<Key> {
    (0..count)
        .map(|index| {
            // 997 is coprime with both key counts, so each sweep visits every ID once.
            let id = first_id + (index * 997) % count;
            let mut key = *b"neru:key\0\0\0\0\0\0\0\0";
            key[8..].copy_from_slice(&(id as u64).to_be_bytes());
            key
        })
        .collect()
}

pub fn new_store() -> Arc<Store> {
    let shards = NonZeroUsize::new(16).unwrap();
    let byte_budget = NonZeroU64::new(64 * 1024 * 1024).unwrap();
    Store::new(shards, byte_budget)
}

pub fn populated_store(keys: &[Key], value: &[u8], expires_at: u64) -> Arc<Store> {
    let store = new_store();
    set_values(&store, keys, value, expires_at);
    store
}

pub fn set_value(store: &Store, key: &Key, value: &[u8], expires_at: u64) {
    store
        .set(key, Entry::new(value, expires_at))
        .expect("benchmark dataset fits the store's byte budget");
}

pub fn set_values(store: &Store, keys: &[Key], value: &[u8], expires_at: u64) {
    for key in keys {
        set_value(store, key, value, expires_at);
    }
}

pub fn measure_gets(bencher: &mut Bencher<'_>, store: &Store, keys: &[Key]) {
    bencher.iter(|| {
        for key in black_box(keys) {
            black_box(store.get(key));
        }
    });
}
