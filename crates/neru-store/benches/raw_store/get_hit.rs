use super::common::{NO_EXPIRATION, VALUE_SIZES, bench_datasets, measure_gets, populated_store};
use criterion::Criterion;

pub fn bench(criterion: &mut Criterion) {
    bench_datasets(criterion, "get_hit", VALUE_SIZES, |b, keys, value| {
        let store = populated_store(keys, value, NO_EXPIRATION);
        assert!(keys.iter().all(|key| store.get(key).is_some()));
        measure_gets(b, &store, keys);
    });
}
