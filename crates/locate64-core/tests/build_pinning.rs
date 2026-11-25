//! Pins what `IndexBuilder` stores (through `Index::entries`) and what searching it finds, over names that
//! take every path of the text normalization (ASCII, already NFC, NFD, accented,
//! case-folding specials, CJK) with and without a Transform. These tests were written
//! against the builder before its ASCII and NFC fast paths and must not change with them:
//! the Index format and the Hits stay as they were.
use crate::common;
use common::*;
use locate64_core::{Entry, EntryKind, Index, IndexBuilder, Query, TransformPreset};

/// Mixed names, added out of path order.
fn mixed_tree() -> Vec<Entry> {
    vec![
        file("/data/z-last.txt", 3, 3),
        dir("/data", 1),
        dir("/data/Docs", 2),
        file("/data/Docs/Report-Q3.PDF", 2048, 10),
        file("/data/Docs/stra\u{df}e.txt", 1, 1),
        file("/data/Docs/STRASSE.md", 1, 1),
        // NFD spelling of "café" and "Éclair" (e + combining acute).
        file("/data/Docs/cafe\u{301}.txt", 4, 4),
        file("/data/Docs/\u{c9}clair.txt", 5, 5),
        file("/data/Docs/E\u{301}CLAIR-2.txt", 5, 5),
        // Final sigma and Greek capitals fold together.
        file("/data/Docs/\u{3a3}\u{39f}\u{3a3}.txt", 6, 6),
        file("/data/Docs/\u{3c3}\u{3bf}\u{3c2}.txt", 6, 6),
        // Hangul jamo (NFD) and a precomposed CJK name.
        file("/data/Docs/\u{1112}\u{1161}\u{11ab}.txt", 7, 7),
        file("/data/Docs/\u{4e2d}\u{6587}.txt", 8, 8),
        dir("/data/Docs-old", 9),
        file("/data/Docs-old/a b.txt", 9, 9),
        dir("/data/Media", 3),
        file("/data/Media/movie.mkv", 5_000_000, 12),
        link("/data/Media/latest", 14),
        // Trailing slashes are stripped.
        dir("/other/", 20),
        file("/other/x y.txt", 21, 21),
        file("/data/Docs/a-b", 1, 1),
        dir("/data/Docs/a", 1),
        file("/data/Docs/a/b", 1, 1),
    ]
}

fn built(entries: Vec<Entry>, transform: Option<&str>) -> (Vec<u8>, usize) {
    let mut builder = IndexBuilder::new().version(7);
    if let Some(id) = transform {
        builder = builder.transform_id(id);
    }
    for e in entries {
        builder.add(e);
    }
    let report = builder.build_report().expect("builds");
    (report.bytes, report.dropped_collisions)
}

fn accent_id() -> &'static str {
    TransformPreset::AccentFolding.id().unwrap()
}

#[test]
fn stable_path_order_compares_segments_not_raw_bytes() {
    // '-' (0x2d) sorts below '/' (0x2f) as a byte, but a directory's children
    // come right after it: `a`, `a/b`, then `a-b`.
    let (bytes, _) = built(mixed_tree(), None);
    let order: Vec<String> = Index::load(bytes)
        .unwrap()
        .entries()
        .into_iter()
        .map(|e| e.published_path)
        .collect();
    let docs: Vec<&str> = order
        .iter()
        .map(String::as_str)
        .filter(|p| p.starts_with("/data/Docs/a"))
        .collect();
    assert_eq!(docs, ["/data/Docs/a", "/data/Docs/a/b", "/data/Docs/a-b"]);
    let docs_dirs: Vec<&str> = order
        .iter()
        .map(String::as_str)
        .filter(|p| {
            matches!(
                *p,
                "/data/Docs" | "/data/Docs-old" | "/data/Docs/Report-Q3.PDF"
            )
        })
        .collect();
    // `/data/Docs-old` is a sibling after `/data/Docs` and all of its children.
    assert_eq!(
        docs_dirs,
        ["/data/Docs", "/data/Docs/Report-Q3.PDF", "/data/Docs-old"]
    );
    assert_eq!(order.first().unwrap(), "/data");
    assert_eq!(order.last().unwrap(), "/other/x y.txt");
}

