use crate::support::until;
use locate64_core::search_window::PathState;
use locate64_core::search_window::SearchWindowEvent;
use locate64_gui::clock::{Clock, ManualClock};
use locate64_gui::exists::{
    CheckRequest, CheckerConfig, Checks, ExistenceChecker, FsProbe, KeyResolver, MountTable,
    StdProbe, answer_batches, prefix_of,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// A filesystem where everything under `/mnt/hung` blocks until released.
#[derive(Default)]
struct HangingFs {
    calls: AtomicUsize,
    hung_calls: AtomicUsize,
    /// The time the checker under test counts timeouts and ttls in.
    clock: Arc<ManualClock>,
    /// Extra path prefixes that hang (shares that die mid-test).
    dead: Mutex<Vec<String>>,
    /// Hung probes that have returned.
    returned: AtomicUsize,
    /// What hung probes return when released.
    late: Mutex<Option<PathState>>,
    released: Mutex<bool>,
    wake: Condvar,
}

impl HangingFs {
    /// Whether the `running` probes the checker has not heard from are all
    /// hung ones: it is only waiting for its timeout, no answer is coming.
    fn only_hung_probes_are_running(&self, running: usize) -> bool {
        running == self.hung_calls.load(Ordering::SeqCst) - self.returned.load(Ordering::SeqCst)
    }

    fn release(&self) {
        *self.released.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.wake.notify_all();
    }
}

/// Releases the hung probes when the test ends, however it ends, so a failing
/// assertion leaves no probe thread blocked for ever.
struct ReleaseOnDrop(Arc<HangingFs>);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        self.0.release();
    }
}

impl FsProbe for HangingFs {
    fn probe(&self, path: &str) -> PathState {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let dead = self
            .dead
            .lock()
            .unwrap()
            .iter()
            .any(|d| path.starts_with(d));
        if dead || path.starts_with("/mnt/hung") {
            self.hung_calls.fetch_add(1, Ordering::SeqCst);
            let mut released = self.released.lock().unwrap();
            while !*released {
                released = self.wake.wait(released).unwrap();
            }
            drop(released);
            self.returned.fetch_add(1, Ordering::SeqCst);
            return self.late.lock().unwrap().unwrap_or(PathState::Exists);
        }
        if path.contains("missing") {
            PathState::Missing
        } else {
            PathState::Exists
        }
    }
}

/// For tests where nothing hangs: a timeout that never fires on a slow CI box.
fn patient() -> CheckerConfig {
    CheckerConfig {
        timeout: Duration::from_secs(10),
        ..CheckerConfig::default()
    }
}

/// For tests with hung probes: the checker counts on the fake's manual clock
/// (see [`watching`]).
fn config(fs: &Arc<HangingFs>) -> CheckerConfig {
    CheckerConfig {
        timeout: Duration::from_millis(400),
        clock: fs.clock.clone(),
        ..CheckerConfig::default()
    }
}

/// Makes `checker` (built with [`config`]) wait for no timeout: the fake's
/// clock jumps to the timeout as soon as every probe the checker has running
/// is a hung one, so no test waits for a timeout to pass.
fn watching(fs: &Arc<HangingFs>, checker: ExistenceChecker) -> ExistenceChecker {
    let running = checker.running_probes();
    let weak = Arc::downgrade(fs);
    fs.clock.advance_waits_while(move || {
        weak.upgrade()
            .is_some_and(|fs| fs.only_hung_probes_are_running(running()))
    });
    checker
}

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|p| p.to_string()).collect()
}

#[test]
fn a_hanging_path_is_unreachable_at_the_timeout_without_blocking_other_checks() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let checker = watching(&fs, ExistenceChecker::new(fs.clone(), config(&fs)));
    let started = fs.clock.now();
    let results = checker.exists(&paths(&[
        "/mnt/hung/a.txt",
        "/data/a.txt",
        "/data/missing.txt",
    ]));
    assert_eq!(
        results,
        vec![
            ("/mnt/hung/a.txt".to_string(), PathState::Unreachable),
            ("/data/a.txt".to_string(), PathState::Exists),
            ("/data/missing.txt".to_string(), PathState::Missing),
        ]
    );
    // Not before the timeout; the fake itself would hang until released.
    assert!(fs.clock.now() - started >= Duration::from_millis(400));
    fs.release();
}

