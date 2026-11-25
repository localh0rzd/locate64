use crate::common;
use common::*;
use locate64_core::{Entry, Index, Query, SearchContext};

fn tree() -> Index {
    index_of([
        dir("/srv", 1),
        dir("/srv/media", 1),
        file("/srv/media/a.mkv", 1, 1),
        file("/srv/media/B.MP4", 1, 1),
        file("/srv/media/c.Mkv.part", 1, 1),
        file("/srv/media/.mkv", 1, 1),
        file("/srv/media/noext", 1, 1),
        dir("/srv/media/x.mkv", 1),
        dir("/srv/media-old", 1),
        file("/srv/media-old/d.mkv", 1, 1),
        dir("/srv/Backup", 1),
        file("/srv/Backup/media.txt", 1, 1),
        link("/srv/lnk", 1),
    ])
}

fn run(q: &str) -> Vec<String> {
    paths(&tree().search(&Query::parse(q).unwrap()))
}

fn err(q: &str) -> (String, usize) {
    let e = Query::parse(q).unwrap_err();
    (e.message, e.position)
}

// --- path: ---

#[test]
fn absolute_path_restricts_to_the_subtree_including_its_root() {
    assert_eq!(
        run("path:/srv/media"),
        [
            "/srv/media",
            "/srv/media/.mkv",
            "/srv/media/B.MP4",
            "/srv/media/a.mkv",
            "/srv/media/c.Mkv.part",
            "/srv/media/noext",
            "/srv/media/x.mkv",
        ]
    );
    // A trailing slash and case differences make no difference.
    assert_eq!(run("path:/SRV/media/").len(), 7);
}

#[test]
fn relative_path_is_a_substring_of_the_path() {
    assert_eq!(
        run("path:media-old"),
        ["/srv/media-old", "/srv/media-old/d.mkv"]
    );
    assert_eq!(run("path:backup/med"), ["/srv/Backup/media.txt"]);
}

#[test]
fn path_combines_with_terms_negation_and_or() {
    assert_eq!(run("path:/srv/media mkv type:file").len(), 3);
    assert_eq!(run("mkv -path:/srv/media"), ["/srv/media-old/d.mkv"]);
    assert_eq!(run("path:backup OR noext").len(), 3);
}

#[test]
fn quoted_path_value_may_contain_spaces() {
    let idx = index_of([dir("/a b", 1), file("/a b/c", 1, 1), file("/a", 1, 1)]);
    let hits = idx.search(&Query::parse("path:\"/a b\"").unwrap());
    assert_eq!(paths(&hits), ["/a b", "/a b/c"]);
}

// --- ext: ---

#[test]
fn ext_matches_one_or_a_list_case_insensitively() {
    assert_eq!(
        run("ext:mkv"),
        [
            "/srv/media/a.mkv",
            "/srv/media/x.mkv",
            "/srv/media-old/d.mkv"
        ]
    );
    assert_eq!(run("ext:MKV,mp4 type:file").len(), 3);
    assert_eq!(run("ext:.mp4"), ["/srv/media/B.MP4"]);
}

#[test]
fn ext_is_the_last_dot_suffix_and_dotfiles_have_none() {
    assert_eq!(run("ext:part"), ["/srv/media/c.Mkv.part"]);
    assert!(!run("ext:mkv").contains(&"/srv/media/.mkv".to_string()));
}

#[test]
fn bad_ext_values_are_errors_with_positions() {
    assert_eq!(err("a ext:mkv,,mp4").1, "a ext:mkv,".len());
    assert_eq!(err("ext:mkv,").1, "ext:mkv,".len());
    assert_eq!(err("ext:.").1, "ext:".len());
}

// --- type: / size: keep working alongside ---

#[test]
fn type_link_returns_only_links() {
    assert_eq!(run("type:link"), ["/srv/lnk"]);
}

// --- modified: / created: ---

