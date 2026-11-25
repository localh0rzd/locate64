//! Path matching gives the same Hits however the Query's AND operands are
//! written, and over deep paths and Roots with a trailing slash.
use crate::common;
use common::*;
use locate64_core::{Index, Query};

fn tree() -> Index {
    index_of([
        dir("/", 1),
        dir("/Photos", 1),
        file("/Photos/draft one.jpg", 5, 1),
        dir("/Photos/2020", 1),
        file("/Photos/2020/Draft two.jpg", 50, 1),
        file("/Photos/2020/final.png", 500, 1),
        dir("/Photos/2020/raw", 1),
        file("/Photos/2020/raw/draft three.jpg", 5000, 1),
        dir("/Docs", 1),
        file("/Docs/draft.txt", 5, 1),
        dir("/Docs/Photos", 1),
        file("/Docs/Photos/draft four.jpg", 5, 1),
        link("/Docs/Photos/draft-link", 1),
    ])
}

fn run(q: &str) -> Vec<String> {
    paths(&tree().search(&Query::parse(q).unwrap()))
}

#[test]
fn operand_order_does_not_change_hits_or_their_order() {
    let want = run("path:Photos draft ext:jpg type:file");
    assert_eq!(
        want,
        [
            "/Docs/Photos/draft four.jpg",
            "/Photos/2020/Draft two.jpg",
            "/Photos/2020/raw/draft three.jpg",
            "/Photos/draft one.jpg",
        ]
    );
    for q in [
        "type:file ext:jpg draft path:Photos",
        "ext:jpg path:Photos type:file draft",
        "draft type:file path:Photos ext:jpg",
    ] {
        assert_eq!(run(q), want, "{q}");
    }
}

#[test]
fn path_terms_and_negation_keep_their_meaning_when_reordered() {
    assert_eq!(
        run("/Photos/2020 -three draft"),
        ["/Photos/2020/Draft two.jpg"]
    );
    assert_eq!(
        run("-three draft /Photos/2020"),
        run("/Photos/2020 -three draft")
    );
    assert_eq!(
        run("/photos/ draft size:>10"),
        [
            "/Photos/2020/Draft two.jpg",
            "/Photos/2020/raw/draft three.jpg"
        ]
    );
    assert_eq!(
        run("size:>10 draft /photos/"),
        run("/photos/ draft size:>10")
    );
}

#[test]
fn deep_and_root_paths_match_as_whole_published_paths() {
    // A "/" Root: no doubled slash in any path.
    assert_eq!(
        run("path:/Docs/Photos/draft-link"),
        ["/Docs/Photos/draft-link"]
    );
    assert_eq!(
        run("/Photos/2020/raw/draft"),
        ["/Photos/2020/raw/draft three.jpg"]
    );
    assert!(run("//").is_empty());
}

#[test]
fn case_sensitive_path_terms_see_the_published_spelling() {
    assert_eq!(
        run("case:/Photos/2020/Draft"),
        ["/Photos/2020/Draft two.jpg"]
    );
    assert!(run("case:/photos/2020/Draft").is_empty());
}
