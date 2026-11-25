#![allow(clippy::single_range_in_vec_init)]
use crate::common;
use common::*;
use locate64_core::{Entry, Index, IndexBuilder, Query, TransformPreset};

fn accent_index(entries: impl IntoIterator<Item = Entry>) -> Index {
    let mut builder =
        IndexBuilder::new().transform_id(TransformPreset::AccentFolding.id().unwrap());
    for e in entries {
        builder.add(e);
    }
    Index::load(builder.build().expect("builds")).expect("index loads")
}

fn tree() -> Vec<Entry> {
    vec![
        dir("/d", 1),
        file("/d/caf\u{e9}.txt", 1, 1),
        file("/d/cafe-plain.txt", 1, 1),
        file("/d/other.txt", 1, 1),
    ]
}

fn search(index: &Index, q: &str) -> Vec<String> {
    paths(&index.search(&Query::parse(q).unwrap()))
}

#[test]
fn accent_folding_finds_the_accented_name_by_its_plain_term_and_by_itself() {
    let index = accent_index(tree());
    assert_eq!(
        search(&index, "cafe"),
        ["/d/cafe-plain.txt", "/d/caf\u{e9}.txt"]
    );
    // The term goes through the Transform too, so it also matches Folded names.
    assert_eq!(
        search(&index, "caf\u{e9}"),
        ["/d/cafe-plain.txt", "/d/caf\u{e9}.txt"]
    );
}

#[test]
fn fold_off_matches_original_names_only() {
    let index = accent_index(tree());
    assert_eq!(search(&index, "cafe fold:off"), ["/d/cafe-plain.txt"]);
    assert_eq!(search(&index, "caf\u{e9} fold:off"), ["/d/caf\u{e9}.txt"]);
}

#[test]
fn only_folded_only_hits_carry_the_flag_and_the_folded_name() {
    let index = accent_index(tree());
    let hits = index.search(&Query::parse("cafe").unwrap());
    let plain = &hits[0];
    assert_eq!(plain.name(), "cafe-plain.txt");
    assert!(!plain.matched_only_via_folded_name());
    assert_eq!(plain.folded_name(), None);
    let accented = &hits[1];
    assert_eq!(accented.name(), "caf\u{e9}.txt");
    assert!(accented.matched_only_via_folded_name());
    assert_eq!(accented.folded_name(), Some("cafe.txt"));
    // Matched through the original name too: not folded-only.
    let hits = index.search(&Query::parse("caf\u{e9}").unwrap());
    let accented = hits.iter().find(|h| h.name() == "caf\u{e9}.txt").unwrap();
    assert!(!accented.matched_only_via_folded_name());
    assert_eq!(accented.folded_name(), None);
}

#[test]
fn match_ranges_stay_on_the_original_name_and_a_folded_only_match_highlights_nothing() {
    let index = accent_index([
        dir("/d", 1),
        file("/d/caf\u{e9}-menu.txt", 1, 1),
        file("/d/cafe-menu.txt", 1, 1),
    ]);
    let hits = index.search(&Query::parse("cafe").unwrap());
    let plain = hits.iter().find(|h| h.name() == "cafe-menu.txt").unwrap();
    assert_eq!(plain.name_match_ranges(), [0..4]);
    let accented = hits
        .iter()
        .find(|h| h.name().starts_with("caf\u{e9}"))
        .unwrap();
    assert!(accented.matched_only_via_folded_name());
    assert!(accented.name_match_ranges().is_empty());
    // A second term that matches the original name is still highlighted.
    let hits = index.search(&Query::parse("cafe menu").unwrap());
    let accented = hits
        .iter()
        .find(|h| h.name().starts_with("caf\u{e9}"))
        .unwrap();
    assert!(accented.matched_only_via_folded_name());
    assert_eq!(accented.name_match_ranges(), [6..10]);
}

#[test]
fn folded_name_matches_rank_by_the_better_of_both_ways_to_match() {
    use locate64_core::RankClass;
    let index = accent_index([
        dir("/d", 1),
        file("/d/cafeteria", 1, 1),
        file("/d/caf\u{e9}", 1, 1),
        file("/d/x-cafe", 1, 1),
    ]);
    let hits = index.search(&Query::parse("cafe").unwrap());
    // Folded name `cafe` equals the term: Exact, ahead of the prefix match.
    assert_eq!(paths(&hits), ["/d/caf\u{e9}", "/d/cafeteria", "/d/x-cafe"]);
    assert_eq!(
        hits.iter().map(|h| h.rank_class()).collect::<Vec<_>>(),
        [RankClass::Exact, RankClass::Prefix, RankClass::Substring]
    );
}

