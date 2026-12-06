use super::common::{NO_EXPIRATION, VALUE_SIZES, bench_datasets, populated_store, set_value};
use criterion::Criterion;
use std::hint::black_box;

const OPS_PER_WRITE: usize = 10;

pub fn bench(criterion: &mut Criterion) {
    bench_datasets(
        criterion,
        "mixed_read_write_90_10",
        VALUE_SIZES,
        |b, keys, value| {
            let store = populated_store(keys, value, NO_EXPIRATION);
            assert_eq!(keys.len() % OPS_PER_WRITE, 0);
            let mut write_slot = 0;

            b.iter(|| {
                let value = black_box(value);
                for chunk in black_box(keys).chunks_exact(OPS_PER_WRITE) {
                    for (index, key) in chunk.iter().enumerate() {
                        if index == write_slot {
                            set_value(&store, key, value, NO_EXPIRATION);
                        } else {
                            black_box(store.get(key));
                        }
                    }
                }
                // Rotate which keys get overwritten on each sweep.
                write_slot = (write_slot + 1) % OPS_PER_WRITE;
            });
        },
    );
}