#[test]
fn later_checks_under_an_unreachable_prefix_answer_from_the_cache() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let checker = watching(&fs, ExistenceChecker::new(fs.clone(), config(&fs)));
    checker.exists(&paths(&["/mnt/hung/a.txt"]));
    let calls = fs.calls.load(Ordering::SeqCst);
    let results = checker.exists(&paths(&["/mnt/hung/b.txt", "/mnt/hung/sub/c.txt"]));
    assert_eq!(
        results,
        vec![
            ("/mnt/hung/b.txt".to_string(), PathState::Unreachable),
            ("/mnt/hung/sub/c.txt".to_string(), PathState::Unreachable),
        ]
    );
    assert_eq!(fs.calls.load(Ordering::SeqCst), calls, "no new probe");
    fs.release();
}

#[test]
fn a_probe_that_returns_late_clears_the_mark() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let checker = watching(&fs, ExistenceChecker::new(fs.clone(), config(&fs)));
    checker.exists(&paths(&["/mnt/hung/a.txt"]));
    fs.release(); // the share comes back and the hung probe returns
    until("the late probe clears the mark", || {
        checker.exists(&paths(&["/mnt/hung/b.txt"]))[0].1 == PathState::Exists
    });
}

#[test]
fn a_late_failure_keeps_the_mark_for_a_ttl_counted_from_the_failure() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let checker = watching(
        &fs,
        ExistenceChecker::new(
            fs.clone(),
            CheckerConfig {
                ttl: Duration::from_millis(1500),
                ..config(&fs)
            },
        ),
    );
    checker.exists(&paths(&["/mnt/hung/a.txt"]));
    // The probe fails only after more than a ttl since the timeout.
    fs.clock.advance(Duration::from_millis(1700));
    *fs.late.lock().unwrap() = Some(PathState::Unreachable);
    fs.release();
    until("the hung probe returns", || {
        fs.returned.load(Ordering::SeqCst) == 1
    });
    let calls = fs.calls.load(Ordering::SeqCst);
    let results = checker.exists(&paths(&["/mnt/hung/b.txt"]));
    assert_eq!(results[0].1, PathState::Unreachable);
    assert_eq!(
        fs.calls.load(Ordering::SeqCst),
        calls,
        "no probe within the ttl"
    );
}

#[test]
fn a_dead_key_is_not_probed_again_while_its_probe_hangs_even_after_the_ttl() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let checker = watching(
        &fs,
        ExistenceChecker::new(
            fs.clone(),
            CheckerConfig {
                ttl: Duration::from_millis(20),
                ..config(&fs)
            },
        ),
    );
    checker.exists(&paths(&["/mnt/hung/a.txt"]));
    for _ in 0..3 {
        fs.clock.advance(Duration::from_millis(40));
        let results = checker.exists(&paths(&["/mnt/hung/b.txt"]));
        assert_eq!(results[0].1, PathState::Unreachable);
    }
    assert_eq!(fs.hung_calls.load(Ordering::SeqCst), 1);
    fs.release();
}

#[test]
fn a_huge_batch_under_a_hung_prefix_probes_a_bounded_number_of_paths() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let checker = watching(&fs, ExistenceChecker::new(fs.clone(), config(&fs)));
    let batch: Vec<String> = (0..10_000).map(|i| format!("/mnt/hung/f{i}")).collect();
    let results = checker.exists(&batch);
    assert_eq!(results.len(), 10_000);
    assert!(results.iter().all(|(_, s)| *s == PathState::Unreachable));
    assert!(
        fs.hung_calls.load(Ordering::SeqCst) <= 1,
        "a dead key is on probation: one probe"
    );
    fs.release();
}

