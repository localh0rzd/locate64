use crate::common;
use common::*;
use locate64_core::{Entry, EntryKind, Hit, Index, IndexBuilder, Query};

fn hit(index: &Index, query: &str) -> Hit {
    let mut hits = index.search(&Query::parse(query).unwrap());
    assert_eq!(hits.len(), 1, "query {query:?} should have one Hit");
    hits.remove(0)
}

fn folder(index: &Index, path: &str) -> (Option<u64>, Option<u64>) {
    let hits = index.search(&Query::parse("type:dir").unwrap());
    let h = hits
        .iter()
        .find(|h| h.published_path() == path)
        .unwrap_or_else(|| panic!("no directory Hit for {path}"));
    (h.folder_size(), h.entry_count())
}

#[test]
fn directory_hit_totals_files_at_any_depth() {
    let index = index_of([
        dir("/r", 1),
        file("/r/a.bin", 100, 2),
        dir("/r/sub", 3),
        file("/r/sub/b.bin", 20, 4),
        dir("/r/sub/deep", 5),
        file("/r/sub/deep/c.bin", 3, 6),
    ]);
    assert_eq!(folder(&index, "/r/sub/deep"), (Some(3), Some(1)));
    assert_eq!(folder(&index, "/r/sub"), (Some(23), Some(3)));
    // A Root's top directory shows the total of the whole Root.
    assert_eq!(folder(&index, "/r"), (Some(123), Some(5)));
}

#[test]
fn empty_directory_is_zero_and_zero() {
    let index = index_of([dir("/r", 1), dir("/r/empty", 2)]);
    assert_eq!(folder(&index, "/r/empty"), (Some(0), Some(0)));
    assert_eq!(folder(&index, "/r"), (Some(0), Some(1)));
}

#[test]
fn file_and_symlink_hits_carry_no_folder_size_or_entry_count() {
    let index = index_of(sample_tree());
    for q in ["type:file", "type:link"] {
        for h in index.search(&Query::parse(q).unwrap()) {
            assert_eq!(h.folder_size(), None, "{}", h.published_path());
            assert_eq!(h.entry_count(), None, "{}", h.published_path());
        }
    }
    // The file `size` field is unchanged and absent on directories.
    assert_eq!(hit(&index, "movie.mkv").size(), Some(5_000_000));
    assert_eq!(hit(&index, "type:dir docs").size(), None);
}

#[test]
fn symlinks_count_zero_size_but_one_entry() {
    // The core never resolves link targets, so "not followed" holds by construction.
    let index = index_of([
        dir("/r", 1),
        file("/r/a", 10, 2),
        Entry {
            published_path: "/r/ln".into(),
            kind: EntryKind::Link,
            size: 999,
            mtime: 3,
            btime: None,
            flags: Default::default(),
        },
    ]);
    assert_eq!(folder(&index, "/r"), (Some(10), Some(2)));
}

#[test]
fn hard_links_are_counted_once_per_link() {
    // Two Entries for the same inode appear as two files of equal size.
    let index = index_of([
        dir("/r", 1),
        file("/r/orig", 50, 2),
        file("/r/hardlink", 50, 2),
    ]);
    assert_eq!(folder(&index, "/r"), (Some(100), Some(2)));
}

#[test]
fn folder_size_is_independent_of_insertion_order_and_sibling_roots() {
    let mut entries = vec![
        dir("/a", 1),
        file("/a/x", 5, 2),
        dir("/b", 1),
        file("/b/y", 7, 2),
        dir("/b/z", 1),
        file("/b/z/w", 11, 2),
    ];
    entries.reverse();
    let index = index_of(entries);
    assert_eq!(folder(&index, "/a"), (Some(5), Some(1)));
    assert_eq!(folder(&index, "/b"), (Some(18), Some(3)));
}

#[test]
fn sample_tree_root_totals_all_files_and_entries() {
    let index = index_of(sample_tree());
    assert_eq!(folder(&index, "/data"), (Some(5_002_065), Some(8)));
}

#[test]
fn loading_an_index_whose_folder_size_overflows_fails() {
    let mut builder = IndexBuilder::new();
    builder.add(dir("/r", 1));
    builder.add(file("/r/a", u64::MAX / 2 + 1, 2));
    builder.add(file("/r/b", u64::MAX / 2 + 1, 2));
    let err = Index::load(builder.build().unwrap()).err().unwrap();
    assert_eq!(err.to_string(), "invalid index: folder size overflow");
}

#[test]
fn a_changed_file_in_a_new_index_updates_all_ancestors_only() {
    let before = index_of([
        dir("/r", 1),
        dir("/r/a", 1),
        file("/r/a/f", 10, 2),
        dir("/r/b", 1),
        file("/r/b/g", 4, 2),
    ]);
    let after = index_of([
        dir("/r", 1),
        dir("/r/a", 1),
        file("/r/a/f", 15, 3),
        dir("/r/b", 1),
        file("/r/b/g", 4, 2),
    ]);
    assert_eq!(folder(&before, "/r"), (Some(14), Some(4)));
    assert_eq!(folder(&after, "/r"), (Some(19), Some(4)));
    assert_eq!(folder(&after, "/r/a"), (Some(15), Some(1)));
    assert_eq!(folder(&after, "/r/b"), (Some(4), Some(1)));
    assert_eq!(folder(&before, "/r/b"), folder(&after, "/r/b"));
}

#[test]
fn directory_totals_are_exact_across_many_directories() {
    // 70 directories /d0../d69, each holding 3 files of size 2 and a link; /d0 also holds a nested directory with
    // a file of size 5. The Entries span several 64-Entry blocks.
    let mut entries = Vec::new();
    for d in 0..70 {
        entries.push(dir(&format!("/d{d}"), 1));
        for f in 0..3 {
            entries.push(file(&format!("/d{d}/f{f}"), 2, 1));
        }
        entries.push(link(&format!("/d{d}/l"), 1));
    }
    entries.push(dir("/d0/sub", 1));
    entries.push(file("/d0/sub/x", 5, 1));
    let index = index_of(entries);
    let hits = index.search(&Query::parse("type:dir").unwrap());
    assert_eq!(hits.len(), 71);
    for h in hits {
        let want = match h.published_path() {
            "/d0" => (Some(11), Some(6)),
            "/d0/sub" => (Some(5), Some(1)),
            _ => (Some(6), Some(4)),
        };
        assert_eq!(
            (h.folder_size(), h.entry_count()),
            want,
            "{}",
            h.published_path()
        );
    }
}