const Y2024: i64 = 1_704_067_200; // 2024-01-01T00:00:00Z
const MAR1: i64 = 1_709_251_200;
const MAR15: i64 = 1_710_460_800;
const APR1: i64 = 1_711_929_600;
const JUL1: i64 = 1_719_792_000;
const Y2025: i64 = 1_735_689_600;
const DAY: i64 = 86_400;
const NOW: i64 = Y2025; // the injected "now"

fn dated(name: &str, mtime: i64, btime: Option<i64>) -> Entry {
    let mut e = file(&format!("/d/{name}"), 1, mtime);
    e.btime = btime;
    e
}

fn times() -> Index {
    index_of([
        dated("y23_last", Y2024 - 1, Some(Y2024 - 1)),
        dated("y24_first", Y2024, Some(Y2024)),
        dated("mar1", MAR1, None),
        dated("mar15", MAR15, Some(MAR15)),
        dated("mar31_last", APR1 - 1, None),
        dated("apr1", APR1, None),
        dated("jun30_last", JUL1 - 1, None),
        dated("jul1", JUL1, None),
        dated("y25_first", Y2025, Some(Y2025)),
        dated("ago_6d", NOW - 6 * DAY, None),
        dated("ago_7d", NOW - 7 * DAY, None),
        dated("ago_8d", NOW - 8 * DAY, None),
        dated("ago_13d", NOW - 13 * DAY, None),
        dated("ago_14d", NOW - 14 * DAY, None),
        dated("ago_20d", NOW - 20 * DAY, None),
    ])
}

fn at(q: &str) -> Vec<String> {
    let ctx = SearchContext { now: NOW };
    let hits = times().search_with(&Query::parse(q).unwrap(), &ctx);
    let mut names: Vec<String> = hits.iter().map(|h| h.name().to_string()).collect();
    names.sort();
    names
}

#[test]
fn a_year_matches_that_utc_calendar_year() {
    let got = at("modified:2024");
    assert!(got.contains(&"y24_first".to_string()));
    assert!(got.contains(&"jul1".to_string()));
    assert!(!got.contains(&"y23_last".to_string()));
    assert!(!got.contains(&"y25_first".to_string()));
}

#[test]
fn a_month_and_a_day_match_whole_periods() {
    assert_eq!(at("modified:2024-03"), ["mar1", "mar15", "mar31_last"]);
    assert_eq!(at("modified:2024-03-15"), ["mar15"]);
}

#[test]
fn ranges_include_the_whole_of_both_end_periods() {
    assert_eq!(
        at("modified:2024-03..2024-06"),
        ["apr1", "jun30_last", "mar1", "mar15", "mar31_last"]
    );
    assert_eq!(at("modified:2024-03-15..2024-03-15"), ["mar15"]);
}

#[test]
fn comparison_operators_on_dates_compare_whole_periods() {
    // `>` means after the period ends, `<` before it starts.
    assert_eq!(at("modified:>2024-06 modified:<2024-07-02"), ["jul1"]);
    assert_eq!(
        at("modified:>=2024-06 modified:<2024-07-02"),
        ["jul1", "jun30_last"]
    );
    assert_eq!(at("modified:<2024-01-01"), ["y23_last"]);
    assert_eq!(
        at("modified:<=2023 modified:>2023-12-31"),
        Vec::<String>::new()
    );
    assert_eq!(at("modified:<=2023"), ["y23_last"]);
}

#[test]
fn relative_values_look_back_from_the_injected_now() {
    // `7d` is "within the last 7 days", inclusive.
    assert_eq!(at("modified:7d"), ["ago_6d", "ago_7d", "y25_first"]);
    assert_eq!(at("modified:<7d"), ["ago_6d", "y25_first"]);
    assert_eq!(at("modified:<=7d"), ["ago_6d", "ago_7d", "y25_first"]);
    assert_eq!(at("modified:>14d modified:>=2024-12"), ["ago_20d"]);
    assert_eq!(
        at("modified:<2w modified:>=2024-12"),
        ["ago_13d", "ago_6d", "ago_7d", "ago_8d", "y25_first"]
    );
    assert_eq!(at("modified:12h"), ["y25_first"]);
}

