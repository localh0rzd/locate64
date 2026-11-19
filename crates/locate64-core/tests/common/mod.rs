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

/// Builds an Index from Entries (in any order), serializes it and loads it back.
pub fn index_of(entries: impl IntoIterator<Item = Entry>) -> Index {
    let mut builder = IndexBuilder::new();
    for e in entries {
        builder.add(e);
    }
    Index::load(builder.build().expect("builds")).expect("index loads")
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
