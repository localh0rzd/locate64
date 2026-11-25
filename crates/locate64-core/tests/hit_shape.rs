// Single-range slices are the point here: they are the expected match ranges.
#![allow(clippy::single_range_in_vec_init)]
use crate::common;
use common::*;
use locate64_core::{Hit, Query, SearchContext};

const CTX: SearchContext = SearchContext { now: 1_000_000 };

fn hit(entries: Vec<locate64_core::Entry>, q: &str) -> Hit {
    let mut hits = index_of(entries).search_with(&Query::parse(q).unwrap(), &CTX);
    assert_eq!(hits.len(), 1, "{q}");
    hits.remove(0)
}

fn slices<'a>(text: &'a str, ranges: &[std::ops::Range<usize>]) -> Vec<&'a str> {
    ranges.iter().map(|r| &text[r.clone()]).collect()
}

#[test]
fn file_hit_exposes_the_public_shape() {
    let mut e = file("/data/a.txt", 42, 7);
    e.btime = Some(3);
    e.flags.hidden = true;
    let h = hit(vec![dir("/data", 1), e], "a.txt");
    assert_eq!(h.published_path(), "/data/a.txt");
    assert_eq!(h.name(), "a.txt");
    assert_eq!(h.kind(), locate64_core::EntryKind::File);
    assert_eq!(h.size(), Some(42));
    assert_eq!(h.folder_size(), None);
    assert_eq!(h.entry_count(), None);
    assert_eq!((h.mtime(), h.btime()), (7, Some(3)));
    assert!(h.flags().hidden);
    assert_eq!(h.rank_class(), locate64_core::RankClass::Exact);
    assert_eq!(h.database(), None);
}

#[test]
fn directory_hit_carries_folder_size_and_entry_count() {
    let h = hit(
        vec![dir("/d", 1), file("/d/a", 10, 1), file("/d/b", 5, 1)],
        "type:dir d",
    );
    assert_eq!(
        (h.size(), h.folder_size(), h.entry_count()),
        (None, Some(15), Some(2))
    );
}

#[test]
fn hit_carries_the_database_name_of_its_index() {
    let idx = index_of([file("/a", 1, 1)]).with_database("media");
    let hits = idx.search_with(&Query::parse("a").unwrap(), &CTX);
    assert_eq!(hits[0].database(), Some("media"));
}

#[test]
fn substring_ranges_cover_the_matched_text_in_name_and_path() {
    let h = hit(vec![dir("/Data", 1), file("/Data/Banana.txt", 1, 1)], "ana");
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["ana"]);
    assert_eq!(slices(h.published_path(), h.path_match_ranges()), ["ana"]);
    assert_eq!(h.path_match_ranges(), &[7..10]);
}

#[test]
fn every_term_and_occurrence_is_highlighted_in_order_touching_ranges_merged() {
    let h = hit(vec![file("/x/abab-cd.txt", 1, 1)], "cd ab");
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["abab", "cd"]);
}

#[test]
fn overlapping_ranges_are_merged() {
    let h = hit(vec![file("/x/abcd", 1, 1)], "abc bcd");
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["abcd"]);
}

#[test]
fn negated_terms_and_unmatched_or_branches_are_not_highlighted() {
    let h = hit(
        vec![file("/x/foo.txt", 1, 1), file("/x/bar.txt", 1, 1)],
        "(foo OR zzz) -bar",
    );
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["foo"]);
}

#[test]
fn ranges_are_over_the_original_casing_not_the_folded_text() {
    let h = hit(vec![file("/x/REPORT.txt", 1, 1)], "port");
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["PORT"]);
}

#[test]
fn ranges_map_back_through_folding_that_changes_length() {
    // "ß" folds to "ss"; "İ" folds to "i" + combining dot (2 chars, 1 original).
    let h = hit(vec![file("/x/Straße.txt", 1, 1)], "ss");
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["ß"]);
    let h = hit(vec![file("/x/Straße.txt", 1, 1)], "stras");
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["Straß"]);
    // Offsets stay byte offsets: ranges after a multi-byte char are right.
    let h = hit(vec![file("/x/ßa.txt", 1, 1)], "a.t");
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["a.t"]);
    assert_eq!(h.name_match_ranges(), [2..5]);
    let h = hit(vec![file("/é/ßa.txt", 1, 1)], "a.t");
    assert_eq!(slices(h.published_path(), h.path_match_ranges()), ["a.t"]);
}

#[test]
fn decomposed_names_are_matched_over_their_nfc_form() {
    // Entries are stored NFC, so a decomposed name is highlighted as composed.
    let h = hit(vec![file("/x/cafe\u{301}.txt", 1, 1)], "caf\u{e9}");
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["caf\u{e9}"]);
}

#[test]
fn case_sensitive_terms_highlight_exact_text_only() {
    let h = hit(vec![file("/x/Ab-ab", 1, 1)], "case:ab");
    assert_eq!(h.name_match_ranges(), [3..5]);
}

#[test]
fn glob_highlights_the_whole_name() {
    let h = hit(vec![file("/x/a.mkv", 1, 1)], "*.mkv");
    assert_eq!(h.name_match_ranges(), [0..5]);
}

#[test]
fn regex_highlights_its_matches_in_the_name() {
    let h = hit(vec![file("/x/a12b345.txt", 1, 1)], "regex:[0-9]+");
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["12", "345"]);
    assert_eq!(h.path_match_ranges().len(), 2);
}

#[test]
fn path_terms_highlight_in_the_path_and_in_the_name_where_they_reach_it() {
    let h = hit(
        vec![
            dir("/photos", 1),
            dir("/photos/2024", 1),
            file("/photos/2024/a.jpg", 1, 1),
        ],
        "2024/a",
    );
    assert_eq!(slices(h.name(), h.name_match_ranges()), ["a"]);
    assert_eq!(
        slices(h.published_path(), h.path_match_ranges()),
        ["2024/a"]
    );
}

#[test]
fn path_glob_highlights_from_the_matching_segment() {
    let h = hit(vec![file("/data/photos/a.jpg", 1, 1)], "photos/*.jpg");
    assert_eq!(
        slices(h.published_path(), h.path_match_ranges()),
        ["photos/a.jpg"]
    );
}

#[test]
fn modifier_only_queries_have_no_ranges() {
    let h = hit(vec![file("/x/a.mkv", 1, 1)], "ext:mkv");
    assert!(h.name_match_ranges().is_empty() && h.path_match_ranges().is_empty());
}

#[test]
fn hit_ext_follows_the_ext_modifier_rule() {
    let ext = |path: &str| {
        let h = hit(vec![dir("/d", 1), file(path, 1, 1)], "a");
        h.ext().map(str::to_string)
    };
    assert_eq!(ext("/d/a.tar.gz").as_deref(), Some("gz"));
    assert_eq!(ext("/d/.a"), None);
    assert_eq!(ext("/d/a."), None);
}
