use super::common::{NO_EXPIRATION, VALUE_SIZES, bench_datasets, new_store, set_values};
use criterion::{BatchSize, Criterion};
use std::hint::black_box;

pub fn bench(criterion: &mut Criterion) {
    bench_datasets(criterion, "set_insert", VALUE_SIZES, |b, keys, value| {
        // Keep only one populated store in memory and drop it outside the timer.
        b.iter_batched_ref(
            new_store,
            |store| set_values(store, black_box(keys), black_box(value), NO_EXPIRATION),
            BatchSize::PerIteration,
        );
    });
}
