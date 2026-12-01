use crate::common;
use common::*;
use locate64_core::{Entry, Hit, Index, Query, RuleSet};

fn tree(changed_size: u64) -> Vec<Entry> {
    vec![
        dir("/r", 1),
        dir("/r/a", 1),
        dir("/r/a/deep", 1),
        file("/r/a/deep/f.bin", changed_size, 2),
        file("/r/a/g.bin", 4000, 2),
        dir("/r/b", 1),
        file("/r/b/h.bin", 7, 2),
        file("/r/z.bin", 5, 2),
    ]
}

fn totals(index: &Index) -> Vec<(String, Option<u64>, Option<u64>)> {
    index
        .search(&Query::parse("type:dir").unwrap())
        .iter()
        .map(|h: &Hit| {
            (
                h.published_path().to_string(),
                h.folder_size(),
                h.entry_count(),
            )
        })
        .collect()
}

#[test]
fn loading_the_same_export_twice_gives_identical_totals() {
    let idx = Index::load(bytes_of_version(tree(100), 1)).unwrap();
    let export = idx
        .filtered_index_bytes(&RuleSet::new().allow("/r").unwrap())
        .unwrap();
    let first = Index::load(&export).unwrap();
    let second = Index::load(&export).unwrap();
    assert_eq!(totals(&first), totals(&second));
    let root = totals(&first).into_iter().find(|t| t.0 == "/r").unwrap();
    assert_eq!((root.1, root.2), (Some(100 + 4000 + 7 + 5), Some(7)));
}

#[test]
fn serialized_index_and_export_carry_no_ancestor_totals() {
    let a = bytes_of_version(tree(100), 1);
    let b = bytes_of_version(tree(200), 1);
    assert_eq!(a.len(), b.len());
    // Assumes the size column is fixed-width little-endian u64 (as the format
    // is today): 100 -> 200 changes exactly one low byte, and each stored
    // ancestor total would add at least one more. A future format change that
    // alters this width is not itself a regression.
    let differing = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    assert_eq!(differing, 1, "serialized Index bytes differ");
    // The same holds for a Rule-set Export.
    let rules = RuleSet::new().allow("/r").unwrap();
    let ea = Index::load(&a)
        .unwrap()
        .filtered_index_bytes(&rules)
        .unwrap();
    let eb = Index::load(&b)
        .unwrap()
        .filtered_index_bytes(&rules)
        .unwrap();
    assert_eq!(ea.len(), eb.len());
    let differing = ea.iter().zip(&eb).filter(|(x, y)| x != y).count();
    assert_eq!(differing, 1, "Export bytes differ");
}

#[test]
fn a_new_index_version_changes_only_the_ancestors_of_the_changed_file() {
    let v1 = Index::load(bytes_of_version(tree(100), 1)).unwrap();
    let v2 = Index::load(bytes_of_version(tree(200), 2)).unwrap();
    let t1 = totals(&v1);
    let t2 = totals(&v2);
    assert_eq!(t1.len(), 4);
    assert_eq!(t1.len(), t2.len());
    for ((p, s1, c1), (p2, s2, c2)) in t1.iter().zip(&t2) {
        assert_eq!(p, p2);
        assert_eq!(c1, c2, "{p}");
        let ancestor = ["/r", "/r/a", "/r/a/deep"].contains(&p.as_str());
        assert_eq!(*s2, s1.map(|s| if ancestor { s + 100 } else { s }), "{p}");
    }
}
