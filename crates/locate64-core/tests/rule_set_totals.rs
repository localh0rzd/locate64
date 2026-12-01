use crate::common;
use common::*;
use locate64_core::{Hit, Index, Query, RuleSet};

fn tree() -> Index {
    index_of([
        dir("/r", 1),
        file("/r/top.bin", 1, 2),
        dir("/r/pub", 1),
        file("/r/pub/a.bin", 10, 2),
        dir("/r/pub/secret", 1),
        file("/r/pub/secret/s.bin", 1000, 2),
        dir("/r/team", 1),
        dir("/r/team/alice", 1),
        file("/r/team/alice/x.bin", 100, 2),
        dir("/r/team/alice/deep", 1),
        file("/r/team/alice/deep/y.bin", 5, 2),
        dir("/r/team/bob", 1),
        file("/r/team/bob/z.bin", 7777, 2),
        dir("/r/team/alice2", 1),
        file("/r/team/alice2/w.bin", 3, 2),
        dir("/r/pub-x", 1),
        file("/r/pub-x/p.bin", 20, 2),
    ])
}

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

fn view(index: &Index, rules: &RuleSet) -> Index {
    Index::load(index.filtered_index_bytes(rules).expect("export builds")).expect("export loads")
}

fn dirs(index: &Index) -> Vec<Hit> {
    index.search(&Query::parse("type:dir").unwrap())
}

fn all(index: &Index) -> Vec<Hit> {
    index.search(&Query::parse("").unwrap())
}

fn totals(index: &Index, path: &str) -> (Option<u64>, Option<u64>) {
    let all = dirs(index);
    let h = all
        .iter()
        .find(|h| h.published_path() == path)
        .unwrap_or_else(|| panic!("no directory Hit for {path}"));
    (h.folder_size(), h.entry_count())
}

#[test]
fn denied_subtree_is_left_out_of_the_total_and_count() {
    let v = view(&tree(), &rules(&["/r"], &["/r/pub/secret", "/r/team"]));
    assert_eq!(totals(&v, "/r/pub"), (Some(10), Some(1)));
    assert_eq!(totals(&v, "/r"), (Some(31), Some(5)));
    assert!(v.search(&Query::parse("secret").unwrap()).is_empty());
}

#[test]
fn deep_allowed_subtree_shows_no_ancestors_and_only_allowed_content() {
    let v = view(&tree(), &rules(&["/r/team/alice"], &[]));
    let seen = paths(&all(&v));
    assert!(
        seen.iter()
            .all(|p| p == "/r/team/alice" || p.starts_with("/r/team/alice/")),
        "{seen:?}"
    );
    assert_eq!(totals(&v, "/r/team/alice"), (Some(105), Some(3)));
    assert_eq!(totals(&v, "/r/team/alice/deep"), (Some(5), Some(1)));
}

#[test]
fn allow_does_not_cover_a_sibling_with_the_same_prefix() {
    let v = view(&tree(), &rules(&["/r/team/alice"], &[]));
    assert!(!paths(&all(&v)).iter().any(|p| p.contains("alice2")));
}

#[test]
fn deny_does_not_hide_a_sibling_with_the_same_prefix() {
    let v = view(&tree(), &rules(&["/r"], &["/r/pub"]));
    assert!(paths(&all(&v)).contains(&"/r/pub-x/p.bin".to_string()));
    assert!(!paths(&all(&v)).iter().any(|p| p.starts_with("/r/pub/")));
    assert_eq!(totals(&v, "/r"), (Some(7906), Some(12)));
}

#[test]
fn restricted_and_unrestricted_views_differ_for_the_same_directory() {
    let full = tree();
    let restricted = view(&full, &rules(&["/r"], &["/r/team/bob"]));
    assert_eq!(totals(&full, "/r/team"), (Some(7885), Some(8)));
    assert_eq!(totals(&restricted, "/r/team"), (Some(108), Some(6)));
}

#[test]
fn every_visible_folder_totals_exactly_what_the_view_can_open() {
    let full = tree();
    let views = [
        view(&full, &rules(&["/r/team/alice"], &[])),
        view(&full, &rules(&["/r"], &["/r/pub/secret", "/r/team/bob"])),
        view(&full, &rules(&["/"], &[])),
    ];
    for v in &views {
        let everything = all(v);
        for d in dirs(v) {
            let prefix = format!("{}/", d.published_path());
            let below: Vec<&Hit> = everything
                .iter()
                .filter(|h| h.published_path().starts_with(&prefix))
                .collect();
            let sum: u64 = below.iter().filter_map(|h| h.size()).sum();
            assert_eq!(d.folder_size(), Some(sum), "{}", d.published_path());
            assert_eq!(
                d.entry_count(),
                Some(below.len() as u64),
                "{}",
                d.published_path()
            );
        }
    }
}

#[test]
fn deny_wins_over_a_nested_allow() {
    let v = view(&tree(), &rules(&["/r", "/r/pub/secret"], &["/r/pub"]));
    assert!(v.search(&Query::parse("secret").unwrap()).is_empty());
}

#[test]
fn nfd_rule_paths_match_nfc_index_paths() {
    let idx = index_of([
        dir("/r", 1),
        dir("/r/caf\u{e9}", 1),
        file("/r/caf\u{e9}/a.bin", 9, 2),
        file("/r/b.bin", 1, 2),
    ]);
    let denied = view(&idx, &rules(&["/r"], &["/r/cafe\u{301}"]));
    assert_eq!(paths(&all(&denied)), ["/r", "/r/b.bin"]);
    assert_eq!(totals(&denied, "/r"), (Some(1), Some(1)));
    let allowed = view(&idx, &rules(&["/r/cafe\u{301}"], &[]));
    assert_eq!(
        paths(&all(&allowed)),
        ["/r/caf\u{e9}", "/r/caf\u{e9}/a.bin"]
    );
}

#[test]
fn empty_or_relative_rule_paths_are_rejected() {
    for bad in ["", "r/team", "team"] {
        assert!(RuleSet::new().allow(bad).is_err(), "allow {bad:?}");
        assert!(RuleSet::new().deny(bad).is_err(), "deny {bad:?}");
    }
}

#[test]
fn trailing_slash_on_a_rule_path_is_ignored() {
    let v = view(&tree(), &rules(&["/r/team/alice/"], &[]));
    assert_eq!(totals(&v, "/r/team/alice"), (Some(105), Some(3)));
}

#[test]
fn export_keeps_index_version_and_transform() {
    let mut b = locate64_core::IndexBuilder::new()
        .version(42)
        .transform_id("und-t-und-latn-d0-ascii");
    b.add(dir("/r", 1));
    let idx = Index::load(b.build().unwrap()).unwrap();
    let v = view(&idx, &rules(&["/r"], &[]));
    assert_eq!(v.version(), 42);
    assert_eq!(v.transform_id(), Some("und-t-und-latn-d0-ascii"));
}

#[test]
fn visible_entries_lists_exactly_the_permitted_entries() {
    let r = rules(&["/r/team/alice"], &["/r/team/alice/deep"]);
    let got: Vec<String> = tree()
        .visible_entries(&r)
        .map(|e| e.published_path)
        .collect();
    assert_eq!(got, ["/r/team/alice", "/r/team/alice/x.bin"]);
}
