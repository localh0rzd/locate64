//! Streaming evaluation of a search: Hits in batches as found, a limit that
//! marks the result capped, and a cancellation token that stops the scan.
use crate::common;
use common::*;
use locate64_core::{Databases, Query, SearchContext, SearchOptions};
use std::sync::atomic::{AtomicBool, Ordering};

const CTX: SearchContext = SearchContext { now: 1_000_000 };

fn many(prefix: &str, n: usize) -> Vec<locate64_core::Entry> {
    let mut v = vec![dir(&format!("/{prefix}"), 1)];
    v.extend((0..n).map(|i| file(&format!("/{prefix}/f{i:06}.dat"), i as u64, 2)));
    v
}

fn two(n: usize) -> Databases {
    Databases::new()
        .with_index("a", index_of(many("a", n)))
        .with_index("b", index_of(many("b", n / 2)))
}

fn stream(
    dbs: &Databases,
    query: &str,
    limit: Option<usize>,
    cancel: &AtomicBool,
) -> (Vec<String>, locate64_core::StreamOutcome) {
    let mut paths = Vec::new();
    let outcome = dbs
        .search_streaming(
            &Query::parse(query).unwrap(),
            &CTX,
            limit,
            cancel,
            &mut |b| {
                paths.extend(b.iter().map(|h| h.published_path().to_string()));
                true
            },
        )
        .unwrap();
    (paths, outcome)
}

#[test]
fn the_streamed_hits_are_the_hits_of_a_normal_search() {
    let dbs = two(1000);
    let (mut streamed, outcome) = stream(&dbs, "f*.dat", None, &AtomicBool::new(false));
    let mut expected = paths(
        &dbs.search(
            &Query::parse("f*.dat").unwrap(),
            &CTX,
            &SearchOptions::new(),
        )
        .unwrap()
        .hits,
    );
    streamed.sort();
    expected.sort();
    assert_eq!(streamed, expected);
    assert_eq!(outcome.total, 1500);
    assert!(!outcome.capped && !outcome.cancelled);
}

#[test]
fn a_limit_cuts_the_stream_and_marks_it_capped() {
    let dbs = two(1000);
    let (streamed, outcome) = stream(&dbs, "f*.dat", Some(100), &AtomicBool::new(false));
    assert_eq!(streamed.len(), 100);
    assert_eq!(outcome.total, 100);
    assert!(outcome.capped);
    assert!(!outcome.cancelled);
    // a limit equal to the number of Hits is not a cap
    let (streamed, outcome) = stream(&dbs, "f*.dat", Some(1500), &AtomicBool::new(false));
    assert_eq!(streamed.len(), 1500);
    assert!(!outcome.capped);
}

#[test]
fn a_token_set_beforehand_stops_the_scan_before_any_batch() {
    let dbs = two(100_000);
    let (streamed, outcome) = stream(&dbs, "f*.dat", None, &AtomicBool::new(true));
    assert!(streamed.is_empty());
    assert!(outcome.cancelled);
}

#[test]
fn a_sink_that_stops_ends_the_scan_as_cancelled() {
    let dbs = two(100_000);
    let mut batches = 0;
    let outcome = dbs
        .search_streaming(
            &Query::parse("f*.dat").unwrap(),
            &CTX,
            None,
            &AtomicBool::new(false),
            &mut |_| {
                batches += 1;
                false
            },
        )
        .unwrap();
    assert_eq!(batches, 1);
    assert!(outcome.cancelled);
}

#[test]
fn a_cancellable_search_gives_nothing_once_cancelled_and_the_same_hits_otherwise() {
    let dbs = two(1000);
    let q = Query::parse("f*.dat").unwrap();
    let options = SearchOptions::new();
    let flag = AtomicBool::new(false);
    let normal = dbs.search(&q, &CTX, &options).unwrap();
    let same = dbs
        .search_cancellable(&q, &CTX, &options, &flag)
        .unwrap()
        .unwrap();
    assert_eq!(paths(&same.hits), paths(&normal.hits));
    flag.store(true, Ordering::Relaxed);
    assert!(
        dbs.search_cancellable(&q, &CTX, &options, &flag)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_bad_query_is_an_error_before_any_streaming() {
    let dbs = two(10);
    let err = dbs.search_streaming(
        &Query::parse("db:nope").unwrap(),
        &CTX,
        None,
        &AtomicBool::new(false),
        &mut |_| true,
    );
    assert!(err.is_err());
}
