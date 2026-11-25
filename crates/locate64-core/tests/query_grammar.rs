use crate::common;
use common::*;
use locate64_core::{Expr, Index, ModifierName, Query, TermKind};

fn tree() -> Index {
    index_of([
        dir("/data", 1),
        file("/data/a.mkv", 1, 1),
        file("/data/foo.mkv.part", 1, 1),
        file("/data/sample.mkv", 1, 1),
        file("/data/b.jpg", 1, 1),
        file("/data/c.png", 1, 1),
        file("/data/c-thumb.png", 1, 1),
        file("/data/my file.txt", 1, 1),
        file("/data/a (1).txt", 1, 1),
        file("/data/x-OR-y.txt", 1, 1),
        file("/data/-dash.txt", 1, 1),
        dir("/data/photos", 1),
        dir("/data/photos/2024", 1),
        file("/data/photos/2024/beach.jpg", 1, 1),
        dir("/data/photos/2023", 1),
        file("/data/photos/2023/beach.jpg", 1, 1),
    ])
}

fn run(q: &str) -> Vec<String> {
    paths(&tree().search(&Query::parse(q).unwrap()))
}

fn names(q: &str) -> Vec<String> {
    run(q)
        .into_iter()
        .map(|p| p.rsplit('/').next().unwrap().to_string())
        .collect()
}

fn err(q: &str) -> (String, usize) {
    let e = Query::parse(q).unwrap_err();
    (e.message, e.position)
}

#[test]
fn bare_term_is_a_case_insensitive_name_substring() {
    assert_eq!(names("SAMPLE"), ["sample.mkv"]);
    assert_eq!(names("photos"), ["photos"]);
}

#[test]
fn glob_matches_whole_names_only() {
    assert_eq!(names("*.mkv"), ["a.mkv", "sample.mkv"]);
    assert_eq!(names("?.png"), ["c.png"]);
    assert_eq!(names("*.MKV*"), ["a.mkv", "foo.mkv.part", "sample.mkv"]);
}

#[test]
fn term_with_separator_matches_the_full_published_path() {
    assert_eq!(
        run("photos/2024"),
        ["/data/photos/2024", "/data/photos/2024/beach.jpg"]
    );
    assert_eq!(run("PHOTOS/2023/beach"), ["/data/photos/2023/beach.jpg"]);
    assert_eq!(
        run("/data/photos/*/beach.jpg"),
        ["/data/photos/2023/beach.jpg", "/data/photos/2024/beach.jpg"]
    );
}

#[test]
fn terms_are_anded_and_dash_negates() {
    assert_eq!(names("beach jpg 2024/"), ["beach.jpg"]);
    assert_eq!(names("*.mkv -sample"), ["a.mkv"]);
    assert!(!names("-dash").contains(&"-dash.txt".to_string()));
    assert!(names("-dash").contains(&"a.mkv".to_string()));
    assert_eq!(names("type:file -type:file"), Vec::<String>::new());
}

#[test]
fn or_and_nested_parentheses() {
    assert_eq!(
        names("(*.jpg OR *.png) -thumb -photos/"),
        ["b.jpg", "c.png"]
    );
    assert_eq!(
        names("a.mkv OR b.jpg OR c.png"),
        ["a.mkv", "b.jpg", "c.png"]
    );
    assert_eq!(
        names("sample OR b.jpg c.png"),
        ["sample.mkv"],
        "AND binds tighter than OR"
    );
    assert_eq!(
        names("((a.mkv OR (b.jpg)) OR ((c.png)))"),
        ["a.mkv", "b.jpg", "c.png"]
    );
    assert_eq!(
        names("-(*.mkv OR *.jpg OR *.png) type:file x- -dash"),
        ["x-OR-y.txt"]
    );
}

#[test]
fn quoted_terms_are_literal() {
    assert_eq!(names("\"my file\""), ["my file.txt"]);
    assert_eq!(names("\"a (1)\""), ["a (1).txt"]);
    assert_eq!(names("\"x-OR-y\""), ["x-OR-y.txt"]);
    assert_eq!(names("-\"my file\" my"), Vec::<String>::new());
    assert_eq!(
        names("\"*.mkv\""),
        Vec::<String>::new(),
        "no glob inside quotes"
    );
    assert_eq!(
        run("\"photos/2023\""),
        ["/data/photos/2023", "/data/photos/2023/beach.jpg"]
    );
    assert_eq!(names("\"OR\""), ["x-OR-y.txt"]);
}