#[test]
fn relative_ranges_run_oldest_to_newest() {
    assert_eq!(
        at("modified:14d..7d"),
        ["ago_13d", "ago_14d", "ago_7d", "ago_8d"]
    );
}

#[test]
fn created_excludes_entries_without_a_birth_time() {
    assert_eq!(at("created:2024"), ["mar15", "y24_first"]);
    assert_eq!(at("created:>=2024-03"), ["mar15", "y25_first"]);
    // Without a birth time `created:` is simply false, so `-created:` includes those.
    assert!(at("-created:2024").contains(&"mar1".to_string()));
    assert!(!at("-created:2024").contains(&"mar15".to_string()));
}

#[test]
fn modified_works_on_directories_and_links_and_combines_with_or() {
    let idx = index_of([dir("/a", 10), link("/l", 20), file("/f", 1, 30)]);
    let ctx = SearchContext { now: 100 };
    let run = |q: &str| paths(&idx.search_with(&Query::parse(q).unwrap(), &ctx));
    assert_eq!(
        run("modified:<=1970-01-02 type:dir OR type:link"),
        ["/a", "/l"]
    );
}

#[test]
fn bad_dates_are_errors_with_positions() {
    assert_eq!(err("modified:2024-13").1, "modified:".len());
    assert_eq!(err("a modified:2023-02-29").1, "a modified:".len());
    assert_eq!(err("modified:2024-3").1, "modified:".len());
    assert_eq!(err("created:yesterday").1, "created:".len());
    assert_eq!(err("modified:>").1, "modified:>".len());
    assert_eq!(err("modified:5x").1, "modified:".len());
    assert_eq!(
        err("modified:2024-01..2024-xx").1,
        "modified:2024-01..".len()
    );
    assert_eq!(err("modified:2024-06..2024-03").1, "modified:".len());
    assert_eq!(err("modified:2024..").1, "modified:2024..".len());
}

#[test]
fn search_without_a_context_uses_the_system_clock() {
    let idx = index_of([file("/old", 1, 1)]);
    assert!(idx.search(&Query::parse("modified:7d").unwrap()).is_empty());
    assert_eq!(idx.search(&Query::parse("modified:>7d").unwrap()).len(), 1);
}

#[test]
fn leap_days_are_validated() {
    assert_eq!(at("modified:2024-02-29"), Vec::<String>::new());
    let idx = index_of([dated_file("/leap", 1_709_164_800 + 86_399)]);
    let ctx = SearchContext { now: 0 };
    let n = |q: &str| idx.search_with(&Query::parse(q).unwrap(), &ctx).len();
    assert_eq!(n("modified:2024-02-29"), 1);
    assert_eq!(n("modified:2024-02"), 1);
    assert_eq!(n("modified:2000-02-29"), 0);
    assert_eq!(err("modified:1900-02-29").1, "modified:".len());
}

fn dated_file(path: &str, mtime: i64) -> Entry {
    file(path, 1, mtime)
}

#[test]
fn december_ends_at_the_last_second_of_the_31st() {
    let idx = index_of([
        dated_file("/in", 1_735_689_599),
        dated_file("/out", 1_735_689_600),
        dated_file("/before", 1_733_011_199),
    ]);
    let ctx = SearchContext { now: 0 };
    let got = paths(&idx.search_with(&Query::parse("modified:2024-12").unwrap(), &ctx));
    assert_eq!(got, ["/in"]);
}

#[test]
fn ext_can_be_negated_and_used_in_or() {
    assert_eq!(
        run("type:file -ext:mkv,mp4 path:/srv/media/"),
        [
            "/srv/media/.mkv",
            "/srv/media/c.Mkv.part",
            "/srv/media/noext"
        ]
    );
    assert_eq!(run("ext:part OR ext:mp4 type:file").len(), 2);
}
