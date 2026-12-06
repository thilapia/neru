use super::common::{SMALL_VALUE_SIZES, bench_datasets, measure_gets, populated_store};
use criterion::Criterion;

pub fn bench(criterion: &mut Criterion) {
    bench_datasets(
        criterion,
        "get_expired",
        SMALL_VALUE_SIZES,
        |b, keys, value| {
            let expired_at_ms = 1;
            let store = populated_store(keys, value, expired_at_ms);
            assert!(keys.iter().all(|key| store.get(key).is_none()));
            measure_gets(b, &store, keys);
        },
    );
}