#[test]
fn dead_mounts_cannot_starve_healthy_paths() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    // Sibling directories of one dead mount, and three more dead mounts.
    let table =
        MountTable::new(["/mnt/hung", "/mnt/hung2", "/mnt/hung3", "/mnt/hung4"].map(String::from));
    let checker = watching(
        &fs,
        ExistenceChecker::with_resolver(fs.clone(), table, config(&fs)),
    );
    let mut batch: Vec<String> = (0..40).map(|i| format!("/mnt/hung/d{i}/x")).collect();
    batch.extend(["/mnt/hung2/x", "/mnt/hung3/x", "/mnt/hung4/x"].map(String::from));
    batch.push("/data/ok.txt".to_string());
    let results = checker.exists(&batch);
    assert_eq!(results.last().unwrap().1, PathState::Exists);
    assert!(
        results[..43]
            .iter()
            .all(|(_, s)| *s == PathState::Unreachable)
    );
    // A second batch while the probes still hang: healthy paths still answer,
    // and nothing new hangs.
    let hung = fs.hung_calls.load(Ordering::SeqCst);
    let again = checker.exists(&paths(&["/data/ok.txt", "/mnt/hung/d1/x", "/mnt/hung2/y"]));
    assert_eq!(again[0].1, PathState::Exists);
    assert_eq!(again[1].1, PathState::Unreachable);
    assert_eq!(again[2].1, PathState::Unreachable);
    assert_eq!(fs.hung_calls.load(Ordering::SeqCst), hung);
    fs.release();
}

#[test]
fn healthy_paths_keep_answering_through_many_ttl_rounds_of_dead_mounts() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let mounts: Vec<String> = (0..4).map(|i| format!("/mnt/hung{i}")).collect();
    let checker = watching(
        &fs,
        ExistenceChecker::with_resolver(
            fs.clone(),
            MountTable::new(mounts.clone()),
            CheckerConfig {
                ttl: Duration::from_millis(10),
                ..config(&fs)
            },
        ),
    );
    let mut batch: Vec<String> = mounts.iter().map(|m| format!("{m}/x")).collect();
    batch.extend(["/data/ok.txt", "/home/a/b.txt", "/data/missing"].map(String::from));
    for round in 0..6 {
        let results = checker.exists(&batch);
        assert_eq!(results[4].1, PathState::Exists, "round {round}");
        assert_eq!(results[5].1, PathState::Exists, "round {round}");
        assert_eq!(results[6].1, PathState::Missing, "round {round}");
        assert!(
            results[..4]
                .iter()
                .all(|(_, s)| *s == PathState::Unreachable)
        );
        fs.clock.advance(Duration::from_millis(30));
    }
    assert_eq!(
        fs.hung_calls.load(Ordering::SeqCst),
        4,
        "one hung probe per dead mount"
    );
    fs.release();
}

#[test]
fn a_cold_start_with_many_dead_keys_still_answers_never_seen_local_keys() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let checker = watching(&fs, ExistenceChecker::new(fs.clone(), config(&fs)));
    let dead: Vec<String> = (0..20).map(|i| format!("/mnt/hung{i}/x")).collect();
    let results = checker.exists(&dead);
    assert!(results.iter().all(|(_, s)| *s == PathState::Unreachable));
    assert_eq!(
        fs.hung_calls.load(Ordering::SeqCst),
        20,
        "one hung probe per dead key"
    );
    let later = checker.exists(&paths(&[
        "/usr/bin/a",
        "/opt/x/b",
        "/srv/missing",
        "/mnt/hung3/y",
    ]));
    assert_eq!(later[0].1, PathState::Exists);
    assert_eq!(later[1].1, PathState::Exists);
    assert_eq!(later[2].1, PathState::Missing);
    assert_eq!(later[3].1, PathState::Unreachable);
    assert_eq!(
        fs.hung_calls.load(Ordering::SeqCst),
        20,
        "dead keys are not re-probed"
    );
    fs.release();
}