#[test]
fn names_are_stored_nfc_whatever_spelling_was_added() {
    let (bytes, _) = built(mixed_tree(), None);
    let paths: Vec<String> = Index::load(bytes)
        .unwrap()
        .entries()
        .into_iter()
        .map(|e| e.published_path)
        .collect();
    assert!(paths.contains(&"/data/Docs/caf\u{e9}.txt".to_string()));
    assert!(paths.contains(&"/data/Docs/\u{c9}CLAIR-2.txt".to_string()));
    assert!(!paths.contains(&"/data/Docs/\u{1112}\u{1161}\u{11ab}.txt".to_string()));
    assert!(paths.contains(&"/data/Docs/\u{d55c}.txt".to_string()));
    assert!(paths.contains(&"/other".to_string()));
}

/// Every Entry of `mixed_tree`, as stored: path, kind, size and mtime, in stable path order.
const MIXED_ENTRIES: &[(&str, EntryKind, u64, i64)] = &[
    ("/data", EntryKind::Dir, 0, 1),
    ("/data/Docs", EntryKind::Dir, 0, 2),
    ("/data/Docs/Report-Q3.PDF", EntryKind::File, 2048, 10),
    ("/data/Docs/STRASSE.md", EntryKind::File, 1, 1),
    ("/data/Docs/a", EntryKind::Dir, 0, 1),
    ("/data/Docs/a/b", EntryKind::File, 1, 1),
    ("/data/Docs/a-b", EntryKind::File, 1, 1),
    ("/data/Docs/caf\u{e9}.txt", EntryKind::File, 4, 4),
    ("/data/Docs/stra\u{df}e.txt", EntryKind::File, 1, 1),
    ("/data/Docs/\u{c9}CLAIR-2.txt", EntryKind::File, 5, 5),
    ("/data/Docs/\u{c9}clair.txt", EntryKind::File, 5, 5),
    (
        "/data/Docs/\u{3a3}\u{39f}\u{3a3}.txt",
        EntryKind::File,
        6,
        6,
    ),
    (
        "/data/Docs/\u{3c3}\u{3bf}\u{3c2}.txt",
        EntryKind::File,
        6,
        6,
    ),
    ("/data/Docs/\u{4e2d}\u{6587}.txt", EntryKind::File, 8, 8),
    ("/data/Docs/\u{d55c}.txt", EntryKind::File, 7, 7),
    ("/data/Docs-old", EntryKind::Dir, 0, 9),
    ("/data/Docs-old/a b.txt", EntryKind::File, 9, 9),
    ("/data/Media", EntryKind::Dir, 0, 3),
    ("/data/Media/latest", EntryKind::Link, 0, 14),
    ("/data/Media/movie.mkv", EntryKind::File, 5_000_000, 12),
    ("/data/z-last.txt", EntryKind::File, 3, 3),
    ("/other", EntryKind::Dir, 0, 20),
    ("/other/x y.txt", EntryKind::File, 21, 21),
];

fn stored(entries: Vec<Entry>, transform: Option<&str>) -> Vec<(String, EntryKind, u64, i64)> {
    let (bytes, _) = built(entries, transform);
    Index::load(bytes)
        .unwrap()
        .entries()
        .into_iter()
        .map(|e| (e.published_path, e.kind, e.size, e.mtime))
        .collect()
}

#[test]
fn entries_of_mixed_names_are_pinned_with_and_without_a_transform() {
    let expected: Vec<_> = MIXED_ENTRIES
        .iter()
        .map(|&(p, k, s, m)| (p.to_string(), k, s, m))
        .collect();
    assert_eq!(stored(mixed_tree(), None), expected);
    assert_eq!(stored(mixed_tree(), Some(accent_id())), expected);
}

#[test]
fn nfc_collisions_keep_the_first_added_and_are_counted() {
    let entries = vec![
        dir("/d", 1),
        file("/d/caf\u{e9}", 1, 1),
        file("/d/cafe\u{301}", 2, 2),
        file("/d/other", 3, 3),
    ];
    let (bytes, dropped) = built(entries, None);
    assert_eq!(dropped, 1);
    let kept = Index::load(bytes).unwrap().entries();
    assert_eq!(kept.len(), 3);
    assert_eq!(kept[1].published_path, "/d/caf\u{e9}");
    assert_eq!(kept[1].size, 1);
}

