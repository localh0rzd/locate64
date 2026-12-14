//! Events that wait for the UI thread while it is busy (native-ui-overhaul/19): the Hits a Server
//! streamed meanwhile are put together before the window looks at them.

use locate64_core::search_window::{SearchWindowEvent as Ev, SourceId};
use locate64_core::{Hit, Index, Query};
use locate64_gui::inbox::Inbox;

fn hits(names: &[&str]) -> Vec<Hit> {
    use locate64_core::{Entry, EntryKind, IndexBuilder};
    let mut builder = IndexBuilder::new();
    for n in names {
        builder.add(Entry {
            published_path: format!("/d/{n}"),
            kind: EntryKind::File,
            size: 1,
            mtime: 1,
            btime: None,
            flags: Default::default(),
        });
    }
    Index::load(builder.build().unwrap())
        .unwrap()
        .search(&Query::parse("f-").unwrap())
}

fn batch(generation: u64, source: &str, names: &[&str]) -> Ev {
    Ev::StreamBatchReceived {
        generation,
        source: SourceId::new(source),
        hits: hits(names),
    }
}

fn shape(events: &[Ev]) -> Vec<(String, usize)> {
    events
        .iter()
        .map(|e| match e {
            Ev::StreamBatchReceived {
                generation,
                source,
                hits,
            } => (
                format!("batch {generation} {}", source.as_str()),
                hits.len(),
            ),
            other => (format!("{other:?}"), 0),
        })
        .collect()
}

#[test]
fn only_the_first_event_of_a_wait_asks_for_a_wake_up() {
    let inbox = Inbox::default();
    assert!(inbox.push(batch(1, "s", &["f-a"])));
    assert!(!inbox.push(batch(1, "s", &["f-b"])));
    assert!(!inbox.take().is_empty());
    // taken: the next one wakes the UI thread again
    assert!(inbox.push(batch(1, "s", &["f-c"])));
}

#[test]
fn batches_of_one_stream_that_wait_become_one_batch_in_order() {
    let inbox = Inbox::default();
    for names in [&["f-a", "f-b"][..], &["f-c"], &["f-d", "f-e", "f-f"]] {
        inbox.push(batch(1, "s", names));
    }
    let events = inbox.take();
    assert_eq!(shape(&events), [("batch 1 s".to_string(), 6)]);
    let Ev::StreamBatchReceived { hits, .. } = &events[0] else {
        panic!("a batch")
    };
    let names: Vec<&str> = hits.iter().map(|h| h.name()).collect();
    assert_eq!(names, ["f-a", "f-b", "f-c", "f-d", "f-e", "f-f"]);
}

#[test]
fn other_events_keep_their_place_and_batches_of_other_streams_stay_apart() {
    let inbox = Inbox::default();
    inbox.push(batch(1, "s", &["f-a"]));
    inbox.push(batch(1, "t", &["f-b"]));
    inbox.push(batch(1, "t", &["f-c"]));
    inbox.push(Ev::StreamCancelRequested);
    inbox.push(batch(1, "t", &["f-d"]));
    inbox.push(batch(2, "t", &["f-e"]));
    let events = inbox.take();
    let shape = shape(&events);
    assert_eq!(
        shape,
        [
            ("batch 1 s".to_string(), 1),
            ("batch 1 t".to_string(), 2),
            ("StreamCancelRequested".to_string(), 0),
            ("batch 1 t".to_string(), 1),
            ("batch 2 t".to_string(), 1),
        ]
    );
}

#[test]
fn two_servers_streaming_at_once_still_come_out_as_one_batch_each() {
    let inbox = Inbox::default();
    for (source, name) in [
        ("s", "f-a"),
        ("t", "f-b"),
        ("s", "f-c"),
        ("t", "f-d"),
        ("s", "f-e"),
    ] {
        inbox.push(batch(1, source, &[name]));
    }
    let events = inbox.take();
    assert_eq!(
        shape(&events),
        [("batch 1 s".to_string(), 3), ("batch 1 t".to_string(), 2)]
    );
    let Ev::StreamBatchReceived { hits, .. } = &events[0] else {
        panic!("a batch")
    };
    let names: Vec<&str> = hits.iter().map(|h| h.name()).collect();
    assert_eq!(names, ["f-a", "f-c", "f-e"]);
}

#[test]
fn the_first_answer_after_a_quiet_time_is_looked_at_at_once_and_a_fast_stream_is_paced() {
    use locate64_gui::inbox::wait_before_drain;
    use std::time::{Duration, Instant};
    let pace = Duration::from_millis(60);
    let now = Instant::now();
    assert_eq!(wait_before_drain(None, now, pace), Duration::ZERO);
    let long_ago = now.checked_sub(Duration::from_secs(5));
    assert_eq!(wait_before_drain(long_ago, now, pace), Duration::ZERO);
    let just_now = now.checked_sub(Duration::from_millis(10));
    assert_eq!(
        wait_before_drain(just_now, now, pace),
        Duration::from_millis(50)
    );
    assert_eq!(wait_before_drain(Some(now), now, pace), pace);
}
