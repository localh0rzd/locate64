//! The texts every client shows for sizes, durations, Hit cells and the
//! thumbnail sizes: one implementation for the GUI and the browser.
use crate::common::*;
use locate64_core::{
    Query, THUMBNAIL_BUCKETS, duration_ms_text, duration_text, hit_flags_text, hit_type_text,
    size_text, thumbnail_bucket_for,
};

#[test]
fn sizes_read_in_1024_based_units() {
    assert_eq!(size_text(None), "");
    assert_eq!(size_text(Some(0)), "0 B");
    assert_eq!(size_text(Some(1023)), "1023 B");
    assert_eq!(size_text(Some(1536)), "1.5 KiB");
    assert_eq!(size_text(Some(5 * 1024 * 1024 * 1024)), "5.0 GiB");
}

#[test]
fn durations_read_in_tenths_of_a_second_then_minutes_and_hours() {
    assert_eq!(duration_ms_text(1500), "1.5 s");
    assert_eq!(duration_ms_text(59_940), "59.9 s");
    assert_eq!(duration_ms_text(125_000), "2 min 05 s");
    assert_eq!(duration_text(42), "42 s");
    assert_eq!(duration_text(3720), "1 h 02 min");
}

#[test]
fn a_hit_names_its_type_and_lists_its_flags() {
    let index = index_of([dir("/data", 1), file("/data/a.txt", 5, 2)]);
    let hits = index.search(&Query::parse("a").unwrap());
    let kind = |name: &str| hit_type_text(hits.iter().find(|h| h.name() == name).unwrap());
    assert_eq!(kind("data"), "folder");
    assert_eq!(kind("a.txt"), "file");
    assert_eq!(hit_flags_text(&hits[0]), "");
}

#[test]
fn a_thumbnail_size_maps_to_the_smallest_bucket_that_holds_it() {
    assert_eq!(THUMBNAIL_BUCKETS, [128, 256, 512]);
    for (wanted, bucket) in [
        (48, 128),
        (128, 128),
        (129, 256),
        (256, 256),
        (257, 512),
        (9999, 512),
    ] {
        assert_eq!(thumbnail_bucket_for(wanted), bucket, "{wanted}");
    }
}
