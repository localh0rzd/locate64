//! Search over a large synthetic Index (ADR-0003 target: < 100 ms natively at
//! 10M Entries). Not a pass/fail test; `cargo test` does not run it.
//!
//! `LOCATE64_BENCH_ENTRIES` sets the Entry count (default 10_000_000; 5_000
//! when run by `cargo test --all-targets`, as a smoke test).
//! `cargo bench -p locate64-core --bench search`

use criterion::{Criterion, criterion_group, criterion_main};
use locate64_core::{
    Direction, Entry, EntryFlags, EntryKind, Index, IndexBuilder, Order, Query, SearchContext,
    SearchOptions, SortKey,
};
use std::hint::black_box;
use std::time::{Duration, Instant};

/// A tiny deterministic generator (xorshift64*), so every run builds the same Index.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n
    }
}

const STEMS: &[&str] = &[
    "report",
    "IMG",
    "notes",
    "invoice",
    "holiday",
    "backup",
    "main",
    "index",
    "config",
    "photo",
    "Screenshot",
    "archive",
    "draft",
    "final",
    "readme",
    "data",
    "log",
    "movie",
    "song",
    "Éclair",
];
const EXTS: &[&str] = &[
    "txt", "jpg", "pdf", "rs", "mkv", "mp3", "log", "json", "png", "zip", "docx", "md",
];
const DIRS: &[&str] = &[
    "src", "docs", "Photos", "tmp", "build", "Music", "Videos", "projects", "work", "old", "misc",
];

/// A tree about 1 Entry in 40 of which is a directory, up to 9 levels deep,
/// with file names of 8-30 bytes: roughly a home directory or file server.
fn synthetic_index(entries: usize) -> Index {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut builder = IndexBuilder::new();
    let dir = |path: String| Entry {
        published_path: path,
        kind: EntryKind::Dir,
        size: 0,
        mtime: 1_600_000_000,
        btime: None,
        flags: EntryFlags::default(),
    };
    let mut dirs: Vec<(String, usize)> = vec![("/data".into(), 1)];
    builder.add(dir("/data".into()));
    for n in 1..entries {
        let (parent, depth) = {
            // Favour recent directories so the tree gets deep as well as wide.
            let recent = dirs.len().min(64);
            let k = if rng.below(4) == 0 {
                rng.below(dirs.len())
            } else {
                dirs.len() - 1 - rng.below(recent)
            };
            dirs[k].clone()
        };
        if n % 40 == 0 && depth < 9 {
            let path = format!("{parent}/{}{}", DIRS[rng.below(DIRS.len())], dirs.len());
            dirs.push((path.clone(), depth + 1));
            builder.add(dir(path));
        } else {
            let mut name = format!(
                "{}{}{}",
                STEMS[rng.below(STEMS.len())],
                ["_", "-", " ", ""][rng.below(4)],
                n
            );
            if rng.below(3) == 0 {
                name.push_str(&format!("_{}", STEMS[rng.below(STEMS.len())]));
            }
            builder.add(Entry {
                published_path: format!("{parent}/{name}.{}", EXTS[rng.below(EXTS.len())]),
                kind: EntryKind::File,
                size: rng.next() % (50 << 20),
                mtime: 1_500_000_000 + (rng.next() % 200_000_000) as i64,
                btime: None,
                flags: EntryFlags::default(),
            });
        }
    }
    Index::load(builder.build().expect("synthetic tree builds")).expect("index loads")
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

    let queries = [
        ("substring", "report"),
        ("substring_rare", "holiday_Éclair"),
        ("glob", "IMG*.jpg"),
        ("regex", r"regex:^(IMG|Screenshot)[_-]\d{4}"),
        (
            "modifiers",
            "ext:jpg|png size:>10M modified:>2018-01 -backup type:file",
        ),
        ("path", "Photos projects/ draft"),
    ];
    let top = SearchOptions::new().limit(100);
    let by_size = SearchOptions::new()
        .order(Order::By(SortKey::Size, Direction::Descending))
        .limit(100);

    let mut group = c.benchmark_group("search");
    group.sample_size(10);
    group.measurement_time(Duration::from_secs(10));
    for (name, text) in queries {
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
