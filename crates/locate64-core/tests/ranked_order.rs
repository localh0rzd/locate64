use crate::common;
use common::*;
use locate64_core::{Direction, Index, Query, RankClass, SearchContext, SearchOptions, SortKey};

const CTX: SearchContext = SearchContext { now: 1_000_000 };

fn tree() -> Index {
    index_of([
        dir("/d", 1),
        file("/d/a-report-b.txt", 5, 30),
        file("/d/report", 50, 10),
        file("/d/Report.txt", 1, 20),
        file("/d/reports.txt", 9, 20),
        file("/d/z/report", 7, 40),
        dir("/d/z", 5),
        file("/d/z/Zed.txt", 100, 5),
        link("/d/z/lnk", 3),
    ])
}

fn ranked(q: &str) -> Vec<String> {
    paths(&tree().search_with(&Query::parse(q).unwrap(), &CTX))
}

fn sorted(q: &str, key: SortKey, dir: Direction) -> Vec<String> {
    let opts = SearchOptions::new().sort_by(key, dir);
    paths(&tree().search_with_options(&Query::parse(q).unwrap(), &CTX, &opts))
}

#[test]
fn exact_then_prefix_then_substring_with_path_tie_break() {
    assert_eq!(
        ranked("report"),
        [
            "/d/report",
            "/d/z/report",
            "/d/Report.txt",
            "/d/reports.txt",
            "/d/a-report-b.txt",
        ]
    );
}

#[test]
fn exact_class_is_the_whole_folded_name() {
    let hits = tree().search_with(&Query::parse("report.txt").unwrap(), &CTX);
    assert_eq!(hits[0].rank_class(), RankClass::Exact);
    let hits = tree().search_with(&Query::parse("report").unwrap(), &CTX);
    let classes: Vec<_> = hits.iter().map(|h| h.rank_class()).collect();
    use RankClass::*;
    assert_eq!(classes, [Exact, Exact, Prefix, Prefix, Substring]);
}

#[test]
fn best_ranked_term_decides() {
    // "a-report-b.txt" is exact for the second term; the others only substring.
    let hits = tree().search_with(&Query::parse("report a-report-b.txt").unwrap(), &CTX);
    assert_eq!(paths(&hits), ["/d/a-report-b.txt"]);
    let hits = tree().search_with(&Query::parse("a-report OR zed").unwrap(), &CTX);
    // "a-report-b.txt" and "Zed.txt" are each a prefix match for one term.
    assert!(hits.iter().all(|h| h.rank_class() == RankClass::Prefix));
    let hits = tree().search_with(&Query::parse("txt OR report").unwrap(), &CTX);
    // "report" is exact for /d/report, and best term for it.
    assert_eq!(hits[0].published_path(), "/d/report");
    assert_eq!(hits[0].rank_class(), RankClass::Exact);
}

#[test]
fn glob_and_regex_rank_as_substring() {
    let hits = tree().search_with(&Query::parse("report").unwrap(), &CTX);
    assert_eq!(hits[0].rank_class(), RankClass::Exact);
    for q in ["report*", "regex:^report$"] {
        let hits = tree().search_with(&Query::parse(q).unwrap(), &CTX);
        assert!(!hits.is_empty());
        assert!(
            hits.iter().all(|h| h.rank_class() == RankClass::Substring),
            "{q}"
        );
    }
}

#[test]
fn case_sensitive_exactness() {
    let hits = tree().search_with(&Query::parse("case:Report").unwrap(), &CTX);
    assert_eq!(paths(&hits), ["/d/Report.txt"]);
    assert_eq!(hits[0].rank_class(), RankClass::Prefix);
}

#[test]
fn sort_by_name_both_directions_with_path_tie_break() {
    let q = "type:file";
    assert_eq!(
        sorted(q, SortKey::Name, Direction::Ascending),
        [
            "/d/a-report-b.txt",
            "/d/report",
            "/d/z/report",
            "/d/Report.txt",
            "/d/reports.txt",
            "/d/z/Zed.txt",
        ]
    );
    assert_eq!(
        sorted(q, SortKey::Name, Direction::Descending),
        [
            "/d/z/Zed.txt",
            "/d/reports.txt",
            "/d/Report.txt",
            "/d/report",
            "/d/z/report",
            "/d/a-report-b.txt",
        ]
    );
}

#[test]
fn sort_by_path() {
    assert_eq!(
        sorted("type:file", SortKey::Path, Direction::Descending),
        [
            "/d/z/Zed.txt",
            "/d/z/report",
            "/d/reports.txt",
            "/d/Report.txt",
            "/d/report",
            "/d/a-report-b.txt",
        ]
    );
}

#[test]
fn sort_by_size_mixes_folders_and_files() {
    // z = 7 + 100 (+ link 0) = 107, d = 5+50+1+9+107 = 172
    assert_eq!(
        sorted(
            "type:file OR type:dir",
            SortKey::Size,
            Direction::Descending
        ),
        [
            "/d",
            "/d/z",
            "/d/z/Zed.txt",
            "/d/report",
            "/d/reports.txt",
            "/d/z/report",
            "/d/a-report-b.txt",
            "/d/Report.txt",
        ]
    );
    assert_eq!(
        sorted("type:file OR type:dir", SortKey::Size, Direction::Ascending)[..2],
        ["/d/Report.txt", "/d/a-report-b.txt"]
    );
}

