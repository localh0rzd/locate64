use crate::common;
use common::*;
use locate64_core::{BuildError, Entry, EntryKind, IndexBuilder, Query};

fn run(index: &locate64_core::Index, q: &str) -> Vec<String> {
    paths(&index.search(&Query::parse(q).unwrap()))
}

#[test]
fn loading_an_index_gives_back_the_same_entries_in_path_order() {
    let mut shuffled = sample_tree();
    shuffled.reverse();
    let index = index_of(shuffled);
    let got: Vec<String> = index
        .entries()
        .iter()
        .map(|e| e.published_path.clone())
        .collect();
    assert_eq!(
        got,
        [
            "/data",
            "/data/Docs",
            "/data/Docs/Report-Q3.pdf",
            "/data/Docs/notes.txt",
            "/data/Media",
            "/data/Media/REPORT.mkv",
            "/data/Media/latest",
            "/data/Media/movie.mkv",
            "/data/report-link",
        ]
    );
    let mut expected = sample_tree();
    expected.sort_by(|a, b| a.published_path.cmp(&b.published_path));
    let mut entries = index.entries();
    entries.sort_by(|a, b| a.published_path.cmp(&b.published_path));
    assert_eq!(entries, expected);
}

#[test]
fn bare_term_matches_name_substring_case_insensitively() {
    let index = index_of(sample_tree());
    assert_eq!(
        run(&index, "report"),
        [
            "/data/Docs/Report-Q3.pdf",
            "/data/Media/REPORT.mkv",
            "/data/report-link"
        ]
    );
}

#[test]
fn bare_term_does_not_match_ancestor_directory_names() {
    let index = index_of(sample_tree());
    assert_eq!(run(&index, "docs"), ["/data/Docs"]);
}

#[test]
fn type_restricts_hits_alone_or_with_a_term() {
    let index = index_of(sample_tree());
    assert_eq!(
        run(&index, "type:dir"),
        ["/data", "/data/Docs", "/data/Media"]
    );
    assert_eq!(
        run(&index, "type:link"),
        ["/data/Media/latest", "/data/report-link"]
    );
    assert_eq!(run(&index, "type:link report"), ["/data/report-link"]);
    assert_eq!(run(&index, "type:dir me"), ["/data/Media"]);
    assert_eq!(
        run(&index, "report TYPE:file"),
        ["/data/Docs/Report-Q3.pdf", "/data/Media/REPORT.mkv"]
    );
}

#[test]
fn several_type_constraints_are_anded() {
    let index = index_of(sample_tree());
    assert!(run(&index, "type:file type:dir").is_empty());
    assert_eq!(run(&index, "type:file type:file").len(), 4);
}

#[test]
fn file_hits_expose_path_name_type_and_size() {
    let index = index_of(sample_tree());
    let hits = index.search(&Query::parse("movie").unwrap());
    assert_eq!(hits.len(), 1);
    let h = &hits[0];
    assert_eq!(h.published_path(), "/data/Media/movie.mkv");
    assert_eq!(h.name(), "movie.mkv");
    assert_eq!(h.kind(), EntryKind::File);
    assert_eq!(h.size(), Some(5_000_000));
}

#[test]
fn non_file_hits_have_no_size() {
    let index = index_of(sample_tree());
    for q in ["type:dir", "type:link"] {
        for h in index.search(&Query::parse(q).unwrap()) {
            assert_eq!(h.size(), None, "{}", h.published_path());
        }
    }
}

#[test]
fn unknown_type_value_is_a_parse_error() {
    assert!(Query::parse("type:banana").is_err());
}

#[test]
fn terms_are_split_on_any_unicode_whitespace() {
    let index = index_of(sample_tree());
    assert_eq!(
        run(&index, "type:link\u{a0}report\tlink"),
        ["/data/report-link"]
    );
    let err = Query::parse("é\u{3000}type:bad").unwrap_err();
    assert_eq!(err.position, "é\u{3000}type:".len());
}

#[test]
fn a_filesystem_root_is_a_valid_root_with_children() {
    let index = index_of([
        dir("/", 1),
        dir("/etc", 2),
        file("/etc/hosts", 5, 3),
        file("/top.txt", 6, 4),
    ]);
    let hits = index.search(&Query::parse("etc").unwrap());
    assert_eq!(paths(&hits), ["/etc"]);
    assert_eq!(hits[0].name(), "etc");
    assert_eq!(run(&index, "hosts"), ["/etc/hosts"]);
    let got: Vec<String> = index
        .entries()
        .into_iter()
        .map(|e| e.published_path)
        .collect();
    assert_eq!(got, ["/", "/etc", "/etc/hosts", "/top.txt"]);
}

#[test]
fn trailing_slashes_on_roots_are_normalised() {
    let index = index_of([dir("/data/", 1), file("/data/a.txt", 1, 1)]);
    assert_eq!(run(&index, "a.txt"), ["/data/a.txt"]);
    assert_eq!(index.entries()[0].published_path, "/data");
}

#[test]
fn an_entry_whose_parent_directory_is_missing_is_rejected() {
    let mut b = IndexBuilder::new();
    b.add(dir("/data", 1));
    b.add(Entry {
        published_path: "/data/x/y".into(),
        kind: EntryKind::File,
        size: 1,
        mtime: 1,
        btime: None,
        flags: Default::default(),
    });
    assert_eq!(
        b.build().unwrap_err(),
        BuildError::MissingParent {
            published_path: "/data/x/y".into()
        }
    );
}

#[test]
fn names_never_contain_a_slash() {
    let index = index_of([dir("/data", 1), dir("/data/x", 1), file("/data/x/y", 1, 1)]);
    for h in index.search(&Query::parse("").unwrap()) {
        assert!(!h.name().contains('/'));
    }
}

#[test]
fn a_published_path_added_twice_is_rejected() {
    let mut b = IndexBuilder::new();
    b.add(dir("/data", 1));
    b.add(file("/data/a.txt", 1, 1));
    b.add(file("/data/a.txt", 2, 2));
    assert_eq!(
        b.build().unwrap_err(),
        BuildError::DuplicatePath {
            published_path: "/data/a.txt".into()
        }
    );
    let mut b = IndexBuilder::new();
    b.add(dir("/data", 1));
    b.add(dir("/data/", 1));
    assert!(matches!(
        b.build().unwrap_err(),
        BuildError::DuplicatePath { .. }
    ));
}
