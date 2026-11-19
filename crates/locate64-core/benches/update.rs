//! Update throughput over a synthetic tree written to a temp directory.
//! Not a pass/fail test; `cargo test` does not run it.
//!
//! `LOCATE64_BENCH_FILES` sets the file count (default 200_000; 500 when run
//! by `cargo test --all-targets`, as a smoke test).
//! `cargo bench -p locate64-core --bench update`

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use locate64_core::{Config, update};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tempfile::TempDir;

/// `files` empty files spread over directories of 100 files, nested 4 deep.
fn write_tree(root: &Path, files: usize) {
    let dirs = files.div_ceil(100);
    for d in 0..dirs {
        let dir = root
            .join(format!("a{}", d % 7))
            .join(format!("b{}", d / 7 % 11))
            .join(format!("c{}", d / 77 % 13))
            .join(format!("d{d}"));
        fs::create_dir_all(&dir).unwrap();
        for f in 0..100.min(files - d * 100) {
            fs::write(dir.join(format!("file_{d}_{f}.txt")), b"").unwrap();
        }
    }
}

fn update_benches(c: &mut Criterion) {
    let files: usize = std::env::var("LOCATE64_BENCH_FILES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if std::env::args().any(|a| a == "--bench") {
            200_000
        } else {
            500
        });
    let tree = TempDir::new().unwrap();
    let data = TempDir::new().unwrap();
    write_tree(tree.path(), files);
    let toml = format!(
        "[databases.bench]\n[[databases.bench.roots]]\nscan_path = '{}'\n",
        tree.path().display()
    );
    let config = Config::parse(&toml).unwrap();
    let db = config.database("bench").unwrap();

    let mut group = c.benchmark_group("update");
    group.sample_size(10);
    group.measurement_time(Duration::from_secs(20));
    group.throughput(Throughput::Elements(files as u64));
    group.bench_function(format!("{files}_files"), |b| {
        b.iter(|| update(db, data.path()).expect("update succeeds"))
    });
    group.finish();
}

criterion_group!(benches, update_benches);
criterion_main!(benches);
