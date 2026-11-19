//! Search over a large synthetic Index (ADR-0003 target: < 100 ms natively at
//! 10M Entries). Not a pass/fail test; `cargo test` does not run it.
//!
//! `LOCATE64_BENCH_ENTRIES` sets the Entry count (default 10_000_000; 5_000
//! when run by `cargo test --all-targets`, as a smoke test).
//! `cargo bench -p locate64-core --bench search`
//! `LOCATE64_BENCH_TRANSFORM=1` builds a Transform Index and adds Folded-name Queries.

mod synthetic;
use criterion::{Criterion, criterion_group, criterion_main};
use locate64_core::{Direction, Index, Order, Query, SearchContext, SearchOptions, SortKey};
use std::hint::black_box;
use std::time::{Duration, Instant};

/// `LOCATE64_BENCH_TRANSFORM=1` benches a Transform (accent-folded) Index, so Folded-name
/// matching is timed too. Run it as a separate pass: both Indexes at once need a lot of memory.
fn with_transform() -> bool {
    std::env::var("LOCATE64_BENCH_TRANSFORM").is_ok_and(|v| v == "1")
}

fn synthetic_index(entries: usize) -> Index {
    let bytes = if with_transform() {
        synthetic::synthetic_bytes_with_transform(entries)
    } else {
        synthetic::synthetic_bytes(entries)
    };
    Index::load(bytes).expect("index loads")
}

/// `cargo bench` passes `--bench`; `cargo test --all-targets` does not, and
/// then only a smoke run on a tiny Index is wanted.
fn running_as_bench() -> bool {
    std::env::args().any(|a| a == "--bench")
}

fn search_benches(c: &mut Criterion) {
    let entries: usize = std::env::var("LOCATE64_BENCH_ENTRIES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if running_as_bench() {
            10_000_000
        } else {
            5_000
        });
    let started = Instant::now();
    let index = synthetic_index(entries);
    eprintln!(
        "built and loaded {} Entries in {:.1?}",
        index.len(),
        started.elapsed()
    );
    let ctx = SearchContext { now: 1_700_000_000 };

    let top = SearchOptions::new().limit(100);
    let by_size = SearchOptions::new()
        .order(Order::By(SortKey::Size, Direction::Descending))
        .limit(100);

    let mut group = c.benchmark_group(if with_transform() {
        "search_transform"
    } else {
        "search"
    });
    group.sample_size(10);
    group.measurement_time(Duration::from_secs(10));
    let extra: &[(&str, &str)] = if with_transform() {
        synthetic::TRANSFORM_QUERIES
    } else {
        &[]
    };
    for (name, text) in synthetic::QUERIES.iter().chain(extra) {
        let query = Query::parse(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
        group.bench_function(format!("{name}/count"), |b| {
            b.iter(|| black_box(index.count_with(&query, &ctx)))
        });
        group.bench_function(format!("{name}/top100_ranked"), |b| {
            b.iter(|| black_box(index.search_with_options(&query, &ctx, &top)))
        });
    }
    let query = Query::parse("report").unwrap();
    group.bench_function("substring/top100_by_size", |b| {
        b.iter(|| black_box(index.search_with_options(&query, &ctx, &by_size)))
    });
    group.finish();
}

criterion_group!(benches, search_benches);
criterion_main!(benches);