#[test]
fn exact_duplicates_are_still_an_error_after_an_nfc_collision() {
    let mut b = IndexBuilder::new();
    b.add(dir("/d", 1));
    b.add(file("/d/caf\u{e9}", 1, 1));
    b.add(file("/d/cafe\u{301}", 2, 2));
    b.add(file("/d/cafe\u{301}", 3, 3));
    assert!(b.build().is_err());
}

fn hits(index: &Index, q: &str) -> Vec<String> {
    paths(&index.search(&Query::parse(q).unwrap()))
}

#[test]
fn hits_over_mixed_names_are_pinned_without_a_transform() {
    let (bytes, _) = built(mixed_tree(), None);
    let index = Index::load(bytes).unwrap();
    assert_eq!(
        hits(&index, "strasse"),
        ["/data/Docs/STRASSE.md", "/data/Docs/stra\u{df}e.txt"],
        "full case folding turns the sharp s into ss"
    );
    assert_eq!(
        hits(&index, "STRA\u{df}E"),
        ["/data/Docs/STRASSE.md", "/data/Docs/stra\u{df}e.txt"]
    );
    assert_eq!(hits(&index, "report-q3"), ["/data/Docs/Report-Q3.PDF"]);
    assert_eq!(
        hits(&index, "\u{e9}clair"),
        ["/data/Docs/\u{c9}CLAIR-2.txt", "/data/Docs/\u{c9}clair.txt"]
    );
    assert_eq!(hits(&index, "eclair"), Vec::<String>::new());
    assert_eq!(
        hits(&index, "\u{3c3}\u{3bf}\u{3c3}"),
        [
            "/data/Docs/\u{3a3}\u{39f}\u{3a3}.txt",
            "/data/Docs/\u{3c3}\u{3bf}\u{3c2}.txt"
        ]
    );
    assert_eq!(
        hits(&index, "\u{4e2d}"),
        ["/data/Docs/\u{4e2d}\u{6587}.txt"]
    );
    assert_eq!(hits(&index, "\"a b\""), ["/data/Docs-old/a b.txt"]);
    assert_eq!(
        hits(&index, "type:dir"),
        [
            "/data",
            "/data/Docs",
            "/data/Docs/a",
            "/data/Docs-old",
            "/data/Media",
            "/other"
        ]
    );
}

#[test]
fn hits_over_mixed_names_are_pinned_with_a_transform() {
    let (bytes, _) = built(mixed_tree(), Some(accent_id()));
    let index = Index::load(bytes).unwrap();
    assert_eq!(
        hits(&index, "eclair"),
        ["/data/Docs/\u{c9}CLAIR-2.txt", "/data/Docs/\u{c9}clair.txt"]
    );
    assert_eq!(hits(&index, "cafe"), ["/data/Docs/caf\u{e9}.txt"]);
    // Names the Transform leaves alone are found as before.
    assert_eq!(hits(&index, "report-q3"), ["/data/Docs/Report-Q3.PDF"]);
    let eclair = index.search(&Query::parse("eclair").unwrap());
    assert_eq!(eclair[0].folded_name(), Some("ECLAIR-2.txt"));
    assert_eq!(eclair[1].folded_name(), Some("Eclair.txt"));
    let hit = &index.search(&Query::parse("cafe").unwrap())[0];
    assert_eq!(hit.folded_name(), Some("cafe.txt"));
    assert!(hit.matched_only_via_folded_name());
    assert_eq!(hits(&index, "\"x y\""), ["/other/x y.txt"]);
}

