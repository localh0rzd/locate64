use crate::common;
use common::*;
use locate64_core::{Hit, Query, SearchContext, WireHit};

const CTX: SearchContext = SearchContext { now: 1_000_000 };

fn hits(q: &str) -> Vec<Hit> {
    let mut f = file("/d/a.txt", 42, 7);
    f.btime = Some(3);
    f.flags.hidden = true;
    let index = index_of(vec![dir("/d", 1), f, file("/d/b.txt", 5, 1)]).with_database("home");
    index.search_with(&Query::parse(q).unwrap(), &CTX)
}

fn round_trip(h: &Hit) -> Hit {
    let text = serde_json::to_string(&h.json_view()).unwrap();
    serde_json::from_str::<WireHit>(&text).unwrap().into()
}

#[test]
fn a_file_hit_survives_the_json_the_server_sends() {
    let h = hits("a.txt").remove(0);
    assert_eq!(round_trip(&h), h);
}

#[test]
fn a_directory_hit_keeps_its_folder_totals() {
    let h = hits("d").into_iter().find(|h| h.name() == "d").unwrap();
    assert_eq!(h.folder_size(), Some(47));
    assert_eq!(round_trip(&h), h);
}

fn wire(kind: &str, rank: &str) -> String {
    format!(
        r#"{{"database":null,"path":"/a","type":"{kind}","flags":{{"hidden":false,"system":false,"readonly":false,"symlink":false}},
        "size":1,"folder_size":null,"entry_count":null,"mtime":0,"btime":null,"rank_class":"{rank}"}}"#
    )
}

#[test]
fn an_unknown_type_or_rank_class_is_rejected_not_defaulted() {
    assert!(serde_json::from_str::<WireHit>(&wire("file", "exact")).is_ok());
    assert!(serde_json::from_str::<WireHit>(&wire("socket", "exact")).is_err());
    assert!(serde_json::from_str::<WireHit>(&wire("file", "fuzzy")).is_err());
}