#[test]
fn sort_by_modified_is_stable_with_path_tie_break_in_both_directions() {
    // /d/Report.txt and /d/reports.txt share mtime 20.
    let asc = sorted("type:file", SortKey::Modified, Direction::Ascending);
    assert_eq!(asc[1..3], ["/d/report", "/d/Report.txt"]);
    let desc = sorted("type:file", SortKey::Modified, Direction::Descending);
    assert_eq!(desc[0], "/d/z/report");
    let i = desc.iter().position(|p| p == "/d/Report.txt").unwrap();
    assert_eq!(desc[i + 1], "/d/reports.txt");
}

#[test]
fn sort_by_created_puts_entries_without_birth_time_first_ascending() {
    let mut a = file("/a", 1, 1);
    a.btime = Some(100);
    let mut b = file("/b", 1, 1);
    b.btime = Some(50);
    let c = file("/c", 1, 1);
    let idx = index_of([a, b, c]);
    let q = Query::parse("").unwrap();
    let run = |d| {
        paths(&idx.search_with_options(
            &q,
            &CTX,
            &SearchOptions::new().sort_by(SortKey::Created, d),
        ))
    };
    assert_eq!(run(Direction::Ascending), ["/c", "/b", "/a"]);
    assert_eq!(run(Direction::Descending), ["/a", "/b", "/c"]);
}

#[test]
fn limit_returns_first_n_in_requested_order() {
    let q = Query::parse("report").unwrap();
    let opts = SearchOptions::new().limit(2);
    assert_eq!(
        paths(&tree().search_with_options(&q, &CTX, &opts)),
        ["/d/report", "/d/z/report"]
    );
    let opts = SearchOptions::new()
        .sort_by(SortKey::Size, Direction::Descending)
        .limit(1);
    assert_eq!(
        paths(&tree().search_with_options(&q, &CTX, &opts)),
        ["/d/report"]
    );
    let opts = SearchOptions::new().limit(0);
    assert!(tree().search_with_options(&q, &CTX, &opts).is_empty());
}

#[test]
fn count_returns_the_total_regardless_of_limit() {
    let q = Query::parse("report").unwrap();
    assert_eq!(tree().count_with(&q, &CTX), 5);
    assert_eq!(
        tree().count_with(&Query::parse("nomatch").unwrap(), &CTX),
        0
    );
}

fn path_tree() -> Index {
    index_of([
        dir("/d", 1),
        dir("/d/Foo", 1),
        file("/d/Foo/x", 1, 1),
        dir("/d/foo", 1),
        file("/d/foo/a", 1, 1),
        file("/d/z", 1, 1),
    ])
}

fn path_sorted(idx: &Index, dir: Direction, limit: Option<usize>, key: SortKey) -> Vec<String> {
    let mut opts = SearchOptions::new().sort_by(key, dir);
    if let Some(n) = limit {
        opts = opts.limit(n);
    }
    paths(&idx.search_with_options(&Query::parse("").unwrap(), &CTX, &opts))
}

#[test]
fn path_sort_puts_directories_before_their_descendants_and_ties_case_only_siblings_by_position() {
    // Compared case-folded, /d/Foo and /d/foo tie (position decides), and
    // their children then order by folded name: foo/a before Foo/x.
    assert_eq!(
        path_sorted(&path_tree(), Direction::Ascending, None, SortKey::Path),
        ["/d", "/d/Foo", "/d/foo", "/d/foo/a", "/d/Foo/x", "/d/z"]
    );
    assert_eq!(
        path_sorted(&path_tree(), Direction::Descending, None, SortKey::Path),
        ["/d/z", "/d/Foo/x", "/d/foo/a", "/d/Foo", "/d/foo", "/d"]
    );
}

#[test]
fn limit_applies_after_sorting_by_name_and_by_path() {
    let idx = path_tree();
    assert_eq!(
        path_sorted(&idx, Direction::Ascending, Some(2), SortKey::Path),
        ["/d", "/d/Foo"]
    );
    assert_eq!(
        path_sorted(&idx, Direction::Descending, Some(2), SortKey::Path),
        ["/d/z", "/d/Foo/x"]
    );
    assert_eq!(
        path_sorted(&idx, Direction::Ascending, Some(3), SortKey::Name),
        ["/d/foo/a", "/d", "/d/Foo"]
    );
    assert_eq!(
        path_sorted(&idx, Direction::Descending, Some(1), SortKey::Name),
        ["/d/z"]
    );
}

#[test]
fn path_sort_orders_roots_segment_wise() {
    let idx = index_of([dir("/srv/a b", 1), dir("/srv/a/c", 1)]);
    assert_eq!(
        path_sorted(&idx, Direction::Ascending, None, SortKey::Path),
        ["/srv/a/c", "/srv/a b"]
    );
}

#[test]
fn ranked_order_ignores_folder_size() {
    // Two exact-name folders: /a/x is tiny, /b/x holds a huge file. Ranked order
    // stays by rank then path, whichever folder is larger.
    let idx = index_of([
        dir("/a", 1),
        dir("/a/x", 1),
        file("/a/x/f", 1, 1),
        dir("/b", 1),
        dir("/b/x", 1),
        file("/b/x/f", 1_000_000_000, 1),
    ]);
    let hits = idx.search_with(&Query::parse("type:dir x").unwrap(), &CTX);
    assert_eq!(paths(&hits), ["/a/x", "/b/x"]);
}
