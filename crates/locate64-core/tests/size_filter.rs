use crate::common;
use common::*;
use locate64_core::{Index, Query};

const K: u64 = 1024;
const M: u64 = K * 1024;
const G: u64 = M * 1024;
const T: u64 = G * 1024;

fn tree() -> Index {
    index_of([
        dir("/r", 1),
        dir("/r/big", 1),
        file("/r/big/a.bin", 30 * G, 2),
        file("/r/big/b.bin", 5 * M, 2),
        dir("/r/mid", 1),
        file("/r/mid/c.bin", 20 * M, 2),
        dir("/r/tiny", 1),
        file("/r/tiny/d.txt", 500, 2),
        dir("/r/empty", 1),
        file("/r/f1k.bin", K, 2),
        file("/r/f2m.bin", 2 * M, 2),
        file("/r/zero.bin", 0, 2),
        link("/r/ln", 2),
    ])
}

fn run(q: &str) -> Vec<String> {
    paths(&tree().search(&Query::parse(q).unwrap()))
}

fn err(q: &str) -> (String, usize) {
    let e = Query::parse(q).unwrap_err();
    (e.message, e.position)
}

#[test]
fn type_dir_size_greater_than_matches_folders_by_folder_size() {
    // /r totals ~30G + 25M + 500 + 1K + 2M; /r/big = 30G + 5M.
    assert_eq!(run("type:dir size:>1G"), ["/r", "/r/big"]);
    assert_eq!(run("type:dir size:>10M"), ["/r", "/r/big", "/r/mid"]);
}

#[test]
fn type_dir_size_range_and_units() {
    assert_eq!(run("type:dir size:10M..50M"), ["/r/mid"]);
    assert_eq!(run("type:dir size:30G..31G"), ["/r", "/r/big"]);
    assert_eq!(run("type:dir size:5M..5M"), Vec::<String>::new());
    assert_eq!(run("type:dir size:30G..1T"), ["/r", "/r/big"]);
}

#[test]
fn units_are_binary_and_case_insensitive() {
    let idx = index_of([
        dir("/r", 1),
        file("/r/k", K, 1),
        file("/r/m", M, 1),
        file("/r/g", G, 1),
        file("/r/t", T, 1),
        file("/r/b", 7, 1),
    ]);
    let q = |s: &str| paths(&idx.search(&Query::parse(s).unwrap()));
    assert_eq!(q("size:1K"), ["/r/k"]);
    assert_eq!(q("size:1m"), ["/r/m"]);
    assert_eq!(q("size:1G"), ["/r/g"]);
    assert_eq!(q("size:1T"), ["/r/t"]);
    assert_eq!(q("size:7"), ["/r/b"]);
    assert_eq!(q("size:>=1G"), ["/r/g", "/r/t"]);
    assert_eq!(q("size:<=1K"), ["/r/b", "/r/k"]);
    assert_eq!(q("size:<1K"), ["/r/b"]);
}

#[test]
fn type_dir_size_less_than_finds_empty_and_near_empty_folders() {
    assert_eq!(run("type:dir size:<1K"), ["/r/empty", "/r/tiny"]);
    assert_eq!(run("type:dir size:0"), ["/r/empty"]);
}

#[test]
fn size_without_type_dir_matches_files_only() {
    assert_eq!(run("size:>1G"), ["/r/big/a.bin"]);
    assert_eq!(run("size:<1K"), ["/r/tiny/d.txt", "/r/zero.bin"]);
    // Neither folders nor symlinks appear.
    assert!(
        run("size:>=0")
            .iter()
            .all(|p| !["/r", "/r/big", "/r/ln"].contains(&p.as_str()))
    );
}

#[test]
fn type_file_size_and_type_link_size() {
    assert_eq!(run("type:file size:>1G"), ["/r/big/a.bin"]);
    assert_eq!(run("type:link size:>=0"), Vec::<String>::new());
}

#[test]
fn size_scope_follows_a_positive_type_dir_in_the_same_and_or_enclosing_groups() {
    // Group inside the AND inherits folder scope.
    assert_eq!(
        run("type:dir (size:>1G OR mid)"),
        // /r/mid is an exact name match, so Ranked order puts it first.
        ["/r/mid", "/r", "/r/big"]
    );
    // type:dir inside a group still scopes its siblings.
    assert_eq!(run("(type:dir size:>1G)"), ["/r", "/r/big"]);
    // Negation inside the scope inherits it.
    assert_eq!(run("type:dir -size:>1M"), ["/r/empty", "/r/tiny"]);
}

#[test]
fn or_alternatives_are_scoped_independently() {
    // The second alternative has no type:dir, so its size: is files-only.
    assert_eq!(
        run("(type:dir size:>1G) OR (size:>10M)"),
        ["/r", "/r/big", "/r/big/a.bin", "/r/mid/c.bin"]
    );
    // type:dir in one alternative does not leak into a sibling alternative.
    assert_eq!(run("type:dir OR size:>1G"), run("type:dir OR (size:>1G)"));
    assert!(run("type:dir OR size:>1G").contains(&"/r/big/a.bin".to_string()));
    assert!(!run("size:>1G OR type:link").contains(&"/r/big".to_string()));
}

#[test]
fn negated_type_dir_does_not_scope_size_to_folders() {
    assert_eq!(run("-type:dir size:>1G"), ["/r/big/a.bin"]);
    // A negated whole: everything except big folders (files and links included).
    let all = run("-(type:dir size:>1G)");
    assert!(!all.contains(&"/r/big".to_string()));
    assert!(all.contains(&"/r/mid".to_string()));
    assert!(all.contains(&"/r/big/a.bin".to_string()));
}

#[test]
fn modifier_name_and_value_are_case_insensitive() {
    assert_eq!(run("TYPE:DIR Size:10m..50m"), ["/r/mid"]);
}

#[test]
fn malformed_sizes_are_parse_errors_with_positions() {
    assert_eq!(err("a size:").1, "a size:".len());
    assert_eq!(err("a size:abc").1, "a size:".len());
    assert_eq!(err("a size:>").1, "a size:>".len());
    assert_eq!(err("a size:>1X").1, "a size:>".len());
    assert_eq!(err("a size:1..").1, "a size:1..".len());
    assert_eq!(err("a size:..5").1, "a size:".len());
    assert_eq!(err("a size:5M..1M").1, "a size:".len());
    assert_eq!(err("a size:>1..2").1, "a size:".len());
    assert_eq!(err("a size:1G..x").1, "a size:1G..".len());
    assert_eq!(err("size:99999999999T").1, "size:".len());
    assert!(err("size:-1").0.contains("size"));
}

#[test]
fn only_k_m_g_t_units_exist() {
    for bad in ["1GB", "1KB", "1KiB", "7b", "1P"] {
        let q = format!("a size:{bad}");
        assert_eq!(err(&q).1, "a size:".len(), "{bad}");
    }
    assert_eq!(err("a size:1M..2GB").1, "a size:1M..".len());
}

#[test]
fn quoted_values_report_positions_inside_the_quotes() {
    assert_eq!(err("size:\"1X\"").1, "size:\"".len());
    assert_eq!(err("type:\"x\"").1, "type:\"".len());
}

#[test]
fn type_dir_inside_a_group_with_other_operands_scopes_size_to_folders() {
    assert_eq!(run("(type:dir big) size:>1G"), ["/r/big"]);
    assert_eq!(run("((type:dir big)) size:>1G"), ["/r/big"]);
}