#[test]
fn keywords_and_modifier_names_ignore_case() {
    assert_eq!(names("a.mkv or b.jpg"), names("a.mkv OR b.jpg"));
    assert_eq!(names("a.mkv Or b.jpg").len(), 2);
    assert_eq!(run("Type:DIR"), run("type:dir"));
    assert_eq!(run("TYPE:Dir").len(), 4);
}

#[test]
fn awkward_dashes_and_words() {
    assert_eq!(
        names("-"),
        ["-dash.txt", "c-thumb.png", "x-OR-y.txt"],
        "a lone dash is a term"
    );
    assert_eq!(names("a-b"), Vec::<String>::new());
    assert_eq!(names("- a"), ["-dash.txt"], "dash then space: lone term");
    assert_eq!(names("(a -)"), ["-dash.txt"]);
    assert!(Query::parse("").unwrap().expr().is_none());
    assert_eq!(run("   ").len(), tree().len());
}

#[test]
fn ast_gives_byte_ranges_for_terms_and_modifiers() {
    //          0         1         2         3
    //          0123456789012345678901234567890123456
    let src = "é*.mkv -\"my f\" type:dir (a OR b)";
    let q = Query::parse(src).unwrap();
    let Some(Expr::And {
        operands: items,
        range: whole,
    }) = q.expr()
    else {
        panic!("expected And, got {:?}", q.expr())
    };
    assert_eq!(whole.clone(), 0..src.len());
    assert_eq!(items.len(), 4);

    let Expr::Term(t) = &items[0] else { panic!() };
    assert_eq!(t.text(), "é*.mkv");
    assert_eq!(t.kind(), TermKind::Glob);
    assert_eq!(&src[t.range()], "é*.mkv");

    let Expr::Not {
        operand: inner,
        range: r,
    } = &items[1]
    else {
        panic!()
    };
    assert_eq!(&src[r.clone()], "-\"my f\"");
    let Expr::Term(t) = &**inner else { panic!() };
    assert!(t.is_quoted());
    assert_eq!(t.text(), "my f");
    assert_eq!(&src[t.range()], "\"my f\"");

    let Expr::Modifier(m) = &items[2] else {
        panic!()
    };
    assert_eq!(m.name(), ModifierName::Type);
    assert_eq!(m.value(), "dir");
    assert_eq!(&src[m.range()], "type:dir");
    assert_eq!(&src[m.name_range()], "type");
    assert_eq!(&src[m.value_range()], "dir");

    let Expr::Group { inner, range: r } = &items[3] else {
        panic!()
    };
    assert_eq!(&src[r.clone()], "(a OR b)");
    let Expr::Or {
        alternatives: alts,
        range: r,
    } = &**inner
    else {
        panic!()
    };
    assert_eq!(&src[r.clone()], "a OR b");
    assert_eq!(alts.len(), 2);
    assert_eq!(&src[alts[1].range()], "b");
}

#[test]
fn quoted_modifier_value_range_includes_quotes() {
    let src = "TYPE:\"dir\"";
    let q = Query::parse(src).unwrap();
    let Some(Expr::Modifier(m)) = q.expr() else {
        panic!()
    };
    assert_eq!(m.value(), "dir");
    assert_eq!(&src[m.value_range()], "\"dir\"");
    assert_eq!(&src[m.name_range()], "TYPE");
}

#[test]
fn path_terms_are_reported_as_such() {
    let q = Query::parse("a/b").unwrap();
    let Some(Expr::Term(t)) = q.expr() else {
        panic!()
    };
    assert_eq!(t.kind(), TermKind::Path);
}

#[test]
fn unbalanced_parentheses_report_their_position() {
    assert_eq!(err("a (b c").1, 2);
    assert_eq!(err("((a)").1, 0);
    assert_eq!(err("a b) c").1, 3);
    assert_eq!(err("(a))").1, 3);
    assert_eq!(err("()").1, 0);
    assert!(err("a (b c").0.contains("`(`"));
}

#[test]
fn dangling_or_reports_its_position() {
    assert_eq!(err("a OR").1, 2);
    assert_eq!(err("OR a").1, 0);
    assert_eq!(err("(a OR) b").1, 3);
    assert_eq!(err("a OR OR b").1, 2);
    assert!(err("a OR").0.contains("OR"));
}

#[test]
fn unknown_modifier_reports_its_position() {
    let (msg, pos) = err("é foo:bar");
    assert_eq!(pos, "é ".len());
    assert!(msg.contains("foo"));
    assert_eq!(err("(type:dir) bogus:x").1, "(type:dir) ".len());
}