/// A few thousand pseudo-random names (ASCII, NFC and NFD accents, CJK, names that differ
/// only in case) under a handful of directories, added in shuffled order.
fn generated_tree() -> Vec<Entry> {
    let pieces = [
        "a",
        "B",
        "report",
        "IMG",
        "-",
        "_",
        " ",
        "1",
        "9",
        "caf\u{e9}",
        "cafe\u{301}",
        "\u{c9}",
        "E\u{301}",
        "\u{df}",
        "\u{4e2d}",
        "\u{3a3}",
        ".",
        "x",
    ];
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move || {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33
    };
    let mut entries = vec![dir("/r", 1)];
    let dirs: Vec<String> = (0..20).map(|i| format!("/r/d{i}")).collect();
    entries.extend(dirs.iter().map(|d| dir(d, 2)));
    for n in 0..4000_u64 {
        let mut name = String::new();
        for _ in 0..1 + next() % 5 {
            name.push_str(pieces[next() as usize % pieces.len()]);
        }
        name.push_str(&n.to_string());
        let parent = &dirs[next() as usize % dirs.len()];
        entries.push(file(&format!("{parent}/{name}"), next() % 1000, n as i64));
    }
    entries.reverse();
    entries
}

/// The NFC spelling of a generated path, for the few non-NFC pieces it is made of.
fn nfc_of_generated(path: &str) -> String {
    path.replace("cafe\u{301}", "caf\u{e9}")
        .replace("E\u{301}", "\u{c9}")
}

#[test]
fn generated_names_are_stored_in_path_order_with_and_without_a_transform() {
    // The oracle: NFC spellings, sorted segment by segment, nothing dropped.
    let mut expected: Vec<(String, EntryKind, u64, i64)> = generated_tree()
        .into_iter()
        .map(|e| (nfc_of_generated(&e.published_path), e.kind, e.size, e.mtime))
        .collect();
    expected.sort_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
    assert_eq!(stored(generated_tree(), None), expected);
    assert_eq!(stored(generated_tree(), Some(accent_id())), expected);
}

#[test]
fn generated_names_fold_accents_only_through_the_transform() {
    let (bytes, dropped) = built(generated_tree(), Some(accent_id()));
    assert_eq!(dropped, 0);
    let index = Index::load(bytes).unwrap();
    let found = index.search(&Query::parse("cafe").unwrap());
    let expected: Vec<String> = {
        let mut names: Vec<String> = generated_tree()
            .into_iter()
            .map(|e| nfc_of_generated(&e.published_path))
            .filter(|p| p.rsplit('/').next().unwrap().contains("caf\u{e9}"))
            .collect();
        names.sort_by(|a, b| a.split('/').cmp(b.split('/')));
        names
    };
    assert!(!expected.is_empty());
    // Ranked order puts ties in path order, but these are not all ties (prefix before
    // substring), so compare as sets.
    let mut got = paths(&found);
    got.sort();
    let mut want = expected.clone();
    want.sort();
    assert_eq!(got, want);
    for hit in &found {
        let folded = hit
            .name()
            .replace('\u{e9}', "e")
            .replace('\u{c9}', "E")
            .replace('\u{df}', "ss");
        assert_eq!(hit.folded_name(), Some(folded.as_str()), "{}", hit.name());
    }
}

#[test]
fn folded_names_of_a_large_index_line_up_with_their_entries() {
    // More names than one folding task takes, so the Folded names are assembled from parts.
    let mut entries = vec![dir("/big", 1)];
    for n in 0..20_000 {
        let name = if n % 1000 == 7 {
            format!("caf\u{e9}{n}.txt")
        } else {
            format!("file{n}.txt")
        };
        entries.push(file(&format!("/big/{name}"), n, 1));
    }
    let (bytes, _) = built(entries, Some(accent_id()));
    let index = Index::load(bytes).unwrap();
    let found = index.search(&Query::parse("cafe").unwrap());
    assert_eq!(found.len(), 20);
    let mut numbers: Vec<usize> = Vec::new();
    for hit in &found {
        let n: usize = hit.name()["caf\u{e9}".len()..hit.name().len() - ".txt".len()]
            .parse()
            .unwrap();
        assert_eq!(hit.folded_name(), Some(format!("cafe{n}.txt").as_str()));
        numbers.push(n);
    }
    numbers.sort();
    assert_eq!(numbers, (0..20).map(|k| 7 + 1000 * k).collect::<Vec<_>>());
    // A name in the second part is found by its plain spelling too.
    assert_eq!(hits(&index, "file19999.txt"), ["/big/file19999.txt"]);
}
