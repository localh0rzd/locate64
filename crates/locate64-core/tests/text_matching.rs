use crate::common;
use common::*;
use locate64_core::{Index, Query};

fn search(index: &Index, q: &str) -> Vec<String> {
    paths(&index.search(&Query::parse(q).unwrap()))
}

#[test]
fn nfd_name_matches_nfc_term_and_vice_versa() {
    let index = index_of([
        dir("/d", 1),
        file("/d/cafe\u{301}.txt", 1, 1),   // NFD name
        file("/d/caf\u{e9}-two.txt", 1, 1), // NFC name
    ]);
    assert_eq!(
        search(&index, "caf\u{e9}"),
        ["/d/caf\u{e9}-two.txt", "/d/caf\u{e9}.txt"]
    );
    assert_eq!(
        search(&index, "cafe\u{301}"),
        ["/d/caf\u{e9}-two.txt", "/d/caf\u{e9}.txt"]
    );
    assert_eq!(search(&index, "caf\u{e9}-*"), ["/d/caf\u{e9}-two.txt"]);
}

#[test]
fn nfd_in_a_directory_name_matches_path_terms() {
    let index = index_of([
        dir("/d", 1),
        dir("/d/Cafe\u{301}", 1),
        file("/d/Cafe\u{301}/a", 1, 1),
    ]);
    assert_eq!(search(&index, "caf\u{e9}/a"), ["/d/Caf\u{e9}/a"]);
}

#[test]
fn non_ascii_case_folding() {
    let index = index_of([
        dir("/d", 1),
        file("/d/\u{e4}rger.txt", 1, 1),
        file("/d/stra\u{df}e.txt", 1, 1),
        file("/d/STRASSE-2.txt", 1, 1),
        file("/d/\u{418}\u{432}\u{430}\u{43d}", 1, 1),
    ]);
    assert_eq!(search(&index, "\u{c4}RGER"), ["/d/\u{e4}rger.txt"]);
    assert_eq!(
        search(&index, "STRASSE"),
        ["/d/STRASSE-2.txt", "/d/stra\u{df}e.txt"]
    );
    assert_eq!(
        search(&index, "stra\u{df}e"),
        ["/d/STRASSE-2.txt", "/d/stra\u{df}e.txt"]
    );
    assert_eq!(search(&index, "\u{438}\u{412}\u{410}\u{41d}").len(), 1);
}

#[test]
fn hits_show_original_casing() {
    let index = index_of([dir("/d", 1), file("/d/\u{c4}rger-README.txt", 1, 1)]);
    let hits = index.search(&Query::parse("\u{e4}rger-readme").unwrap());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name(), "\u{c4}rger-README.txt");
}

fn case_tree() -> Index {
    index_of([
        dir("/d", 1),
        file("/d/README", 1, 1),
        file("/d/readme", 1, 1),
        file("/d/Notes.txt", 1, 1),
        file("/d/notes.TXT", 1, 1),
    ])
}

#[test]
fn case_modifier_makes_one_term_case_sensitive() {
    let index = case_tree();
    assert_eq!(search(&index, "case:README"), ["/d/README"]);
    assert_eq!(search(&index, "case:readme"), ["/d/readme"]);
    assert_eq!(search(&index, "CASE:Notes"), ["/d/Notes.txt"]);
    assert_eq!(search(&index, "case:*.TXT"), ["/d/notes.TXT"]);
    // Only the marked term is case-sensitive.
    assert_eq!(search(&index, "case:Notes TXT"), ["/d/Notes.txt"]);
    assert_eq!(search(&index, "case:\"README\""), ["/d/README"]);
}

#[test]
fn bare_case_modifier_makes_the_whole_query_case_sensitive() {
    let index = case_tree();
    assert_eq!(search(&index, "case: README"), ["/d/README"]);
    assert_eq!(search(&index, "readme case:"), ["/d/readme"]);
    assert_eq!(
        search(&index, "case: (README OR notes.TXT)"),
        ["/d/README", "/d/notes.TXT"]
    );
}

#[test]
fn case_sensitive_comparison_is_still_nfc() {
    let index = index_of([
        dir("/d", 1),
        file("/d/Cafe\u{301}", 1, 1),
        file("/d/caf\u{e9}", 1, 1),
    ]);
    assert_eq!(search(&index, "case:Caf\u{e9}"), ["/d/Caf\u{e9}"]);
}

fn regex_tree() -> Index {
    index_of([
        dir("/d", 1),
        file("/d/IMG_001.jpg", 1, 1),
        file("/d/img_xyz.jpg", 1, 1),
        dir("/d/2024", 1),
        file("/d/2024/a.txt", 1, 1),
        file("/d/2023-a.txt", 1, 1),
    ])
}

#[test]
fn regex_matches_the_name() {
    let index = regex_tree();
    assert_eq!(search(&index, r"regex:^img_\d+"), ["/d/IMG_001.jpg"]);
    assert_eq!(
        search(&index, r"Regex:\.txt$"),
        ["/d/2023-a.txt", "/d/2024/a.txt"]
    );
    // Anchors apply to the name, not to the path.
    assert_eq!(search(&index, r"regex:^IMG_001\.jpg$"), ["/d/IMG_001.jpg"]);
}

#[test]
fn regex_is_case_sensitive_only_under_case() {
    let index = regex_tree();
    assert_eq!(
        search(&index, "regex:^IMG"),
        ["/d/IMG_001.jpg", "/d/img_xyz.jpg"]
    );
    assert_eq!(search(&index, "case: regex:^IMG"), ["/d/IMG_001.jpg"]);
}

