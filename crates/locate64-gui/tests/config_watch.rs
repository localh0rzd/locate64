//! Watching the config file for changes made outside the Settings window.

use locate64_gui::config_watch::{ConfigPoller, watch};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

fn setup(initial: &str) -> (tempfile::TempDir, std::path::PathBuf, ConfigPoller) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, initial).unwrap();
    let poller = ConfigPoller::new(path.clone(), initial.to_string());
    (dir, path, poller)
}

#[test]
fn an_unchanged_file_reports_nothing() {
    let (_dir, _path, mut poller) = setup("a = 1\n");
    assert_eq!(poller.poll(), None);
    assert_eq!(poller.poll(), None);
}

#[test]
fn a_change_is_reported_once_it_has_settled() {
    let (_dir, path, mut poller) = setup("a = 1\n");
    std::fs::write(&path, "a = 2\n").unwrap();
    // the first sighting may be a half-written file: wait for a second look
    assert_eq!(poller.poll(), None);
    assert_eq!(poller.poll(), Some("a = 2\n".to_string()));
    assert_eq!(poller.poll(), None);
}

#[test]
fn a_file_still_changing_is_not_reported_until_it_stops() {
    let (_dir, path, mut poller) = setup("a = 1\n");
    std::fs::write(&path, "a = 2\n").unwrap();
    assert_eq!(poller.poll(), None);
    std::fs::write(&path, "a = 3\n").unwrap();
    assert_eq!(poller.poll(), None);
    assert_eq!(poller.poll(), Some("a = 3\n".to_string()));
}

#[test]
fn a_change_back_to_the_reported_content_is_not_a_change() {
    let (_dir, path, mut poller) = setup("a = 1\n");
    std::fs::write(&path, "a = 2\n").unwrap();
    assert_eq!(poller.poll(), None);
    std::fs::write(&path, "a = 1\n").unwrap();
    assert_eq!(poller.poll(), None);
    assert_eq!(poller.poll(), None);
}

#[test]
fn a_missing_file_is_skipped_not_reported_as_empty() {
    let (_dir, path, mut poller) = setup("a = 1\n");
    std::fs::remove_file(&path).unwrap();
    assert_eq!(poller.poll(), None);
    assert_eq!(poller.poll(), None);
    // it comes back with new content
    std::fs::write(&path, "a = 2\n").unwrap();
    assert_eq!(poller.poll(), None);
    assert_eq!(poller.poll(), Some("a = 2\n".to_string()));
}

#[test]
fn watching_delivers_changes_until_told_to_stop() {
    let (_dir, path, poller) = setup("a = 1\n");
    let alive = Arc::new(AtomicBool::new(true));
    let (tx, rx) = channel();
    let flag = alive.clone();
    let handle = std::thread::spawn(move || {
        watch(
            poller,
            Duration::from_millis(10),
            move || flag.load(Ordering::SeqCst),
            move |text| tx.send(text).unwrap(),
        )
    });
    std::fs::write(&path, "a = 2\n").unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), "a = 2\n");
    alive.store(false, Ordering::SeqCst);
    handle.join().unwrap();
}

#[test]
fn a_poll_that_finds_the_reported_content_says_the_file_is_steady() {
    let (_dir, path, mut poller) = setup("a = 1\n");
    assert_eq!(poller.steady(), None);
    assert_eq!(poller.poll(), None);
    assert_eq!(poller.steady(), Some("a = 1\n"));
    // a different content is not steady until it is reported
    std::fs::write(&path, "a = 2\n").unwrap();
    assert_eq!(poller.poll(), None);
    assert_eq!(poller.steady(), None);
}