#[test]
fn unterminated_quote_reports_the_opening_quote() {
    assert_eq!(err("a \"b c").1, 2);
    assert_eq!(err("-\"abc").1, 1);
    assert_eq!(err("type:\"dir").1, 5);
}

#[test]
fn modifier_without_value_or_with_bad_type_value_is_an_error() {
    assert_eq!(err("type: x").1, 5);
    assert_eq!(err("a type:banana").1, "a type:".len());
}

#[test]
fn db_and_source_modifiers_parse_and_need_a_value() {
    assert!(Query::parse("a db:home source:local").is_ok());
    assert_eq!(err("a db:").1, 5);
    assert_eq!(err("a Source: x").1, 9);
}

#[test]
fn drive_letter_prefix_is_a_term_not_a_modifier() {
    assert!(Query::parse("C:/x").is_ok());
}

#[test]
fn path_globs_never_cross_a_slash() {
    assert_eq!(run("/data/*.jpg"), ["/data/b.jpg"]);
    assert!(run("/data/*beach.jpg").is_empty());
    assert_eq!(run("/data/photos/*/beach.jpg").len(), 2);
    assert!(run("/data/photos?2024").is_empty());
}

#[test]
fn relative_path_globs_match_a_suffix_at_a_segment_boundary() {
    assert_eq!(run("photos/2024/*.jpg"), ["/data/photos/2024/beach.jpg"]);
    assert_eq!(run("photos/*/beach.jpg").len(), 2);
    assert!(
        run("hotos/2024/*.jpg").is_empty(),
        "must start at a segment"
    );
    assert_eq!(run("data/*.jpg"), ["/data/b.jpg"]);
}

#[test]
fn quotes_support_escaped_quote_and_backslash() {
    let index = index_of([
        dir("/d", 1),
        file("/d/say \"hi\" now.txt", 1, 1),
        file("/d/back\\slash.txt", 1, 1),
        file("/d/c\\d", 1, 1),
    ]);
    let q = |s: &str| paths(&index.search(&Query::parse(s).unwrap()));
    assert_eq!(q(r#""say \"hi\" now""#), ["/d/say \"hi\" now.txt"]);
    assert_eq!(q(r#""back\\slash""#), ["/d/back\\slash.txt"]);
    assert_eq!(q(r#""c\d""#), ["/d/c\\d"], "other backslashes are literal");
    let parsed = Query::parse(r#""a\"b""#).unwrap();
    let Some(Expr::Term(t)) = parsed.expr() else {
        panic!()
    };
    assert_eq!(t.text(), "a\"b");
    assert_eq!(t.range(), 0..6);
}

#[test]
fn empty_quotes_are_an_error() {
    assert_eq!(err("a \"\"").1, 2);
}

#[test]
fn closing_quote_must_be_followed_by_space_or_paren() {
    assert_eq!(err("\"a\"b").1, 3);
    assert_eq!(err("x \"a\"\"b\"").1, 5);
    assert_eq!(err("\"a\"(b)").1, 3);
    assert!(Query::parse("(\"a\") \"b\"").is_ok());
}

#[test]
fn open_paren_ends_a_bare_word() {
    assert_eq!(names("a.mkv OR(b.jpg c)"), names("a.mkv OR (b.jpg c)"));
    assert_eq!(names("a.mkv OR(b.jpg OR c.png)").len(), 3);
}

#[test]
fn unknown_modifier_error_hints_at_quoting() {
    assert!(err("foo:bar").0.contains("quote the term"));
}

#[test]
fn fold_off_is_a_query_wide_switch_like_a_bare_case() {
    assert!(Query::parse("cafe fold:off").unwrap().is_fold_off());
    assert!(Query::parse("FOLD:OFF").unwrap().is_fold_off());
    assert!(!Query::parse("cafe").unwrap().is_fold_off());
    assert_eq!(err("a fold:on"), ("`fold:` only accepts `off`".into(), 7));
    assert_eq!(err("a fold:").1, 7);
    assert!(err("a -fold:off").0.contains("whole Query"));
    assert!(err("a OR fold:off").0.contains("whole Query"));
}

#[test]
fn query_errors_carry_their_kind() {
    use locate64_core::QueryErrorKind as K;
    for (text, kind) in [
        ("(a", K::UnclosedParen),
        ("()", K::EmptyParens),
        ("\"a", K::UnterminatedQuote),
        ("size:abc", K::InvalidSize),
        ("modified:zzz", K::InvalidDate),
        ("regex:(", K::InvalidRegex),
        ("a OR", K::Other),
    ] {
        assert_eq!(Query::parse(text).unwrap_err().kind, kind, "{text}");
    }
}
