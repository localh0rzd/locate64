//! Shared fixture helpers: build an Index from an in-memory tree of Entries.
#![allow(dead_code)]

use locate64_core::{Entry, EntryKind, Index, IndexBuilder};

pub fn file(path: &str, size: u64, mtime: i64) -> Entry {
    Entry {
        published_path: path.into(),
        kind: EntryKind::File,
        size,
        mtime,
        btime: None,
        flags: Default::default(),
    }
}

pub fn dir(path: &str, mtime: i64) -> Entry {
    Entry {
        published_path: path.into(),
        kind: EntryKind::Dir,
        size: 0,
        mtime,
        btime: None,
        flags: Default::default(),
    }
}

pub fn link(path: &str, mtime: i64) -> Entry {
    Entry {
        published_path: path.into(),
        kind: EntryKind::Link,
        size: 0,
        mtime,
        btime: None,
        flags: Default::default(),
    }
}

/// The serialized Index for Entries (in any order), optionally with a Transform ID.
pub fn bytes_of(entries: impl IntoIterator<Item = Entry>, transform: Option<&str>) -> Vec<u8> {
    let mut builder = IndexBuilder::new();
    if let Some(id) = transform {
        builder = builder.transform_id(id);
    }
    for e in entries {
        builder.add(e);
    }
    builder.build().expect("builds")
}

/// Like `bytes_of`, stamping the given Index version into the header.
pub fn bytes_of_version(entries: impl IntoIterator<Item = Entry>, version: u64) -> Vec<u8> {
    let mut builder = IndexBuilder::new().version(version);
    for e in entries {
        builder.add(e);
    }
    builder.build().expect("builds")
}

/// Builds an Index from Entries (in any order), serializes it and loads it back.
pub fn index_of(entries: impl IntoIterator<Item = Entry>) -> Index {
    Index::load(bytes_of(entries, None)).expect("index loads")
}

/// A small media/docs tree used by many tests.
pub fn sample_tree() -> Vec<Entry> {
    vec![
        dir("/data", 1),
        dir("/data/Docs", 2),
        file("/data/Docs/Report-Q3.pdf", 2048, 10),
        file("/data/Docs/notes.txt", 10, 11),
        dir("/data/Media", 3),
        file("/data/Media/movie.mkv", 5_000_000, 12),
        file("/data/Media/REPORT.mkv", 7, 13),
        link("/data/Media/latest", 14),
        link("/data/report-link", 15),
    ]
}

pub fn paths(hits: &[locate64_core::Hit]) -> Vec<String> {
    hits.iter()
        .map(|h| h.published_path().to_string())
        .collect()
}

/// Without `native` there is no `Index::search` (it reads the system clock),
/// so these tests search with a fixed clock instead. With `native`, the
/// inherent `Index::search` is used and this trait is never reached.
#[cfg(not(feature = "native"))]
pub trait SearchWithFixedClock {
    fn search(&self, query: &locate64_core::Query) -> Vec<locate64_core::Hit>;
}

#[cfg(not(feature = "native"))]
impl SearchWithFixedClock for Index {
    fn search(&self, query: &locate64_core::Query) -> Vec<locate64_core::Hit> {
        self.search_with(query, &locate64_core::SearchContext::utc(1_700_000_000))
    }
}

/// The event clock `secs` seconds after the start of the Update under test.
pub fn at(secs: u64) -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)
}

/// An Update progress snapshot of an Update that started at `at(0)`.
pub fn update_snapshot(
    phase: locate64_core::UpdatePhase,
    files: u64,
    folders: u64,
) -> locate64_core::UpdateProgress {
    locate64_core::UpdateProgress {
        phase,
        files,
        folders,
        bytes: 2048,
        errors: 3,
        recent_dir: "/home/a/docs".into(),
        started: at(0),
    }
}

/// A scanning snapshot with `files` files, reported at `at(now)`.
pub fn scan_report(
    files: u64,
    previous_entries: Option<u64>,
    now: u64,
) -> locate64_core::ProgressReport {
    locate64_core::ProgressReport {
        progress: update_snapshot(locate64_core::UpdatePhase::Scanning, files, 0),
        previous_entries,
        now: at(now),
    }
}

/// Polls `cond` every few ms until it holds; fails the test after 10 s.
/// Costs nothing when it passes: it only bounds a failure.
pub fn until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !cond() {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Makes the POSIX scan paths of a config text (`scan_path = "/data"`) absolute
/// on Windows too, by putting a drive in front; elsewhere the text is unchanged.
/// Only the `scan_path` keys of a config text a test loads are rewritten. A path
/// a test builds or asserts goes through `root`.
pub fn portable_roots(doc: &str) -> String {
    if !cfg!(windows) {
        return doc.to_string();
    }
    ["\"", "'"]
        .iter()
        .flat_map(|q| {
            ["scan_path = ", "scan_path="].map(move |k| (format!("{k}{q}/"), format!("{k}{q}C:/")))
        })
        .fold(doc.to_string(), |d, (from, to)| d.replace(&from, &to))
}

/// A POSIX-looking absolute path as the product spells it on this platform:
/// unchanged elsewhere, with a drive in front on Windows (`/data` -> `C:/data`).
/// The counterpart of `portable_roots` for what a test asserts or builds.
pub fn root(path: &str) -> String {
    if cfg!(windows) {
        format!("C:{path}")
    } else {
        path.to_string()
    }
}
