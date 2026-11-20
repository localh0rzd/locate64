use locate64_core::search_window::{compare_hits_by, sort_hits};
use locate64_core::{Direction, Hit, Order, SortKey, WireHit};
use serde_json::json;

fn hit(path: &str, size: u64, rank: &str) -> Hit {
    let wire: WireHit = serde_json::from_value(json!({
        "database": "m", "path": path, "type": "file", "size": size, "mtime": 1,
        "rank_class": rank
    }))
    .unwrap();
    Hit::from(wire)
}

#[test]
fn sorting_a_list_agrees_with_comparing_pairs() {
    let hits = vec![
        hit("/b/Zed.txt", 5, "substring"),
        hit("/a/apple.txt", 9, "exact"),
        hit("/c/Apple.txt", 1, "prefix"),
        hit("/a/zed.txt", 5, "substring"),
    ];
    for order in [
        Order::Ranked,
        Order::By(SortKey::Name, Direction::Ascending),
        Order::By(SortKey::Path, Direction::Descending),
        Order::By(SortKey::Size, Direction::Descending),
    ] {
        let mut sorted = hits.clone();
        sort_hits(order, &mut sorted);
        let mut expected = hits.clone();
        expected.sort_by(|a, b| compare_hits_by(order, a, b));
        let paths = |v: &[Hit]| {
            v.iter()
                .map(|h| h.published_path().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(paths(&sorted), paths(&expected), "{order:?}");
    }
}
