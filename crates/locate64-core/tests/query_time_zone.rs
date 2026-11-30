//! Calendar dates in `modified:` / `created:` count days in the Query time
//! zone (ADR 0013).
use crate::common::*;
use locate64_core::{Index, Query, QueryZone, SearchContext};

fn zone(name: &str) -> QueryZone {
    QueryZone::from_name(name).unwrap()
}

fn found(idx: &Index, q: &str, zone: QueryZone) -> Vec<String> {
    let ctx = SearchContext {
        now: 1_800_000_000,
        zone,
    };
    let mut names: Vec<String> = idx
        .search_with(&Query::parse(q).unwrap(), &ctx)
        .iter()
        .map(|h| h.name().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn a_day_in_tokyo_starts_nine_hours_before_the_utc_day() {
    let idx = index_of([
        file("/d/seen_as_15th_in_tokyo", 1, 1_699_999_980), // 2023-11-14 22:13Z = 07:13 JST
        file("/d/seen_as_16th_in_tokyo", 1, 1_700_062_200), // 2023-11-15 15:30Z = 00:30 JST
    ]);
    assert_eq!(
        found(&idx, "modified:2023-11-15", zone("Asia/Tokyo")),
        ["seen_as_15th_in_tokyo"]
    );
    assert_eq!(
        found(&idx, "modified:2023-11-15", QueryZone::UTC),
        ["seen_as_16th_in_tokyo"]
    );
}

#[test]
fn the_same_parsed_query_serves_different_zones() {
    let idx = index_of([file("/d/f", 1, 1_699_999_980)]);
    let q = Query::parse("modified:2023-11-14").unwrap();
    let n = |zone| {
        let ctx = SearchContext { now: 0, zone };
        idx.search_with(&q, &ctx).len()
    };
    assert_eq!(n(QueryZone::UTC), 1);
    assert_eq!(n(zone("Asia/Tokyo")), 0);
}

#[test]
fn a_range_across_a_daylight_saving_change_is_whole_local_days() {
    let idx = index_of([
        file("/d/before_start", 1, 1_709_247_599), // 2024-02-29 23:59:59 CET
        file("/d/at_start", 1, 1_709_247_600),     // 2024-03-01 00:00:00 CET
        file("/d/at_end", 1, 1_714_514_399),       // 2024-04-30 23:59:59 CEST
        file("/d/after_end", 1, 1_714_514_400),    // 2024-05-01 00:00:00 CEST
    ]);
    assert_eq!(
        found(&idx, "modified:2024-03..2024-04", zone("Europe/Berlin")),
        ["at_end", "at_start"]
    );
}

#[test]
fn a_day_whose_midnight_does_not_exist_starts_at_the_first_instant_that_does() {
    // Sao Paulo skipped 00:00-01:00 on 2018-11-04: the day starts at 01:00 (-02).
    let idx = index_of([
        file("/d/before", 1, 1_541_300_399),
        file("/d/first", 1, 1_541_300_400),
    ]);
    assert_eq!(
        found(&idx, "modified:2018-11-04", zone("America/Sao_Paulo")),
        ["first"]
    );
}

#[test]
fn zone_names_are_iana_rules_and_unknown_names_are_refused() {
    assert!(QueryZone::from_name("Europe/Berlin").is_some());
    assert!(QueryZone::from_name("UTC").is_some());
    assert!(QueryZone::from_name("Mars/Olympus_Mons").is_none());
    assert!(QueryZone::from_name("").is_none());
}

#[test]
fn relative_ages_ignore_the_zone() {
    let now = 1_800_000_000;
    let idx = index_of([file("/d/f", 1, now - 3600)]);
    let n = |zone| {
        let ctx = SearchContext { now, zone };
        idx.search_with(&Query::parse("modified:1d").unwrap(), &ctx)
            .len()
    };
    assert_eq!(n(zone("Asia/Tokyo")), n(QueryZone::UTC));
}
