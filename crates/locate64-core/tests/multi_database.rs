//! Searching several Databases at once: merged order, `db:`, `source:` and
//! Databases that have no Index.
use crate::common;
use common::*;
use locate64_core::{
    Databases, Direction, ModifierName, Order, Query, SearchContext, SearchOptions, SearchWarning,
    SortKey,
};

const CTX: SearchContext = SearchContext { now: 1_000_000 };

fn two() -> Databases {
    let home = index_of([
        dir("/home", 1),
        file("/home/report.txt", 50, 10),
        file("/home/zeta-report.txt", 5, 30),
    ]);
    let work = index_of([
        dir("/work", 1),
        file("/work/Report", 500, 20),
        file("/work/my-report.doc", 1, 40),
    ]);
    Databases::new()
        .with_index("home", home)
        .with_index("work", work)
}

fn q(text: &str) -> Query {
    Query::parse(text).unwrap()
}

fn labelled(r: &locate64_core::SearchResults) -> Vec<(String, String)> {
    r.hits
        .iter()
        .map(|h| {
            (
                h.database().unwrap().to_string(),
                h.published_path().to_string(),
            )
        })
        .collect()
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[test]
fn hits_from_two_databases_merge_in_ranked_order_tagged_with_their_database() {
    let r = two()
        .search(&q("report"), &CTX, &SearchOptions::new())
        .unwrap();
    // Exact name `Report` first, then prefix `report.txt`, then substrings by path.
    assert_eq!(
        labelled(&r),
        pairs(&[
            ("work", "/work/Report"),
            ("home", "/home/report.txt"),
            ("home", "/home/zeta-report.txt"),
            ("work", "/work/my-report.doc"),
        ])
    );
}

#[test]
fn column_sort_and_limit_apply_across_databases() {
    let by_mtime = SearchOptions::new().sort_by(SortKey::Modified, Direction::Descending);
    let r = two().search(&q("report"), &CTX, &by_mtime).unwrap();
    let mtimes: Vec<i64> = r.hits.iter().map(|h| h.mtime()).collect();
    assert_eq!(mtimes, [40, 30, 20, 10]);

    let r = two()
        .search(&q("report"), &CTX, &by_mtime.limit(3))
        .unwrap();
    assert_eq!(r.hits.len(), 3);
    assert_eq!(r.hits[2].published_path(), "/work/Report");

    let by_size = SearchOptions::new().order(Order::By(SortKey::Size, Direction::Ascending));
    let r = two().search(&q("report"), &CTX, &by_size.limit(2)).unwrap();
    assert_eq!(
        labelled(&r),
        pairs(&[
            ("work", "/work/my-report.doc"),
            ("home", "/home/zeta-report.txt")
        ])
    );
}

#[test]
fn equal_keys_fall_back_to_path_then_database_order() {
    let a = index_of([file("/same/x.txt", 1, 1)]);
    let b = index_of([file("/same/x.txt", 1, 1), file("/other/x.txt", 1, 1)]);
    let set = Databases::new().with_index("b", b).with_index("a", a);
    let r = set
        .search(&q("x.txt"), &CTX, &SearchOptions::new())
        .unwrap();
    assert_eq!(
        labelled(&r),
        pairs(&[
            ("b", "/other/x.txt"),
            ("b", "/same/x.txt"),
            ("a", "/same/x.txt")
        ])
    );
}

#[test]
fn count_sums_every_database() {
    assert_eq!(two().count(&q("report"), &CTX).unwrap().count, 4);
    assert_eq!(two().count(&q("report db:work"), &CTX).unwrap().count, 2);
}

#[test]
fn db_restricts_to_one_database() {
    let r = two()
        .search(&q("report db:home"), &CTX, &SearchOptions::new())
        .unwrap();
    assert!(r.hits.iter().all(|h| h.database() == Some("home")));
    assert_eq!(r.hits.len(), 2);
    let r = two()
        .search(&q("report -db:home"), &CTX, &SearchOptions::new())
        .unwrap();
    assert!(r.hits.iter().all(|h| h.database() == Some("work")));
}

#[test]
fn unknown_database_is_an_error_at_the_value() {
    let e = two().check(&q("a db:nope")).unwrap_err();
    assert_eq!(e.position, "a db:".len());
    assert!(e.message.contains("nope"), "{}", e.message);
    let e = two().check(&q("a (b OR db:\"nope\")")).unwrap_err();
    assert_eq!(e.position, "a (b OR db:\"".len());
    assert!(
        two()
            .search(&q("db:nope"), &CTX, &SearchOptions::new())
            .is_err()
    );
}

#[test]
fn source_local_parses_and_has_no_effect() {
    let plain = two()
        .search(&q("report"), &CTX, &SearchOptions::new())
        .unwrap();
    let local = two()
        .search(&q("report source:local"), &CTX, &SearchOptions::new())
        .unwrap();
    assert_eq!(labelled(&plain), labelled(&local));
    assert!(local.warnings.is_empty());
    let Some(locate64_core::Expr::And { operands, .. }) = q("a source:Local").expr().cloned()
    else {
        panic!("expected AND");
    };
    let locate64_core::Expr::Modifier(m) = &operands[1] else {
        panic!("expected modifier");
    };
    assert_eq!(m.name(), ModifierName::Source);
}

#[test]
fn other_sources_are_reported_unavailable() {
    let r = two()
        .search(
            &q("report source:\"my server\""),
            &CTX,
            &SearchOptions::new(),
        )
        .unwrap();
    assert_eq!(
        r.warnings,
        [SearchWarning::SourceUnavailable {
            source: "my server".into(),
            position: "report source:\"".len()
        }]
    );
    assert!(r.hits.is_empty());
}

#[test]
fn a_never_updated_database_is_reported_without_blocking_the_others() {
    let set = two().with_never_updated("fresh");
    let r = set
        .search(&q("report"), &CTX, &SearchOptions::new())
        .unwrap();
    assert_eq!(r.hits.len(), 4);
    assert_eq!(
        r.warnings,
        [SearchWarning::NeverUpdated {
            database: "fresh".into()
        }]
    );
    // It is still a known name: `db:fresh` is not an error, just empty.
    let r = set
        .search(&q("db:fresh"), &CTX, &SearchOptions::new())
        .unwrap();
    assert!(r.hits.is_empty());
}

#[test]
fn count_carries_the_same_warnings_as_search() {
    let set = two().with_never_updated("fresh");
    let c = set.count(&q("report source:x"), &CTX).unwrap();
    assert_eq!(c.count, 0);
    assert_eq!(
        c.warnings,
        [
            SearchWarning::NeverUpdated {
                database: "fresh".into()
            },
            SearchWarning::SourceUnavailable {
                source: "x".into(),
                position: "report source:".len()
            }
        ]
    );
    assert!(set.count(&q("db:nope"), &CTX).is_err());
}

#[test]
fn an_unreadable_database_is_reported_and_known() {
    let set = two().with_unreadable("broken", "bad header");
    let r = set
        .search(&q("report db:broken"), &CTX, &SearchOptions::new())
        .unwrap();
    assert!(r.hits.is_empty());
    assert_eq!(
        r.warnings,
        [SearchWarning::Unreadable {
            database: "broken".into(),
            message: "bad header".into()
        }]
    );
}

#[test]
fn one_database_or_none_searches_without_merging() {
    let one =
        Databases::new().with_index("only", index_of([file("/a/x", 1, 1), file("/b/x", 2, 2)]));
    let opts = SearchOptions::new()
        .sort_by(SortKey::Size, Direction::Descending)
        .limit(1);
    let r = one.search(&q("x"), &CTX, &opts).unwrap();
    assert_eq!(labelled(&r), pairs(&[("only", "/b/x")]));
    let none = Databases::new().search(&q("x"), &CTX, &opts).unwrap();
    assert!(none.hits.is_empty());
}

/// Splitting one tree across two Indexes must not change the order, for any
/// Order, Direction or limit.
#[test]
fn merged_order_equals_single_index_order_for_every_sort_and_limit() {
    use locate64_core::Entry;
    let with_btime = |mut e: Entry, b: i64| {
        e.btime = Some(b);
        e
    };
    let tree = vec![
        dir("/Root", 5),
        dir("/root", 6),
        file("/Root/Stra\u{df}e.txt", 10, 3),
        file("/root/STRASSE.txt", 10, 4),
        with_btime(file("/Root/caf\u{e9}.txt", 7, 9), 100),
        file("/root/cafe\u{301}.txt", 7, 8),
        with_btime(file("/root/a.txt", 3, 8), 50),
        with_btime(file("/Root/a.txt", 3, 8), 50),
        file("/Root/sub/a.txt", 99, 1),
        dir("/Root/sub", 2),
        file("/Root/sub.txt", 4, 2),
        link("/root/a-link.txt", 12),
        with_btime(link("/Root/a-link.txt", 13), 60),
        dir("/other", 1),
        file("/other/A.TXT", 3, 20),
    ];
    let whole = index_of(tree.clone());
    // Split by top-level directory so each Index keeps its parents; the
    // case variants `/Root` and `/root` land in different Indexes.
    let (left, right): (Vec<_>, Vec<_>) = tree
        .into_iter()
        .partition(|e| !e.published_path.starts_with("/root"));
    let set = Databases::new()
        .with_index("one", index_of(left))
        .with_index("two", index_of(right));
    let orders = std::iter::once(Order::Ranked).chain(
        [
            SortKey::Name,
            SortKey::Path,
            SortKey::Size,
            SortKey::Modified,
            SortKey::Created,
        ]
        .into_iter()
        .flat_map(|k| [Direction::Ascending, Direction::Descending].map(|d| Order::By(k, d))),
    );
    for order in orders {
        for limit in [None, Some(0), Some(1), Some(3)] {
            for query in ["a", "txt", "", "type:dir"] {
                let mut opts = SearchOptions::new().order(order);
                if let Some(n) = limit {
                    opts = opts.limit(n);
                }
                let expected = paths(&whole.search_with_options(&q(query), &CTX, &opts));
                let got = paths(&set.search(&q(query), &CTX, &opts).unwrap().hits);
                assert_eq!(got, expected, "{order:?} limit {limit:?} query {query:?}");
            }
        }
    }
}

#[cfg(feature = "native")]
mod native {
    use super::*;
    use locate64_core::{Config, index_path};

    #[test]
    fn open_reports_a_corrupt_index_as_unreadable() {
        let data = tempfile::TempDir::new().unwrap();
        std::fs::write(index_path(data.path(), "bad"), b"not an index").unwrap();
        let tree = tempfile::TempDir::new().unwrap();
        let config = Config::parse(&format!(
            "[databases.bad]\n[[databases.bad.roots]]\nscan_path = '{}'\n",
            tree.path().display()
        ))
        .unwrap();
        let r = Databases::open(data.path(), &config)
            .search(&q("x"), &CTX, &SearchOptions::new())
            .unwrap();
        assert!(r.hits.is_empty());
        assert!(matches!(
            &r.warnings[..],
            [SearchWarning::Unreadable { database, .. }] if database == "bad"
        ));
    }

    #[test]
    fn open_loads_updated_databases_and_reports_missing_ones() {
        let data = tempfile::TempDir::new().unwrap();
        let mut b = locate64_core::IndexBuilder::new();
        b.add(file("/home/report.txt", 1, 1));
        std::fs::write(index_path(data.path(), "home"), b.build().unwrap()).unwrap();
        let tree = tempfile::TempDir::new().unwrap();
        let config = Config::parse(&format!(
            "[databases.home]\n[[databases.home.roots]]\nscan_path = '{0}'\n\
             [databases.fresh]\n[[databases.fresh.roots]]\nscan_path = '{0}'\n",
            tree.path().display()
        ))
        .unwrap();
        let set = Databases::open(data.path(), &config);
        let r = set
            .search(&q("report"), &CTX, &SearchOptions::new())
            .unwrap();
        assert_eq!(labelled(&r), pairs(&[("home", "/home/report.txt")]));
        assert_eq!(
            r.warnings,
            [SearchWarning::NeverUpdated {
                database: "fresh".into()
            }]
        );
    }
}