#[test]
fn two_known_shares_dying_mid_selection_do_not_break_other_keys() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let checker = watching(&fs, ExistenceChecker::new(fs.clone(), config(&fs)));
    assert_eq!(
        checker
            .exists(&paths(&["/mnt/a/warm", "/mnt/b/warm"]))
            .iter()
            .filter(|(_, s)| *s == PathState::Exists)
            .count(),
        2
    );
    fs.dead
        .lock()
        .unwrap()
        .extend(["/mnt/a/".to_string(), "/mnt/b/".to_string()]);
    let batch: Vec<String> = (0..400)
        .map(|i| format!("/mnt/{}/f{i}", if i % 2 == 0 { "a" } else { "b" }))
        .collect();
    let results = checker.exists(&batch);
    assert!(results.iter().all(|(_, s)| *s == PathState::Unreachable));
    let key_cap = CheckerConfig::default().key_cap;
    assert!(fs.hung_calls.load(Ordering::SeqCst) <= 2 * key_cap);
    let later = checker.exists(&paths(&["/usr/bin/a", "/opt/x/b", "/srv/missing"]));
    assert_eq!(later[0].1, PathState::Exists);
    assert_eq!(later[1].1, PathState::Exists);
    assert_eq!(later[2].1, PathState::Missing);
    fs.release();
}

#[test]
fn a_known_key_stays_correct_across_rounds_while_many_probes_hang() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    // A small safety valve, so it is reached.
    let checker = watching(
        &fs,
        ExistenceChecker::new(
            fs.clone(),
            CheckerConfig {
                max_hung: 2,
                ..config(&fs)
            },
        ),
    );
    assert_eq!(
        checker.exists(&paths(&["/data/warm"]))[0].1,
        PathState::Exists
    );
    let dead: Vec<String> = (0..12).map(|i| format!("/mnt/hung{i}/x")).collect();
    checker.exists(&dead);
    assert!(
        fs.hung_calls.load(Ordering::SeqCst) >= 3,
        "the valve is reached"
    );
    for _ in 0..4 {
        let again = checker.exists(&paths(&["/data/a", "/data/missing", "/mnt/hung1/y"]));
        assert_eq!(again[0].1, PathState::Exists);
        assert_eq!(again[1].1, PathState::Missing);
        assert_eq!(again[2].1, PathState::Unreachable);
    }
    fs.release();
}

#[test]
fn keys_take_turns_when_workers_are_scarce() {
    struct Order(Mutex<Vec<String>>);
    impl FsProbe for Order {
        fn probe(&self, path: &str) -> PathState {
            self.0.lock().unwrap().push(path.to_string());
            PathState::Exists
        }
    }
    let order = Arc::new(Order(Mutex::new(Vec::new())));
    let checker = ExistenceChecker::new(
        order.clone(),
        CheckerConfig {
            workers: 1,
            ..patient()
        },
    );
    checker.exists(&paths(&["/a/1", "/a/2", "/b/1", "/b/2", "/c/1", "/c/2"]));
    assert_eq!(
        *order.0.lock().unwrap(),
        ["/a/1", "/b/1", "/c/1", "/a/2", "/b/2", "/c/2"]
    );
}

#[test]
fn a_key_at_its_cap_does_not_hold_up_other_keys() {
    /// Slow paths return only once the other key's paths have all been
    /// probed: they do not wait for time to pass.
    #[derive(Default)]
    struct Slow {
        fast: Mutex<usize>,
        fast_done: Condvar,
        hold: AtomicBool,
    }
    impl FsProbe for Slow {
        fn probe(&self, path: &str) -> PathState {
            if path.starts_with("/slow") {
                let mut fast = self.fast.lock().unwrap();
                while self.hold.load(Ordering::SeqCst) && *fast < 6 {
                    fast = self.fast_done.wait(fast).unwrap();
                }
            } else {
                *self.fast.lock().unwrap() += 1;
                self.fast_done.notify_all();
            }
            PathState::Exists
        }
    }
    let probe = Arc::new(Slow::default());
    let checker = ExistenceChecker::new(probe.clone(), patient());
    // Warm both keys so the slow one runs at its cap of 4.
    checker.exists(&paths(&["/slow/a", "/data/a"]));
    probe.hold.store(true, Ordering::SeqCst);
    let mut batch: Vec<String> = (0..12).map(|i| format!("/slow/f{i}")).collect();
    batch.extend((0..5).map(|i| format!("/data/f{i}")));
    let results = checker.exists(&batch);
    assert!(results.iter().all(|(_, s)| *s == PathState::Exists));
    assert_eq!(*probe.fast.lock().unwrap(), 6);
}

