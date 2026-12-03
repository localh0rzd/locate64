//! Assembly + load of a Synced index from an in-memory Chunk store, natively or built for
//! wasm32-wasip1 (see `docs/benchmarks.md`, "Export and sync"). The pack (a Chunk list and its
//! Chunks in one file) is written natively by the `export_sync` bench:
//!
//! ```text
//! LOCATE64_BENCH_ENTRIES=10000000 LOCATE64_BENCH_PACK=/tmp/ten-million.pack \
//!     cargo bench -p locate64-core --bench export_sync
//! LOCATE64_WASM_PREOPEN=/tmp LOCATE64_WASM_REPORT_RSS=1 cargo run --release -p locate64-core \
//!     --example sync_bench --target wasm32-wasip1 --no-default-features -- /ten-million.pack
//! ```
//!
//! Memory: natively the resident-set figures from `/proc`; under wasm32 the linear memory size,
//! which only grows (freed memory stays in it), so it is the peak so far. The pack is read Chunk by
//! Chunk into a `MemoryChunkStore`, so the file is never held a second time.
#[path = "../benches/synthetic/mod.rs"]
mod synthetic;

use locate64_core::{SyncedIndex, SyncedSource};
use std::time::Instant;

#[cfg(target_arch = "wasm32")]
fn memory() -> String {
    let pages = core::arch::wasm32::memory_size::<0>();
    format!("wasm linear memory {:.0} MiB", pages as f64 * 64.0 / 1024.0)
}

#[cfg(not(target_arch = "wasm32"))]
fn memory() -> String {
    let field = |name: &str| synthetic::mem::rss_kb(name).unwrap_or(0) as f64 / 1024.0;
    format!(
        "RSS {:.0} MB, peak RSS {:.0} MB",
        field("VmRSS:"),
        field("VmHWM:")
    )
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: sync_bench <pack>");
    let started = Instant::now();
    let (list, store) = synthetic::pack::read(&path).expect("reads the pack");
    println!(
        "read {} Chunks ({} bytes stored) in {:.2?}; {}",
        list.main().len() + list.folded().map_or(0, <[_]>::len),
        list.export_size(),
        started.elapsed(),
        memory()
    );
    let started = Instant::now();
    let synced = SyncedIndex::assemble(
        SyncedSource::new("https://bench.invalid", "bench"),
        &list,
        &store,
    )
    .expect("assembles");
    println!(
        "assembled and loaded {} Entries in {:.2?}; {}",
        synced.index().len(),
        started.elapsed(),
        memory()
    );
}
