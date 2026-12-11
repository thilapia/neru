use std::hint::black_box;

use criterion::measurement::WallTime;
use criterion::{BenchmarkGroup, BenchmarkId, Criterion};

// Use the internal backends directly without exposing them in the library API.
#[allow(
    dead_code,
    unused_imports,
    reason = "only the library uses the dispatcher and runs the backend unit tests"
)]
#[path = "../../src/parser/backend/mod.rs"]
mod backend;

use backend::{Backend, CpuBackend};

pub(super) fn bench_backends(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("line_break");
    bench_backend::<CpuBackend>(&mut group, "cpu");

    #[cfg(all(feature = "neon", target_arch = "aarch64"))]
    bench_backend::<backend::NeonBackend>(&mut group, "neon");

    #[cfg(all(feature = "avx512", target_arch = "x86_64"))]
    bench_backend::<backend::Avx512Backend>(&mut group, "avx512");

    group.finish();
}

fn bench_backend<B: Backend>(group: &mut BenchmarkGroup<'_, WallTime>, name: &str) {
    let Some(backend) = B::detect() else {
        eprintln!("Skipping {name}: CPU features unavailable");
        return;
    };

    for (case, len, delimiter) in [
        ("short", 6, Some(4)),
        ("16_byte", 16, Some(14)),
        ("32_byte", 32, Some(30)),
        ("64_byte", 64, Some(62)),
        ("long", 1024, Some(1022)),
        ("early_match", 1024, Some(4)),
        ("no_match", 1024, None),
    ] {
        let mut input = vec![b'x'; len];
        if let Some(index) = delimiter {
            input[index..index + 2].copy_from_slice(b"\r\n");
        }

        group.bench_function(BenchmarkId::new(name, case), |bench| {
            bench.iter(|| backend.find_line_break(black_box(input.as_slice())));
        });
    }
}
