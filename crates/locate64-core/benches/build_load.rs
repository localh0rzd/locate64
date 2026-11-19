//! Cost of building an Index (`IndexBuilder::add` + `build`) and of opening one
//! (`Index::load`) over the synthetic tree, with and without a Transform, plus the
//! peak memory of each step. Not a pass/fail test; `cargo test` does not run it.
//!
//! Plain timing (one run per step, no criterion): at 10M Entries a step takes minutes.
//! `LOCATE64_BENCH_ENTRIES` sets the Entry count (default 1_000_000; 2_000 when run
//! by `cargo test --all-targets`, as a smoke test). `LOCATE64_BENCH_TRANSFORM=1`
//! builds with a Transform. Run one configuration per process so peaks do not mix:
//! `LOCATE64_BENCH_ENTRIES=10000000 cargo bench -p locate64-core --bench build_load`
//!
//! Peak memory is the resident-set high-water mark (Linux `/proc`), reset before each
//! step, minus the resident set at the start of the step: what the step itself adds.

mod synthetic;
use locate64_core::{Entry, Index, IndexBuilder};
use std::time::Instant;

fn rss_kb(field: &str) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with(field))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// Resets the high-water mark to the current resident set.
fn reset_peak() {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
}

/// Runs `f`, returning its result, seconds taken and the MB of resident set it added at peak.
fn step<T>(f: impl FnOnce() -> T) -> (T, f64, f64) {
    reset_peak();
    let before = rss_kb("VmRSS:").unwrap_or(0);
    let started = Instant::now();
    let out = f();
    let secs = started.elapsed().as_secs_f64();
    let peak = rss_kb("VmHWM:").unwrap_or(0);
    (out, secs, peak.saturating_sub(before) as f64 / 1024.0)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, path, entries] = &args[..]
        && flag == "--load"
    {
        return load_only(path, entries.parse().expect("entry count"));
    }
    let benching = std::env::args().any(|a| a == "--bench");
    let entries: usize = std::env::var("LOCATE64_BENCH_ENTRIES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if benching { 1_000_000 } else { 2_000 });
    let transform = std::env::var("LOCATE64_BENCH_TRANSFORM").is_ok_and(|v| v == "1");

    let mut input: Vec<Entry> = Vec::with_capacity(entries);
    synthetic::for_each_synthetic(entries, |e| input.push(e));
    // Versioned, so the native Folder size cache applies to the opens below.
    let mut builder = IndexBuilder::new().version(1);
    if transform {
        builder = builder.transform_id(synthetic::BENCH_TRANSFORM_ID);
    }
    reset_peak();
    let rss_with_input = rss_kb("VmRSS:").unwrap_or(0);
    let ((), add_s, add_mb) = step(|| {
        for e in input.drain(..) {
            builder.add(e);
        }
    });
    drop(input);
    let (bytes, build_s, build_mb) = step(|| builder.build().expect("builds"));
    println!(
        "entries={entries} transform={transform} index_bytes={}",
        bytes.len()
    );
    println!("add    {add_s:8.2} s  peak +{add_mb:8.0} MB");
    println!("build  {build_s:8.2} s  peak +{build_mb:8.0} MB");
    // The high-water mark since before `add`, over what the input Entries themselves held.
    // This is the builder's own peak, whereas the two steps above each start from a
    // resident set that already holds what the step before left.
    let builder_peak = rss_kb("VmHWM:").unwrap_or(0).saturating_sub(rss_with_input);
    println!(
        "add+build peak +{:.0} MB over the input Entries ({:.0} bytes per Entry)",
        builder_peak as f64 / 1024.0,
        builder_peak as f64 * 1024.0 / entries as f64
    );

    // Load in a fresh process, from a file through a memory map like the CLI does: in this
    // process the freed memory of the build would hide what the load itself allocates.
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("bench.l64");
    std::fs::write(&path, &bytes).expect("writes the index");
    drop(bytes);
    let status = std::process::Command::new(std::env::current_exe().expect("exe path"))
        .arg("--load")
        .arg(&path)
        .arg(entries.to_string())
        .status()
        .expect("runs the load step");
    assert!(status.success());
}

/// `--load <file> <entries>`: opens the Index the way a search does and reports time and RSS.
fn load_only(path: &str, entries: usize) {
    let before = rss_kb("VmRSS:").unwrap_or(0);
    let started = Instant::now();
    // First open: no cache yet, so the Folder size pass runs and the cache is written.
    let index = Index::open(path).expect("loads");
    let secs = started.elapsed().as_secs_f64();
    let peak = rss_kb("VmHWM:").unwrap_or(0);
    assert_eq!(index.len(), entries);
    // The resident set after load, with the map gone, is what a search keeps.
    let kept = rss_kb("VmRSS:").unwrap_or(0);
    println!(
        "load   {secs:8.2} s  peak RSS {:6.0} MB, kept {:6.0} MB (Index::open, fresh process, baseline {:.0} MB)",
        peak as f64 / 1024.0,
        kept as f64 / 1024.0,
        before as f64 / 1024.0
    );
    drop(index);
    // Second open: served from the cache.
    let started = Instant::now();
    let cached = Index::open(path).expect("loads from the cache");
    println!(
        "reopen {:8.2} s  (Index::open with the Folder size cache; the first open above derived it)",
        started.elapsed().as_secs_f64()
    );
    assert_eq!(cached.len(), entries);
}