#[test]
fn globs_and_case_sensitive_terms_use_the_folded_name_too() {
    let index = accent_index([
        dir("/d", 1),
        file("/d/Caf\u{e9}.txt", 1, 1),
        file("/d/caf\u{e9}.md", 1, 1),
    ]);
    assert_eq!(
        search(&index, "cafe.*"),
        ["/d/Caf\u{e9}.txt", "/d/caf\u{e9}.md"]
    );
    assert_eq!(search(&index, "case:Cafe"), ["/d/Caf\u{e9}.txt"]);
    assert_eq!(search(&index, "-cafe"), ["/d"]);
}

#[test]
fn a_database_without_a_transform_has_no_folded_names_and_behaves_as_before() {
    let index = index_of(tree());
    assert_eq!(index.transform_id(), None);
    assert_eq!(search(&index, "cafe"), ["/d/cafe-plain.txt"]);
    let hits = index.search(&Query::parse("caf\u{e9}").unwrap());
    assert!(
        hits.iter()
            .all(|h| !h.matched_only_via_folded_name() && h.folded_name().is_none())
    );
}

#[test]
fn an_unknown_transform_id_cannot_build_an_index() {
    let mut builder = IndexBuilder::new().transform_id("und-t-und-klingon-d0-nope");
    builder.add(dir("/d", 1));
    assert!(builder.build().is_err());
}

#[test]
fn an_index_built_with_a_transform_reports_its_id() {
    assert_eq!(
        accent_index(tree()).transform_id(),
        Some("und-t-und-latn-d0-ascii")
    );
}

#[test]
fn unchanged_and_changed_names_both_match_whichever_way_the_term_changes() {
    // Skipping the Folded check is only sound when the name is unchanged and
    // the term's pattern is unchanged; every other combination must still match.
    let index = accent_index([
        dir("/d", 1),
        file("/d/cafe.txt", 1, 1),     // name unchanged by the Transform
        file("/d/caf\u{e9}.md", 1, 1), // name changed
    ]);
    // Term unchanged: matches the unchanged name directly, the other via its Folded name.
    assert_eq!(search(&index, "cafe"), ["/d/cafe.txt", "/d/caf\u{e9}.md"]);
    // Term changed: matches the unchanged name through the Folded name.
    assert_eq!(
        search(&index, "caf\u{e9}"),
        ["/d/cafe.txt", "/d/caf\u{e9}.md"]
    );
    assert_eq!(search(&index, "xyz"), Vec::<String>::new());
}

#[test]
fn an_index_with_a_transform_this_build_lacks_still_loads_and_matches_untransformed_terms() {
    let mut bytes = {
        let mut builder = IndexBuilder::new().transform_id("und-t-und-latn-d0-ascii");
        for e in tree() {
            builder.add(e);
        }
        builder.build().unwrap()
    };
    // Header: magic (4), format (4), version (8), id length (2), then the ID.
    // Swap its last letter for one that names no Transform.
    let last = 18 + "und-t-und-latn-d0-ascii".len() - 1;
    assert_eq!(bytes[last], b'i');
    bytes[last] = b'z';
    let index = Index::load(bytes).expect("loads without the Transform");
    assert_eq!(index.transform_id(), Some("und-t-und-latn-d0-asciz"));
    // The stored Folded names still match, with the term case-folded only.
    assert_eq!(
        search(&index, "cafe"),
        ["/d/cafe-plain.txt", "/d/caf\u{e9}.txt"]
    );
    assert_eq!(search(&index, "CAFE.txt"), ["/d/caf\u{e9}.txt"]);
    assert_eq!(search(&index, "caf\u{e9}"), ["/d/caf\u{e9}.txt"]);
}

fn search_with_id(id: &str, entries: Vec<Entry>, q: &str) -> Vec<String> {
    let mut builder = IndexBuilder::new().transform_id(id);
    for e in entries {
        builder.add(e);
    }
    let index = Index::load(builder.build().expect("builds")).expect("index loads");
    paths(&index.search(&Query::parse(q).unwrap()))
}

#[test]
fn a_transform_that_rewrites_ascii_names_still_folds_them() {
    // Pinyin turns the tone number into a tone mark: `ma3` is `m\u{1ce}`.
    let entries = vec![
        dir("/d", 1),
        file("/d/ma3.txt", 1, 1),
        file("/d/other.txt", 1, 1),
    ];
    assert_eq!(
        search_with_id("und-pinyin-t-s0-npinyin", entries, "m\u{1ce}"),
        ["/d/ma3.txt"]
    );
}

#[test]
fn a_transform_that_rewrites_ascii_in_context_still_folds_them() {
    // IPA turns the doubled `ss` into one `s`: `mass.txt` is folded to `mas.txt`.
    let entries = vec![
        dir("/d", 1),
        file("/d/mass.txt", 1, 1),
        file("/d/other.txt", 1, 1),
    ];
    assert_eq!(
        search_with_id("es-419-fonipa-t-es-fonipa", entries, "mas.txt"),
        ["/d/mass.txt"]
    );
}
