#![cfg(feature = "native")]
use crate::common;
use common::*;
use locate64_core::{Entry, Index, Query, RuleSet};

fn tree(big: u64) -> Vec<Entry> {
    vec![
        dir("/r", 1),
        dir("/r/a", 1),
        file("/r/a/f.bin", big, 2),
        file("/r/z.bin", 5, 2),
        dir("/r/empty", 1),
    ]
}

fn totals(index: &Index) -> Vec<(String, Option<u64>, Option<u64>)> {
    index
        .search(&Query::parse("type:dir").unwrap())
        .iter()
        .map(|h| {
            (
                h.published_path().to_string(),
                h.folder_size(),
                h.entry_count(),
            )
        })
        .collect()
}

#[test]
fn reopening_a_local_index_gives_the_same_hits_as_computing_from_scratch() {
    let dir_ = tempfile::tempdir().unwrap();
    let path = dir_.path().join("db.l64");
    let bytes = bytes_of_version(tree(100), 7);
    std::fs::write(&path, &bytes).unwrap();
    let scratch = totals(&Index::load(&bytes).unwrap());
    let first = totals(&Index::open(&path).unwrap());
    let second = totals(&Index::open(&path).unwrap());
    assert_eq!(first, scratch);
    assert_eq!(second, scratch);
    assert_eq!(second[0], ("/r".to_string(), Some(105), Some(4)));
}

#[test]
fn a_new_index_version_in_the_same_file_recomputes_instead_of_returning_old_totals() {
    let dir_ = tempfile::tempdir().unwrap();
    let path = dir_.path().join("db.l64");
    std::fs::write(&path, bytes_of_version(tree(100), 1)).unwrap();
    Index::open(&path).unwrap(); // populates any cache
    Index::open(&path).unwrap();
    // Same shape (same Entry count), different Index version and sizes.
    std::fs::write(&path, bytes_of_version(tree(900), 2)).unwrap();
    let t = totals(&Index::open(&path).unwrap());
    assert_eq!(t[0], ("/r".to_string(), Some(905), Some(4)));
    assert_eq!(t[1], ("/r/a".to_string(), Some(900), Some(1)));
}

#[test]
fn exports_of_an_opened_index_are_identical_to_those_of_a_loaded_one() {
    let dir_ = tempfile::tempdir().unwrap();
    let path = dir_.path().join("db.l64");
    let bytes = bytes_of_version(tree(100), 3);
    std::fs::write(&path, &bytes).unwrap();
    Index::open(&path).unwrap();
    let opened = Index::open(&path).unwrap();
    let rules = RuleSet::new().allow("/r").unwrap();
    assert_eq!(
        opened.filtered_index_bytes(&rules).unwrap(),
        Index::load(&bytes)
            .unwrap()
            .filtered_index_bytes(&rules)
            .unwrap()
    );
}

/// Every file next to the Index file other than the Index itself.
fn sidecars(dir: &std::path::Path, index: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p != index)
        .collect()
}

#[test]
fn a_damaged_cache_is_ignored_and_totals_are_still_correct() {
    let dir_ = tempfile::tempdir().unwrap();
    let path = dir_.path().join("db.l64");
    let bytes = bytes_of_version(tree(100), 9);
    std::fs::write(&path, &bytes).unwrap();
    let expected = totals(&Index::load(&bytes).unwrap());
    Index::open(&path).unwrap();
    let side = sidecars(dir_.path(), &path);
    assert!(!side.is_empty(), "opening should have left a cache");
    let originals: Vec<Vec<u8>> = side.iter().map(|f| std::fs::read(f).unwrap()).collect();
    let restore = || {
        for (f, b) in side.iter().zip(&originals) {
            std::fs::write(f, b).unwrap();
        }
    };
    let longest = originals.iter().map(Vec::len).max().unwrap();
    // Flip every byte in turn, then truncate to every length.
    for i in 0..longest {
        restore();
        for (f, b) in side.iter().zip(&originals) {
            if i < b.len() {
                let mut d = b.clone();
                d[i] ^= 0xff;
                std::fs::write(f, d).unwrap();
            }
        }
        assert_eq!(totals(&Index::open(&path).unwrap()), expected, "flip {i}");
    }
    for len in 0..longest {
        restore();
        for (f, b) in side.iter().zip(&originals) {
            std::fs::write(f, &b[..len.min(b.len())]).unwrap();
        }
        assert_eq!(totals(&Index::open(&path).unwrap()), expected, "cut {len}");
    }
}

#[test]
fn an_unversioned_index_gives_correct_totals_when_opened_repeatedly() {
    let dir_ = tempfile::tempdir().unwrap();
    let path = dir_.path().join("db.l64");
    let bytes = bytes_of(tree(100), None);
    std::fs::write(&path, &bytes).unwrap();
    let expected = totals(&Index::load(&bytes).unwrap());
    Index::open(&path).unwrap();
    assert_eq!(totals(&Index::open(&path).unwrap()), expected);
    // A replaced Index of the same version 0 is never served stale totals.
    std::fs::write(&path, bytes_of(tree(900), None)).unwrap();
    assert_eq!(
        totals(&Index::open(&path).unwrap())[0],
        ("/r".to_string(), Some(905), Some(4))
    );
}

#[test]
fn cached_totals_are_right_when_files_and_directories_interleave() {
    let dir_ = tempfile::tempdir().unwrap();
    let path = dir_.path().join("db.l64");
    let bytes = bytes_of_version(
        vec![
            dir("/r", 1),
            file("/r/m.bin", 3000, 1),
            file("/r/n.bin", 2, 1),
            dir("/r/sub", 1),
            file("/r/sub/c.bin", 10, 1),
            link("/r/sub/l", 1),
        ],
        5,
    );
    std::fs::write(&path, &bytes).unwrap();
    let expected = totals(&Index::load(&bytes).unwrap());
    assert_eq!(expected[1], ("/r/sub".to_string(), Some(10), Some(2)));
    for _ in 0..2 {
        assert_eq!(totals(&Index::open(&path).unwrap()), expected);
    }
}
