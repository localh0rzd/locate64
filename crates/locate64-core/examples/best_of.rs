//! Best-of-N search timings: `count_with` and the ranked top 100 of each Query,
//! the fastest of N runs, which is far less sensitive to a loaded machine than
//! the mean that criterion reports.
//!
//! ```text
//! cargo run --release -p locate64-core --example best_of
//! LOCATE64_BENCH_TRANSFORM=1 LOCATE64_BENCH_REPS=10 \
//!     cargo run --release -p locate64-core --example best_of -- 'size:>10M report;type:file'
//! ```
//!
//! Environment: `LOCATE64_BENCH_ENTRIES` (default 10,000,000),
//! `LOCATE64_BENCH_REPS` (default 10), `LOCATE64_BENCH_TRANSFORM=1`. The
//! argument is a `;`-separated Query list; without it the shared bench list is
//! used. Set `RAYON_NUM_THREADS=1` for single-thread numbers.
#[path = "../benches/synthetic/mod.rs"]
mod synthetic;

use locate64_core::{Index, Query, SearchContext, SearchOptions};
use std::time::Instant;

fn main() {
    let env = |name: &str| std::env::var(name).ok();
    let entries: usize = env("LOCATE64_BENCH_ENTRIES").map_or(10_000_000, |v| v.parse().unwrap());
    let reps: usize = env("LOCATE64_BENCH_REPS").map_or(10, |v| v.parse().unwrap());
    let bytes = if env("LOCATE64_BENCH_TRANSFORM").is_some_and(|v| v == "1") {
        synthetic::synthetic_bytes_with_transform(entries)
    } else {
        synthetic::synthetic_bytes(entries)
    };
    let index = Index::load(bytes).expect("index loads");
    let ctx = SearchContext { now: 1_700_000_000 };
    let top = SearchOptions::new().limit(100);
    let queries: Vec<String> = match std::env::args().nth(1) {
        Some(list) => list.split(';').map(str::to_string).collect(),
        None => synthetic::QUERIES
            .iter()
            .map(|(_, q)| q.to_string())
            .collect(),
    };
    for text in queries {
        let query = Query::parse(&text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
        let (mut count_ms, mut top_ms, mut hits) = (f64::MAX, f64::MAX, 0);
        for _ in 0..reps {
            let started = Instant::now();
            hits = index.count_with(&query, &ctx);
            count_ms = count_ms.min(started.elapsed().as_secs_f64() * 1000.0);
            let started = Instant::now();
            std::hint::black_box(index.search_with_options(&query, &ctx, &top));
            top_ms = top_ms.min(started.elapsed().as_secs_f64() * 1000.0);
        }
        println!("count {count_ms:8.2} ms  top100 {top_ms:8.2} ms  {hits:9} Hits  {text}");
    }
}