#[test]
fn a_healthy_key_is_not_marked_by_having_many_paths() {
    let fs = Arc::new(HangingFs::default());
    let checker = ExistenceChecker::new(fs, patient());
    let batch: Vec<String> = (0..200).map(|i| format!("/data/f{i}")).collect();
    let results = checker.exists(&batch);
    assert!(results.iter().all(|(_, s)| *s == PathState::Exists));
}

#[test]
fn a_mount_inside_a_healthy_tree_does_not_share_fate_with_it() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let table = MountTable::new(["/mnt/hung".to_string()]);
    let checker = watching(
        &fs,
        ExistenceChecker::with_resolver(fs.clone(), table, config(&fs)),
    );
    let results = checker.exists(&paths(&["/mnt/hung/sub/a", "/mnt/other/b"]));
    assert_eq!(results[0].1, PathState::Unreachable);
    assert_eq!(results[1].1, PathState::Exists);
    fs.release();
}

#[test]
fn a_panicking_probe_is_unreachable_and_leaks_no_slot() {
    struct Panics;
    impl FsProbe for Panics {
        fn probe(&self, path: &str) -> PathState {
            assert!(!path.contains("boom"), "probe failed");
            PathState::Exists
        }
    }
    let config = CheckerConfig {
        workers: 1,
        max_hung: 1,
        ..patient()
    };
    let checker = ExistenceChecker::new(Panics, config);
    let first = checker.exists(&paths(&["/d/boom1", "/d/boom2", "/d/ok"]));
    assert_eq!(first[0].1, PathState::Unreachable);
    assert_eq!(first[1].1, PathState::Unreachable);
    assert_eq!(first[2].1, PathState::Exists);
    let second = checker.exists(&paths(&["/d/ok2"]));
    assert_eq!(second[0].1, PathState::Exists);
}

