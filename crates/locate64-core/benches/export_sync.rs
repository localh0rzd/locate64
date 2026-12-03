//! Export build + chunking, and delta sync, over the synthetic tree (export-sync/11). Not a
//! pass/fail test; `cargo test` does not run it.
//!
//! Plain timing, one run per step (no criterion: at 10M Entries a step takes tens of
//! seconds), like `build_load`. `LOCATE64_BENCH_ENTRIES` sets the Entry count (default
//! 1_000_000; 2_000 when run by `cargo test --all-targets`, as a smoke test).
//! Run one scenario per process so peaks do not mix; `LOCATE64_BENCH_STEP` picks it:
//!
//! - `export` (default): `Index::export` and `Export::chunk` of the whole tree for the Admin
//!   Rule set, and an assembly check. `LOCATE64_BENCH_TRANSFORM=1` adds the Folded-name stream.
//!   `LOCATE64_BENCH_INDEX=<file>` keeps the Index in a file: the first run writes it, later runs open
//!   it through a memory map (a clean resident set, like the Server's). `LOCATE64_BENCH_PACK=<file>` also writes the Chunk list and Chunks to a file for
//!   `examples/sync_bench.rs` and `web/tests/browser/sync-bench.mjs` (keep it in /tmp).
//! - `delta`: a first sync, then a sync after a 1% change of three kinds (touched mtimes in
//!   100 runs of neighbouring Entries, touched mtimes of every 100th Entry, and 100 runs
//!   where half the files are replaced by new ones), against an in-memory Server.
//!
//! Peak memory is the resident-set high-water mark (Linux `/proc`), reset before each step,
//! minus the resident set at the start of the step: what the step itself adds. `peak RSS` is the
//! process-wide high-water mark so far.
//!
//! `LOCATE64_BENCH_ENTRIES=10000000 cargo bench -p locate64-core --bench export_sync`