#[test]
fn regex_with_separator_matches_the_path() {
    let index = regex_tree();
    assert_eq!(search(&index, r"regex:^/d/\d+/"), ["/d/2024/a.txt"]);
    assert_eq!(search(&index, r#"regex:"2024/a""#), ["/d/2024/a.txt"]);
}

#[test]
fn regex_combines_with_other_terms() {
    let index = regex_tree();
    assert_eq!(search(&index, r"regex:\d jpg"), ["/d/IMG_001.jpg"]);
    assert_eq!(search(&index, r"regex:^2 -2024"), ["/d/2023-a.txt"]);
}

#[test]
fn invalid_regex_is_an_error_with_position() {
    let e = Query::parse("a regex:(unclosed").unwrap_err();
    assert_eq!(e.position, "a regex:".len());
    assert!(e.message.starts_with("invalid regex: "), "{}", e.message);
    assert!(!e.message.contains('\n'), "{}", e.message);
    let e = Query::parse(r"regex:[").unwrap_err();
    assert_eq!(e.position, "regex:".len());
}

#[test]
fn unquoted_regex_value_may_contain_balanced_parens() {
    let index = regex_tree();
    assert_eq!(
        search(&index, "regex:^(IMG|img)_"),
        ["/d/IMG_001.jpg", "/d/img_xyz.jpg"]
    );
    assert_eq!(
        search(&index, "(regex:^(IMG|img)_0 OR regex:^2023)"),
        ["/d/2023-a.txt", "/d/IMG_001.jpg"]
    );
    assert!(Query::parse("(regex:a(b) foo)").is_ok());
    assert_eq!(search(&index, "(regex:^2(0)23 jpg) OR 2024"), ["/d/2024"]);
}

#[test]
fn regex_pattern_is_nfc_normalized() {
    let index = index_of([dir("/d", 1), file("/d/caf\u{e9}.txt", 1, 1)]);
    assert_eq!(search(&index, "regex:cafe\u{301}"), ["/d/caf\u{e9}.txt"]);
}

#[test]
fn bare_case_is_only_valid_as_a_plain_and_item() {
    for (q, pos) in [
        ("-case:", 1),
        ("a OR case:", 5),
        ("case: OR a", 0),
        ("a case: OR b", 2),
        ("case:(a OR b)", "case:".len()),
    ] {
        let e = Query::parse(q).unwrap_err();
        assert_eq!(e.position, pos, "{q}: {}", e.message);
    }
    assert!(Query::parse("a case: b").is_ok());
    assert!(Query::parse("(a case:) b").is_ok());
}

#[test]
fn paths_that_collide_after_nfc_keep_the_first_and_are_counted() {
    let mut builder = locate64_core::IndexBuilder::new();
    builder.add(dir("/d", 1));
    builder.add(file("/d/cafe\u{301}", 1, 1));
    builder.add(file("/d/caf\u{e9}", 2, 2));
    builder.add(file("/d/other", 3, 3));
    let built = builder.build_report().expect("builds");
    assert_eq!(built.dropped_collisions, 1);
    let index = Index::load(built.bytes).unwrap();
    let hits = index.search(&Query::parse("caf").unwrap());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].mtime(), 1);
}

#[test]
fn identical_raw_paths_are_still_an_error() {
    let mut builder = locate64_core::IndexBuilder::new();
    builder.add(dir("/d", 1));
    builder.add(file("/d/a", 1, 1));
    builder.add(file("/d/a", 1, 1));
    assert!(builder.build().is_err());
}

#[test]
fn nfc_group_still_detects_repeated_identical_spellings() {
    let mut builder = locate64_core::IndexBuilder::new();
    builder.add(dir("/d", 1));
    builder.add(file("/d/cafe\u{301}", 1, 1));
    builder.add(file("/d/caf\u{e9}", 2, 2));
    builder.add(file("/d/caf\u{e9}", 3, 3));
    assert!(builder.build().is_err());
}

#[test]
fn regex_value_parens_inside_character_classes_do_not_count() {
    let index = index_of([
        dir("/d", 1),
        file("/d/a)b", 1, 1),
        file("/d/a(b", 1, 1),
        file("/d/ab", 1, 1),
    ]);
    assert_eq!(search(&index, "regex:a[)]b"), ["/d/a)b"]);
    assert_eq!(search(&index, "regex:a[(]b"), ["/d/a(b"]);
    assert_eq!(
        search(&index, "regex:a[^]x]b"),
        ["/d/a(b", "/d/a)b"].map(String::from)
    );
    assert_eq!(search(&index, r"regex:a[\]]?[)]b"), ["/d/a)b"]);
    assert!(Query::parse("(regex:a[)]b foo)").is_ok());
    assert_eq!(
        search(&index, "regex:a[[:punct:])]b"),
        ["/d/a(b", "/d/a)b"].map(String::from)
    );
    assert_eq!(search(&index, "regex:a[]]?b"), ["/d/ab"]);
}

#[test]
fn regex_value_scan_handles_caret_caret_and_nested_negated_classes() {
    let index = index_of([
        dir("/d", 1),
        file("/d/ax", 1, 1),
        file("/d/^x", 1, 1),
        file("/d/]x", 1, 1),
    ]);
    assert!(Query::parse("(regex:[^^]x) foo").is_ok());
    assert!(Query::parse("(regex:[a[^]b]]x) foo").is_ok());
    assert_eq!(search(&index, "(regex:[^^]x OR zzz)"), ["/d/]x", "/d/ax"]);
}