#[test]
fn queued_batches_are_answered_one_event_each_probing_shared_paths_once() {
    let fs = Arc::new(HangingFs::default());
    let checker = ExistenceChecker::new(fs.clone(), patient());
    let events = answer_batches(
        &checker,
        &[
            CheckRequest {
                batch: 4,
                paths: paths(&["/data/a", "/data/missing"]),
            },
            CheckRequest {
                batch: 7,
                paths: paths(&["/data/a"]),
            },
        ],
    );
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[0],
        SearchWindowEvent::PathsChecked {
            batch: 4,
            results: vec![
                ("/data/a".to_string(), PathState::Exists),
                ("/data/missing".to_string(), PathState::Missing),
            ]
        }
    );
    assert_eq!(
        events[1],
        SearchWindowEvent::PathsChecked {
            batch: 7,
            results: vec![("/data/a".to_string(), PathState::Exists)]
        }
    );
    assert_eq!(fs.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn check_batches_reach_the_deliver_callback_as_paths_checked_events() {
    let fs = Arc::new(HangingFs::default());
    let _release = ReleaseOnDrop(fs.clone());
    let checker = watching(&fs, ExistenceChecker::new(fs.clone(), config(&fs)));
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let checks = Checks::spawn(checker, move |event| {
        let _ = tx.lock().unwrap().send(event);
    });
    checks.check(3, paths(&["/mnt/hung/a", "/data/a", "/data/missing"]));
    let event = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(
        event,
        SearchWindowEvent::PathsChecked {
            batch: 3,
            results: vec![
                ("/mnt/hung/a".to_string(), PathState::Unreachable),
                ("/data/a".to_string(), PathState::Exists),
                ("/data/missing".to_string(), PathState::Missing),
            ]
        }
    );
    fs.release();
}

#[test]
fn a_dead_checking_thread_answers_every_path_unreachable() {
    let (sender, receiver) = std::sync::mpsc::channel();
    drop(receiver);
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let checks = Checks::over(sender, move |event| {
        let _ = tx.lock().unwrap().send(event);
    });
    checks.check(9, paths(&["/data/a", "/data/b"]));
    assert_eq!(
        rx.try_recv().unwrap(),
        SearchWindowEvent::PathsChecked {
            batch: 9,
            results: vec![
                ("/data/a".to_string(), PathState::Unreachable),
                ("/data/b".to_string(), PathState::Unreachable),
            ]
        }
    );
}

#[test]
fn mount_points_come_from_mountinfo_and_the_longest_one_wins() {
    let text = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
30 22 0:40 / /home/me/nas\\040share rw - fuse.sshfs me@nas: rw
31 22 0:41 / /home/me/nas\\040share/deep rw - nfs srv:/x rw
";
    let table = MountTable::from_mountinfo(text);
    assert_eq!(table.key_of("/home/me/nas share/a/b"), "/home/me/nas share");
    assert_eq!(
        table.key_of("/home/me/nas share/deep/c"),
        "/home/me/nas share/deep"
    );
    assert_eq!(table.key_of("/home/me/doc.txt"), "/home/me");
    assert_eq!(table.key_of("/home/me/nas sharex/a"), "/home/me");
    assert_eq!(table.key_of("/home/me///nas share/a"), "/home/me/nas share");
}

#[test]
fn ten_thousand_healthy_paths_are_all_answered_in_order() {
    let fs = Arc::new(HangingFs::default());
    let checker = ExistenceChecker::new(fs, patient());
    let batch: Vec<String> = (0..10_000)
        .map(|i| {
            if i % 2 == 0 {
                format!("/data/f{i}")
            } else {
                format!("/data/missing{i}")
            }
        })
        .collect();
    let results = checker.exists(&batch);
    assert_eq!(results.len(), 10_000);
    for (i, (path, state)) in results.iter().enumerate() {
        assert_eq!(path, &batch[i]);
        let want = if i % 2 == 0 {
            PathState::Exists
        } else {
            PathState::Missing
        };
        assert_eq!(*state, want);
    }
}

#[test]
fn prefixes_are_the_share_or_the_top_level_directories() {
    assert_eq!(prefix_of("/mnt/nas/a/b.txt"), "/mnt/nas");
    assert_eq!(prefix_of("/data/a.txt"), "/data");
    assert_eq!(prefix_of("/a.txt"), "/");
    assert_eq!(prefix_of("/media/me/usb/x/y"), "/media/me/usb");
    assert_eq!(prefix_of("/run/media/me/usb/x"), "/run/media/me/usb");
    assert_eq!(prefix_of(r"\\nas\data\x\y.txt"), r"\\nas\data");
    assert_eq!(prefix_of(r"X:\dir\y.txt"), "X:");
    assert_eq!(prefix_of(r"x:\y.txt"), "X:");
    assert_eq!(prefix_of(r"\\?\UNC\srv\share\x\y"), r"\\srv\share");
    assert_eq!(prefix_of(r"\\?\C:\x\y"), "C:");
    assert_eq!(prefix_of("//home/x/y"), "/home/x");
    assert_eq!(prefix_of(r"\\"), r"\\");
}

#[test]
fn the_std_probe_tells_existing_from_missing_paths() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, b"x").unwrap();
    let probe = StdProbe;
    assert_eq!(probe.probe(file.to_str().unwrap()), PathState::Exists);
    let gone = dir.path().join("gone.txt");
    assert_eq!(probe.probe(gone.to_str().unwrap()), PathState::Missing);
    let below_file = file.join("x");
    assert_eq!(
        probe.probe(below_file.to_str().unwrap()),
        PathState::Missing
    );
}