mod synthetic;
use locate64_core::{
    ChunkHash, ChunkList, ChunkListSource, ChunkStore, Chunker, ContentDefinedChunker, Entry,
    EntryKind, FetchError, FoldedNames, Index, IndexBuilder, MemoryChunkStore, RuleSet,
    SyncOptions, SyncPlan, SyncState, SyncedIndex, SyncedSource, sync,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use synthetic::mem::rss_kb;

/// The highest resident set any step reached (the kernel's mark is reset by each step).
static PEAK_KB: AtomicU64 = AtomicU64::new(0);

fn peak_so_far() -> u64 {
    PEAK_KB
        .load(Ordering::Relaxed)
        .max(rss_kb("VmHWM:").unwrap_or(0))
}

fn mb(kb: u64) -> f64 {
    kb as f64 / 1024.0
}

/// Runs `f`, returning its result, seconds taken and the MB of resident set it added at peak.
fn step<T>(name: &str, f: impl FnOnce() -> T) -> (T, f64, f64) {
    let (out, secs, added, peak) = synthetic::mem::step(f);
    PEAK_KB.fetch_max(peak, Ordering::Relaxed);
    println!("{name:<28} {secs:8.2} s  peak +{added:8.0} MB");
    (out, secs, added)
}

/// The Admin's Rule set: everything.
fn admin() -> RuleSet {
    RuleSet::new().allow("/").expect("root rule")
}

fn entries_from_env() -> usize {
    let benching = std::env::args().any(|a| a == "--bench");
    std::env::var("LOCATE64_BENCH_ENTRIES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if benching { 1_000_000 } else { 2_000 })
}

fn main() {
    let entries = entries_from_env();
    let benching = std::env::args().any(|a| a == "--bench");
    let which = std::env::var("LOCATE64_BENCH_STEP").unwrap_or_default();
    match which.as_str() {
        "" | "export" => export_step(entries),
        "delta" => delta_step(entries),
        other => panic!("LOCATE64_BENCH_STEP: export or delta, not {other:?}"),
    }
    if !benching && which.is_empty() {
        delta_step(entries); // the smoke run covers both
    }
    println!("process peak RSS {:.0} MB", mb(peak_so_far()));
}

fn stored_and_plain(list: &ChunkList) -> (usize, usize, u64, u64) {
    let refs: Vec<_> = list
        .main()
        .iter()
        .chain(list.folded().unwrap_or(&[]))
        .collect();
    let unique: BTreeSet<ChunkHash> = refs.iter().map(|c| c.hash).collect();
    let stored: u64 = refs.iter().map(|c| c.compressed_len).sum();
    let plain: u64 = refs.iter().map(|c| c.len).sum();
    (refs.len(), unique.len(), stored, plain)
}

fn export_step(entries: usize) {
    let transform = std::env::var("LOCATE64_BENCH_TRANSFORM").is_ok_and(|v| v == "1");
    // With `LOCATE64_BENCH_INDEX=<file>` the Index is kept in a file (in /tmp): the first run
    // writes it and stops, later runs open it through a memory map like the Server does, so the
    // resident set at the start is the Index and not what generating it left behind.
    let index = match std::env::var("LOCATE64_BENCH_INDEX") {
        Ok(path) if std::path::Path::new(&path).exists() => Index::open(&path).expect("opens"),
        found => {
            let bytes = if transform {
                synthetic::synthetic_bytes_with_transform(entries)
            } else {
                synthetic::synthetic_bytes(entries)
            };
            if let Ok(path) = found {
                std::fs::write(&path, &bytes).expect("writes the Index");
                println!("wrote {path}: {} bytes; run again to use it", bytes.len());
                return;
            }
            Index::load(bytes).expect("index loads")
        }
    };
    let baseline = rss_kb("VmRSS:").unwrap_or(0);
    println!(
        "entries={entries} transform={transform} (Index loaded, resident set {:.0} MB)",
        mb(baseline)
    );
    let (export, ..) = step("export (Index::export)", || {
        index.export(&admin()).expect("exports")
    });
    let folded = export.folded().map_or(0, <[u8]>::len);
    assert_eq!(
        folded > 0,
        transform,
        "LOCATE64_BENCH_INDEX holds an Index {} Folded names but LOCATE64_BENCH_TRANSFORM={}: \
         delete the file or set the variable to match",
        if folded > 0 { "with" } else { "without" },
        u8::from(transform)
    );
    println!(
        "  main stream {} bytes ({:.1} B/Entry), Folded-name stream {folded} bytes",
        export.main().len(),
        export.main().len() as f64 / entries as f64
    );
    // The parts of `chunk`, timed alone on the main stream: cutting, hashing, compressing.
    let chunker = ContentDefinedChunker::default();
    let main = export.main();
    let (ends, ..) = step("  cut (main stream)", || chunker.boundaries(main));
    let pieces = || {
        let mut start = 0;
        ends.iter().map(move |&end| {
            let piece = &main[start..end];
            start = end;
            piece
        })
    };
    step("  BLAKE3 (main stream)", || {
        pieces().fold(0u8, |acc, p| acc ^ ChunkHash::of(p).to_hex().as_bytes()[0])
    });
    step("  zstd Fastest (main stream)", || {
        pieces()
            .map(|p| {
                ruzstd::encoding::compress_to_vec(p, ruzstd::encoding::CompressionLevel::Fastest)
                    .len()
            })
            .sum::<usize>()
    });
    let mut store = MemoryChunkStore::new();
    let (list, ..) = step("chunk (cut+hash+zstd+put)", || {
        export.chunk(&mut store).expect("chunks")
    });
    let (refs, unique, stored, plain) = stored_and_plain(&list);
    println!(
        "  {refs} Chunks ({unique} distinct), {plain} bytes plain, {stored} bytes stored \
         ({:.0}% of plain; the Export size a client sees: {} bytes), average Chunk {:.1} KiB plain",
        stored as f64 * 100.0 / plain as f64,
        list.export_size(),
        plain as f64 / refs as f64 / 1024.0
    );
    println!(
        "  process peak RSS after export + chunk: {:.0} MB (the Index itself held {:.0} MB at the start)",
        mb(peak_so_far()),
        mb(baseline)
    );
    if let Ok(path) = std::env::var("LOCATE64_BENCH_PACK") {
        let total = synthetic::pack::write(&path, &list, &store).expect("writes the pack");
        println!("  wrote {path}: {total} bytes of Chunks");
    }
    drop(export);
    let source = SyncedSource::new("https://bench.invalid", "bench");
    let (synced, ..) = step("assemble + load (native)", || {
        SyncedIndex::assemble(source, &list, &store).expect("assembles")
    });
    assert_eq!(synced.index().len(), entries);
}

/// A Chunk list source and fetcher over an in-memory Server.
struct Server {
    list: ChunkList,
    store: MemoryChunkStore,
    fetches: AtomicUsize,
}

impl ChunkListSource for Server {
    fn chunk_list(&self) -> Result<ChunkList, FetchError> {
        Ok(self.list.clone())
    }
}

impl locate64_core::ChunkFetcher for Server {
    fn fetch(&self, hash: &ChunkHash) -> Result<Vec<u8>, FetchError> {
        self.fetches.fetch_add(1, Ordering::Relaxed);
        Ok(self
            .store
            .get(hash)
            .expect("gets")
            .expect("the Server has it"))
    }
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// Builds version 2 from the base Entries with a 1% change of the given kind applied, streaming the
/// Entries into the builder (no second copy of the base is held). Returns the Index and how many
/// Entries were touched, removed and added.
fn changed_index(base: &[Entry], kind: &str) -> (Index, usize, usize, usize) {
    let n = base.len();
    let window = (n / 10_000).max(1); // 100 windows of n/10_000 Entries are 1%
    let windows = 100.min(n / window);
    let spacing = n / windows;
    let in_window = |i: usize| i % spacing >= spacing / 2 && i % spacing < spacing / 2 + window;
    let (mut touched, mut removed, mut added) = (0, 0, 0);
    let mut builder = IndexBuilder::new().version(2);
    for (i, e) in base.iter().enumerate() {
        let mut e = e.clone();
        match kind {
            "touch-runs" if in_window(i) => {
                e.mtime += 1;
                touched += 1;
            }
            "touch-scattered" if i % 100 == 50 => {
                e.mtime += 1;
                touched += 1;
            }
            // half the files of a run are replaced by new ones, the other half stay
            "replace-runs" if in_window(i) && e.kind == EntryKind::File && i % 2 == 0 => {
                removed += 1;
                added += 1;
                e.published_path = format!("{}/new-{i}.dat", parent_of(&e.published_path));
                e.mtime += 1;
            }
            _ => {}
        }
        builder.add(e);
    }
    let index = Index::load(builder.build().expect("builds")).expect("loads");
    (index, touched, removed, added)
}

fn delta_step(entries: usize) {
    let base_index = {
        // version 1 is the base
        let mut builder = IndexBuilder::new().version(1);
        synthetic::for_each_synthetic(entries, |e| builder.add(e));
        Index::load(builder.build().expect("builds")).expect("loads")
    };
    let base = base_index.entries();
    println!(
        "entries={entries} (base Entries held: resident set {:.0} MB)",
        mb(rss_kb("VmRSS:").unwrap_or(0))
    );
    let chunk = |index: &Index| {
        let export = index.export(&admin()).expect("exports");
        let mut store = MemoryChunkStore::new();
        let list = export.chunk(&mut store).expect("chunks");
        (list, store)
    };
    let (list1, store1) = chunk(&base_index);
    drop(base_index);
    let (_, unique1, stored1, plain1) = stored_and_plain(&list1);
    println!(
        "v1: {} Chunks ({unique1} distinct), {plain1} bytes plain, {stored1} bytes stored",
        list1.main().len()
    );
    // the client's first sync: everything is fetched
    let source = SyncedSource::new("https://bench.invalid", "bench");
    let state = SyncState::new(source);
    let server1 = Server {
        list: list1.clone(),
        store: store1,
        fetches: AtomicUsize::new(0),
    };
    let mut client = MemoryChunkStore::new();
    let (report, initial_s, _) = step("first sync (all Chunks)", || {
        sync(
            &state,
            &server1,
            &server1,
            &mut client,
            SyncOptions::new(),
            1,
            &mut |_| {},
        )
        .expect("syncs")
    });
    println!(
        "  fetched {} Chunks, {} bytes stored",
        report.fetched_chunks, report.fetched_bytes
    );
    drop(server1);
    let have: BTreeSet<ChunkHash> = list1.main().iter().map(|c| c.hash).collect();
    for kind in ["touch-runs", "touch-scattered", "replace-runs"] {
        let (index2, touched, removed, added) = changed_index(&base, kind);
        let (list2, store2) = chunk(&index2);
        drop(index2);
        let (_, unique2, stored2, plain2) = stored_and_plain(&list2);
        let new_refs: Vec<_> = list2
            .main()
            .iter()
            .filter(|c| !have.contains(&c.hash))
            .collect::<Vec<_>>();
        let new_by_hash: BTreeMap<ChunkHash, _> = new_refs.iter().map(|c| (c.hash, *c)).collect();
        let new_plain: u64 = new_by_hash.values().map(|c| c.len).sum();
        println!(
            "\n[{kind}] touched {touched}, removed {removed}, added {added} of {entries} Entries \
             ({:.2}%); v2 {unique2} distinct Chunks, {plain2} plain / {stored2} stored bytes",
            (touched + removed + added) as f64 * 100.0 / entries as f64
        );
        let server2 = Server {
            list: list2.clone(),
            store: store2,
            fetches: AtomicUsize::new(0),
        };
        // the client's store at the start of every variant is the same: version 1
        let mut client2 = client.clone(); // the client's store as the first sync left it
        let (_, plan_s, _) = step("  plan (what is missing)", || {
            let plan = SyncPlan::new(list2.clone(), &client2, FoldedNames::Include).expect("plans");
            plan.missing().len()
        });
        let (report, _, peak) = step("  delta sync (fetch+assemble)", || {
            sync(
                &state,
                &server2,
                &server2,
                &mut client2,
                SyncOptions::new(),
                2,
                &mut |_| {},
            )
            .expect("syncs")
        });
        let new_stored: u64 = new_by_hash.values().map(|c| c.compressed_len).sum();
        assert_eq!(report.fetched_chunks, new_by_hash.len());
        println!(
            "  fetched {} of {unique2} Chunks ({:.1}%), {} of {stored2} stored bytes ({:.1}%), \
             {new_plain} of {plain2} plain bytes; reused {} Chunks. Requests: {}. \
             (first sync took {initial_s:.2} s, plan alone {plan_s:.2} s, peak +{peak:.0} MB)",
            report.fetched_chunks,
            report.fetched_chunks as f64 * 100.0 / unique2 as f64,
            report.fetched_bytes,
            report.fetched_bytes as f64 * 100.0 / stored2 as f64,
            report.reused_chunks,
            server2.fetches.load(Ordering::Relaxed),
        );
        assert_eq!(report.fetched_bytes, new_stored);
    }
}
