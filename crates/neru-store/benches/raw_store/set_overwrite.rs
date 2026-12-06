use super::common::{NO_EXPIRATION, VALUE_SIZES, bench_datasets, populated_store, set_values};
use criterion::Criterion;
use std::hint::black_box;

pub fn bench(criterion: &mut Criterion) {
    bench_datasets(criterion, "set_overwrite", VALUE_SIZES, |b, keys, value| {
        let store = populated_store(keys, value, NO_EXPIRATION);
        b.iter(|| set_values(&store, black_box(keys), black_box(value), NO_EXPIRATION));
    });
}
