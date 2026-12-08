use criterion::{criterion_group, criterion_main};

#[path = "support/parser.rs"]
mod parser;

criterion_group!(benches, parser::bench_backends);
criterion_main!(benches);
