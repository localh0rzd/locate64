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

#[test]
fn a_rule_path_can_name_a_windows_root_with_an_upper_case_drive_but_a_bare_drive_path_is_refused() {
    assert_eq!(
        locate64_core::RulePath::new("/C:/Users/x/")
            .unwrap()
            .as_str(),
        "/C:/Users/x"
    );
    assert!(locate64_core::RulePath::new("C:/x").is_err());
    let path = locate64_core::RulePath::new("/C:/Users").unwrap();
    assert!(path.covers("/C:/Users/x/a.mkv"));
}

#[cfg(windows)]
#[test]
fn on_windows_a_lower_case_drive_in_a_rule_path_is_upper_cased() {
    assert_eq!(
        locate64_core::RulePath::new("/c:/Users/x/")
            .unwrap()
            .as_str(),
        "/C:/Users/x"
    );
    assert_eq!(
        RuleSet::new().allow("/c:/Users").unwrap(),
        RuleSet::new().allow("/C:/Users").unwrap()
    );
}

#[cfg(windows)]
#[test]
fn on_windows_rule_paths_ignore_case_in_covering_and_in_the_rule_sets_identity() {
    let idx = index_of([
        dir("/C:", 1),
        dir("/C:/Data", 1),
        file("/C:/Data/ok.mkv", 5, 1),
        dir("/C:/Data/Secret", 1),
        file("/C:/Data/Secret/x.mkv", 7, 1),
    ]);
    let view = idx
        .filtered(&rules(&["/C:/data"], &["/c:/DATA/secret"]))
        .unwrap();
    let hits = view.search(&Query::parse("").unwrap());
    assert_eq!(paths(&hits), ["/C:/Data", "/C:/Data/ok.mkv"]);
    assert_eq!(rules(&["/C:/A"], &[]), rules(&["/C:/a", "/C:/A"], &[]));
    assert_eq!(
        rules(&["/C:/A"], &[]).identity(),
        rules(&["/C:/a"], &[]).identity()
    );
}

#[cfg(not(windows))]
#[test]
fn off_windows_rule_paths_and_drive_letters_keep_their_case() {
    assert_eq!(
        locate64_core::RulePath::new("/c:/x").unwrap().as_str(),
        "/c:/x"
    );
    assert_ne!(rules(&["/r/A"], &[]), rules(&["/r/a"], &[]));
    assert_ne!(
        RuleSet::new().allow("/c:/Users").unwrap(),
        RuleSet::new().allow("/C:/Users").unwrap()
    );
}

#[test]
fn a_remap_rule_from_a_windows_path_is_canonical_and_matches_ignoring_case_on_windows() {
    use locate64_core::{RemapRule, remap_path};
    let rule = RemapRule::new(r"C:\Data\", "/mnt/data");
    assert_eq!(
        remap_path(std::slice::from_ref(&rule), "/C:/Data/a.mkv").0,
        "/mnt/data/a.mkv"
    );
    let folded = remap_path(&[rule], "/C:/DATA/a.mkv").0;
    assert_eq!(
        folded,
        if cfg!(windows) {
            "/mnt/data/a.mkv"
        } else {
            "/C:/DATA/a.mkv"
        }
    );
}

#[cfg(windows)]
#[test]
fn on_windows_roots_covering_ignores_case() {
    let got = locate64_core::roots_covering(&["/C:/Data"], "/c:/data/Sub/a.mkv");
    assert_eq!(got, [(0, "Sub/a.mkv".to_string())]);
}
