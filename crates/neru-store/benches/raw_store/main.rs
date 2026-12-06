use criterion::{criterion_group, criterion_main};

mod common;
mod get_expired;
mod get_hit;
mod get_miss;
mod mixed_read_write;
mod set_insert;
mod set_overwrite;

criterion_group!(
    benches,
    get_hit::bench,
    get_miss::bench,
    get_expired::bench,
    set_insert::bench,
    set_overwrite::bench,
    mixed_read_write::bench,
);
criterion_main!(benches);
