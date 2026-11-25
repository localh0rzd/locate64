#![cfg(feature = "native")]
use crate::common;
use common::*;
use locate64_core::{Databases, Query, RuleSet, SearchContext, SearchOptions};
use std::collections::HashSet;
use std::sync::Arc;

fn rules(allow: &[&str], deny: &[&str]) -> RuleSet {
    let mut r = RuleSet::new();
    for a in allow {
        r = r.allow(a).unwrap();
    }
    for d in deny {
        r = r.deny(d).unwrap();
    }
    r
}

#[test]
fn rules_given_in_a_different_order_or_twice_are_the_same_rule_set() {
    let a = rules(&["/r/a", "/r/b"], &["/r/a/x", "/r/b/y"]);
    let b = rules(
        &["/r/b", "/r/a", "/r/b/", "/r/a"],
        &["/r/b/y", "/r/a/x", "/r/a/x"],
    );
    assert_eq!(a, b);
    let set: HashSet<RuleSet> = [a, b].into_iter().collect();
    assert_eq!(set.len(), 1, "equal Rule sets share one hash key");
}

#[test]
fn different_rules_are_different_rule_sets() {
    let set: HashSet<RuleSet> = [
        rules(&["/r/a"], &[]),
        rules(&["/r/a"], &["/r/a/x"]),
        rules(&[], &["/r/a"]),
        rules(&["/r/b"], &[]),
    ]
    .into_iter()
    .collect();
    assert_eq!(set.len(), 4);
}

#[test]
fn a_filtered_index_keeps_version_and_database_and_hides_the_rest() {
    let idx = index_of([
        dir("/r", 1),
        dir("/r/a", 1),
        file("/r/a/f", 5, 1),
        dir("/r/b", 1),
        file("/r/b/g", 7, 1),
    ])
    .with_database("main");
    let view = idx.filtered(&rules(&["/r/a"], &[])).unwrap();
    assert_eq!(view.version(), idx.version());
    assert_eq!(view.database(), Some("main"));
    let hits = view.search(&Query::parse("").unwrap());
    assert_eq!(paths(&hits), ["/r/a", "/r/a/f"]);
}

#[test]
fn restricted_databases_omit_hidden_ones_and_search_only_the_views() {
    let a = index_of([file("/a/x.txt", 1, 1)]);
    let b = index_of([file("/b/y.txt", 1, 1)]);
    let all = Databases::new()
        .with_index("a", a)
        .with_index("b", b)
        .with_never_updated("c");
    let only_a = all
        .restricted(
            |n| n == "a",
            |i: &Arc<locate64_core::Index>| {
                i.filtered(&RuleSet::new().allow("/").unwrap())
                    .map(Arc::new)
            },
        )
        .unwrap();
    let q = Query::parse("txt").unwrap();
    let res = only_a
        .search(&q, &SearchContext::system_clock(), &SearchOptions::new())
        .unwrap();
    assert_eq!(paths(&res.hits), ["/a/x.txt"]);
    assert!(
        res.warnings.is_empty(),
        "hidden never-updated Database is not mentioned"
    );
    let hidden = Query::parse("db:b txt").unwrap();
    assert!(
        only_a
            .search(
                &hidden,
                &SearchContext::system_clock(),
                &SearchOptions::new()
            )
            .is_err()
    );
}
