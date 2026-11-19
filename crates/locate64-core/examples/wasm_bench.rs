//! Single-threaded search timings and the Folder size pass, built for wasm32-wasip1 (see
//! `docs/benchmarks.md`). The Index is generated natively, then loaded from
//! bytes by the wasm build:
//!
//! ```text
//! cargo run --release -p locate64-core --example wasm_bench -- gen 10000000 /tmp/ten-million.l64
//! LOCATE64_WASM_PREOPEN=/tmp cargo run --release -p locate64-core --example wasm_bench \
//!     --target wasm32-wasip1 --no-default-features -- run /ten-million.l64
//! ```
//!
//! Without `native` the engine scans sequentially. Built natively it also
//! runs, but then uses all cores unless `RAYON_NUM_THREADS=1` is set.
#[path = "../benches/synthetic/mod.rs"]
mod synthetic;

use locate64_core::{Index, Query, SearchContext};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["gen", entries, path] => {
            let started = Instant::now();
            let bytes = synthetic::synthetic_bytes(entries.parse().expect("entry count"));
            std::fs::write(path, &bytes).expect("write index");
            eprintln!(
                "wrote {} bytes ({entries} Entries) in {:.1?}",
                bytes.len(),
                started.elapsed()
            );
        }
        ["run", path] => run(path),
        _ => eprintln!("usage: wasm_bench gen <entries> <path> | run <path>"),
    }
}

fn run(path: &str) {
    let bytes = std::fs::read(path).expect("read index");
    let started = Instant::now();
    let index = Index::load(bytes).expect("index loads");
    println!(
        "loaded {} Entries in {:.1?}",
        index.len(),
        started.elapsed()
    );
    // The Folder size pass alone (design.md §8 target: 20-50 ms natively).
    // Each result is kept until after the timing, like the criterion bench's
    // large-drop: the free of the 160 MB totals is not part of a load.
    let mut kept = Vec::new();
    let mut times: Vec<Duration> = (0..5)
        .map(|_| {
            let started = Instant::now();
            let pass = std::hint::black_box(index.folder_size_pass_for_bench().expect("pass runs"));
            let elapsed = started.elapsed();
            drop(std::mem::replace(&mut kept, vec![pass]));
            elapsed
        })
        .collect();
    times.sort();
    println!(
        "{:<20} {:>9} Entries  min {:>7.1?}  median {:>7.1?}",
        "folder_size_pass",
        index.len(),
        times[0],
        times[2]
    );
    let ctx = SearchContext { now: 1_700_000_000 };
    for (name, text) in synthetic::QUERIES {
        let query = Query::parse(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
        let count = index.count_with(&query, &ctx); // warm-up, also the Hit count
        let mut times: Vec<Duration> = (0..3)
            .map(|_| {
                let started = Instant::now();
                std::hint::black_box(index.count_with(&query, &ctx));
                started.elapsed()
            })
            .collect();
        times.sort();
        println!(
            "{name:<20} {count:>9} Hits  min {:>7.1?}  median {:>7.1?}",
            times[0], times[1]
        );
    }
}
