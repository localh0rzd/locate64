//! The Folder size pass over a large synthetic Index (design.md §8 target:
//! 20-50 ms natively at 10M Entries). Not a pass/fail test; `cargo test` does
//! not run it. The pass runs on every load that misses the native cache and on
//! every load under wasm, so it is timed alone here: `Index::load` once, then
//! the pass re-run over its columns.
//!
//! `LOCATE64_BENCH_ENTRIES` sets the Entry count (default 10_000_000; 5_000
//! when run by `cargo test --all-targets`, as a smoke test).
//! `cargo bench -p locate64-core --bench folder_size`
//! The wasm counterpart is `examples/wasm_bench.rs` (`run`, the first line after the load).

mod synthetic;
use criterion::{Criterion, criterion_group, criterion_main};
use locate64_core::Index;
use std::hint::black_box;
use std::time::{Duration, Instant};

fn running_as_bench() -> bool {
    std::env::args().any(|a| a == "--bench")
}

fn folder_size_benches(c: &mut Criterion) {
    let entries: usize = std::env::var("LOCATE64_BENCH_ENTRIES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if running_as_bench() {
            10_000_000
        } else {
            5_000
        });
    let started = Instant::now();
    let index = Index::load(synthetic::synthetic_bytes(entries)).expect("index loads");
    eprintln!(
        "built and loaded {} Entries in {:.1?}",
        index.len(),
        started.elapsed()
    );
    let mut group = c.benchmark_group("folder_size");
    group.sample_size(20);
    group.measurement_time(Duration::from_secs(10));
    group.bench_function("pass", |b| {
        b.iter_with_large_drop(|| black_box(index.folder_size_pass_for_bench().expect("pass runs")))
    });
    group.finish();
}

criterion_group!(benches, folder_size_benches);
criterion_main!(benches);
