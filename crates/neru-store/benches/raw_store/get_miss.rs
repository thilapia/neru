use super::common::{
    NO_EXPIRATION, SMALL_VALUE_SIZES, bench_datasets, keys, measure_gets, populated_store,
};
use criterion::Criterion;

pub fn bench(criterion: &mut Criterion) {
    bench_datasets(
        criterion,
        "get_miss",
        SMALL_VALUE_SIZES,
        |b, present_keys, value| {
            let store = populated_store(present_keys, value, NO_EXPIRATION);
            let missing_keys = keys(present_keys.len(), present_keys.len());
            assert!(missing_keys.iter().all(|key| store.get(key).is_none()));
            measure_gets(b, &store, &missing_keys);
        },
    );
}
