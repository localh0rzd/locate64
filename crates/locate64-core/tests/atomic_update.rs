#![cfg(feature = "native")]
//! Atomic swap, Index versions, locking and failed-Update safety.
use fs4::FileExt;
use locate64_core::{
    Config, Index, OpenError, Query, UpdateClock, UpdateError, UpdateOptions, UpdatePhase,
    UpdateProgress, UpdateReport, lock_path, open_index, update, update_with,
};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tempfile::TempDir;

struct Setup {
    tree: TempDir,
    data: TempDir,
}

fn setup() -> Setup {
    let s = Setup {
        tree: TempDir::new().unwrap(),
        data: TempDir::new().unwrap(),
    };
    fs::write(s.tree.path().join("old.txt"), "x").unwrap();
    s
}

fn config_for(root: &Path) -> Config {
    Config::parse(&format!(
        "[databases.test]\n[[databases.test.roots]]\nscan_path = '{}'\n",
        root.display()
    ))
    .unwrap()
}

fn run(s: &Setup) -> Result<UpdateReport, UpdateError> {
    update(
        config_for(s.tree.path()).database("test").unwrap(),
        s.data.path(),
    )
}

fn names(index: &Index, q: &str) -> Vec<String> {
    index
        .search(&Query::parse(q).unwrap())
        .iter()
        .map(|h| h.name().to_string())
        .collect()
}

#[test]
fn reader_opened_before_an_update_keeps_the_old_hits() {
    let s = setup();
    let first = run(&s).unwrap();
    let reader = Index::open(first.index_path()).unwrap();
    fs::remove_file(s.tree.path().join("old.txt")).unwrap();
    fs::write(s.tree.path().join("new.txt"), "x").unwrap();
    let second = run(&s).unwrap();

    assert_eq!(names(&reader, ".txt"), ["old.txt"]);
    let fresh = Index::open(second.index_path()).unwrap();
    assert_eq!(names(&fresh, ".txt"), ["new.txt"]);
}

#[test]
fn successive_updates_have_different_index_versions() {
    let s = setup();
    let a = Index::open(run(&s).unwrap().index_path())
        .unwrap()
        .version();
    let b = Index::open(run(&s).unwrap().index_path())
        .unwrap()
        .version();
    assert_ne!(a, b);
}

#[test]
fn leftover_temp_file_does_not_hurt_the_previous_index_and_next_run_removes_it() {
    let s = setup();
    let first = run(&s).unwrap();
    let before = Index::open(first.index_path()).unwrap().version();
    let tmp = s.data.path().join("test.l64.tmp");
    fs::write(&tmp, b"junk from an interrupted update").unwrap();

    let still = Index::open(first.index_path()).unwrap();
    assert_eq!(still.version(), before);
    assert_eq!(names(&still, ".txt"), ["old.txt"]);

    run(&s).unwrap();
    assert!(!tmp.exists());
}

#[test]
fn missing_root_fails_the_update_and_keeps_the_previous_index_version() {
    let s = setup();
    let first = run(&s).unwrap();
    let before = Index::open(first.index_path()).unwrap().version();
    let gone = s.tree.path().join("gone");
    let config = config_for(&gone);
    let err = update(config.database("test").unwrap(), s.data.path()).unwrap_err();
    assert!(matches!(err, UpdateError::Scan(_)));
    assert_eq!(Index::open(first.index_path()).unwrap().version(), before);
}

#[test]
fn concurrent_update_is_refused_without_wait_and_runs_after_the_first_with_wait() {
    let s = setup();
    let config = config_for(s.tree.path());
    let db = config.database("test").unwrap();
    let lock = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(lock_path(s.data.path(), "test"))
        .unwrap();
    FileExt::lock(&lock).unwrap();

    let no_retry = UpdateOptions::default().lock_retry(locate64_core::LockRetry {
        retries: 0,
        pause: std::time::Duration::ZERO,
    });
    let err = update_with(db, s.data.path(), &no_retry).unwrap_err();
    assert!(matches!(err, UpdateError::Locked), "{err}");

    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let at_lock = || tx.lock().unwrap().send(()).unwrap();
    let report = std::thread::scope(|scope| {
        // moved in: a failed assertion drops it, releasing the waiter
        let lock = lock;
        let waiter = scope.spawn(|| {
            update_with(
                db,
                s.data.path(),
                &UpdateOptions::default().wait(true).waiting(&at_lock),
            )
        });
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("the waiter reached the lock");
        assert!(!waiter.is_finished(), "should still be waiting");
        drop(lock);
        waiter.join().unwrap()
    });
    assert_eq!(report.unwrap().entries(), 2);
}

#[test]
fn search_never_takes_the_lock() {
    let s = setup();
    let first = run(&s).unwrap();
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(lock_path(s.data.path(), "test"))
        .unwrap();
    FileExt::lock(&lock).unwrap();
    let index = open_index(s.data.path(), "test").unwrap();
    assert_eq!(names(&index, ".txt"), ["old.txt"]);
    assert_eq!(
        index.version(),
        Index::open(first.index_path()).unwrap().version()
    );
}

#[test]
fn a_database_that_was_never_updated_has_no_index() {
    let s = setup();
    let err = open_index(s.data.path(), "test").err().unwrap();
    assert!(matches!(err, OpenError::NoIndex), "{err}");
}

#[test]
fn searches_keep_the_indexs_transform_after_a_config_change_until_the_next_update() {
    let s = setup();
    fs::write(s.tree.path().join("caf\u{e9}.txt"), "x").unwrap();
    let config = |transform: &str| {
        Config::parse(&format!(
            "[databases.test]\ntransform = \"{transform}\"\n[[databases.test.roots]]\nscan_path = '{}'\n",
            s.tree.path().display()
        ))
        .unwrap()
    };
    let hits = |q: &str| names(&open_index(s.data.path(), "test").unwrap(), q);

    // Updated without a Transform: `cafe` finds nothing.
    update(config("none").database("test").unwrap(), s.data.path()).unwrap();
    assert!(hits("cafe").is_empty());

    // Config now says accent folding, but the Index was built without.
    let with = config("accent-folding");
    assert!(hits("cafe").is_empty());
    update(with.database("test").unwrap(), s.data.path()).unwrap();
    assert_eq!(hits("cafe"), ["caf\u{e9}.txt"]);

    // Config goes back to none: the Index keeps using the Transform it recorded.
    let without = config("none");
    assert_eq!(hits("cafe"), ["caf\u{e9}.txt"]);
    update(without.database("test").unwrap(), s.data.path()).unwrap();
    assert!(hits("cafe").is_empty());
}

#[test]
fn updating_a_database_leaves_files_of_a_database_with_a_dotted_name_alone() {
    let tree = TempDir::new().unwrap();
    fs::write(tree.path().join("a.txt"), "x").unwrap();
    let data = TempDir::new().unwrap();
    let config = Config::parse(&format!(
        "[databases.db]\n[[databases.db.roots]]\nscan_path = '{r}'\n\
         [databases.'db.l64.tmp']\n[[databases.'db.l64.tmp'.roots]]\nscan_path = '{r}'\n",
        r = tree.path().display()
    ))
    .unwrap();
    update(config.database("db.l64.tmp").unwrap(), data.path()).unwrap();
    // Opening writes whatever cache it keeps for the dotted Database.
    open_index(data.path(), "db.l64.tmp").unwrap();
    let before: Vec<_> = fs::read_dir(data.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n != "db.lock" && n != "db.l64")
        .collect();
    update(config.database("db").unwrap(), data.path()).unwrap();
    for name in &before {
        assert!(data.path().join(name).exists(), "{name:?} was removed");
    }
    let idx = open_index(data.path(), "db.l64.tmp").unwrap();
    assert_eq!(idx.search(&Query::parse("a.txt").unwrap()).len(), 1);
}

fn tree_with_folders(s: &Setup) {
    for d in ["a", "b", "c"] {
        fs::create_dir(s.tree.path().join(d)).unwrap();
        fs::write(s.tree.path().join(d).join("f.bin"), "12345").unwrap();
    }
}

/// A clock that moves one second on every reading.
fn ticking_clock() -> impl Fn() -> Duration + Sync {
    let n = AtomicU64::new(0);
    move || Duration::from_secs(n.fetch_add(1, Ordering::Relaxed))
}

#[test]
fn progress_arrives_in_phase_order_with_growing_counts_and_ends_at_the_report() {
    let s = setup();
    tree_with_folders(&s);
    let seen = Mutex::new(Vec::<UpdateProgress>::new());
    let sink = |p: &UpdateProgress| seen.lock().unwrap().push(p.clone());
    let clock = ticking_clock();
    let config = config_for(s.tree.path());
    let report = update_with(
        config.database("test").unwrap(),
        s.data.path(),
        &UpdateOptions::default().progress(&sink).clock(&clock),
    )
    .unwrap();

    let seen = seen.into_inner().unwrap();
    let phases: Vec<_> = seen.iter().map(|p| p.phase).collect();
    assert!(phases.windows(2).all(|w| w[0] <= w[1]), "{phases:?}");
    for phase in [
        UpdatePhase::Scanning,
        UpdatePhase::Building,
        UpdatePhase::Writing,
    ] {
        assert!(phases.contains(&phase), "{phases:?}");
    }
    for w in seen.windows(2) {
        assert!(w[0].files <= w[1].files && w[0].folders <= w[1].folders);
        assert!(w[0].bytes <= w[1].bytes && w[0].errors <= w[1].errors);
    }
    let last = seen.last().unwrap();
    assert_eq!(last.phase, UpdatePhase::Writing);
    assert_eq!((last.files, last.folders, last.bytes), (4, 4, 5 * 3 + 1));
    assert_eq!((last.files + last.folders) as usize, report.entries());
    assert_eq!(last.errors, 0);
    assert!(!last.recent_dir.is_empty());
}

#[test]
fn sink_calls_while_scanning_are_throttled_by_the_injected_clock() {
    let s = setup();
    tree_with_folders(&s);
    let config = config_for(s.tree.path());
    let count_calls = |clock: UpdateClock<'_>| {
        let calls = AtomicU64::new(0);
        let sink = |_: &UpdateProgress| {
            calls.fetch_add(1, Ordering::Relaxed);
        };
        update_with(
            config.database("test").unwrap(),
            s.data.path(),
            &UpdateOptions::default().progress(&sink).clock(clock),
        )
        .unwrap();
        calls.load(Ordering::Relaxed)
    };
    // Time stands still: only the three phase changes.
    assert_eq!(count_calls(&|| Duration::from_secs(5)), 3);
    // Time moves on: scanning snapshots in between.
    assert!(count_calls(&ticking_clock()) > 3);
}

fn index_bytes(s: &Setup) -> Vec<u8> {
    fs::read(s.data.path().join("test.l64")).unwrap()
}

fn assert_no_temp_debris(s: &Setup) {
    let left: Vec<_> = fs::read_dir(s.data.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(left.iter().all(|n| !n.contains(".tmp")), "{left:?}");
}

#[test]
fn a_flag_set_before_the_update_cancels_it_and_keeps_the_previous_index() {
    let s = setup();
    run(&s).unwrap();
    let before = index_bytes(&s);
    fs::write(s.tree.path().join("new.txt"), "x").unwrap();
    let flag = AtomicBool::new(true);
    let config = config_for(s.tree.path());
    let err = update_with(
        config.database("test").unwrap(),
        s.data.path(),
        &UpdateOptions::default().cancel(&flag),
    )
    .unwrap_err();
    assert!(matches!(err, UpdateError::Cancelled), "{err}");
    assert_eq!(index_bytes(&s), before);
    assert_no_temp_debris(&s);
    // The lock was released.
    run(&s).unwrap();
}

#[test]
fn a_flag_set_during_the_scan_cancels_it_and_keeps_the_previous_index() {
    let s = setup();
    tree_with_folders(&s);
    run(&s).unwrap();
    let before = index_bytes(&s);
    let flag = AtomicBool::new(false);
    let sink = |p: &UpdateProgress| {
        if p.phase == UpdatePhase::Scanning && !p.recent_dir.is_empty() {
            flag.store(true, Ordering::Relaxed);
        }
        assert_eq!(p.phase, UpdatePhase::Scanning, "scan should have stopped");
    };
    let clock = ticking_clock();
    let config = config_for(s.tree.path());
    let err = update_with(
        config.database("test").unwrap(),
        s.data.path(),
        &UpdateOptions::default()
            .progress(&sink)
            .cancel(&flag)
            .clock(&clock),
    )
    .unwrap_err();
    assert!(matches!(err, UpdateError::Cancelled), "{err}");
    assert_eq!(index_bytes(&s), before);
    assert_no_temp_debris(&s);
    run(&s).unwrap();
}

#[test]
fn nested_roots_end_with_a_snapshot_equal_to_the_report() {
    let s = setup();
    let inner = TempDir::new().unwrap();
    fs::write(inner.path().join("deep.txt"), "123").unwrap();
    let config = Config::parse(&format!(
        "[databases.test]\n\
         [[databases.test.roots]]\nscan_path = '{}'\npublished_path = '/top'\n\
         [[databases.test.roots]]\nscan_path = '{}'\npublished_path = '/top/x/y/inner'\n",
        s.tree.path().display(),
        inner.path().display()
    ))
    .unwrap();
    let seen = Mutex::new(Vec::<UpdateProgress>::new());
    let sink = |p: &UpdateProgress| seen.lock().unwrap().push(p.clone());
    let report = update_with(
        config.database("test").unwrap(),
        s.data.path(),
        &UpdateOptions::default().progress(&sink),
    )
    .unwrap();
    let seen = seen.into_inner().unwrap();
    let last = seen.last().unwrap();
    assert_eq!((last.files + last.folders) as usize, report.entries());
    assert_eq!(last.bytes, 1 + 3);
}

#[test]
fn a_flag_set_while_building_cancels_without_writing() {
    let s = setup();
    run(&s).unwrap();
    let before = index_bytes(&s);
    let flag = AtomicBool::new(false);
    let sink = |p: &UpdateProgress| {
        if p.phase == UpdatePhase::Building {
            flag.store(true, Ordering::Relaxed);
        }
    };
    let config = config_for(s.tree.path());
    let err = update_with(
        config.database("test").unwrap(),
        s.data.path(),
        &UpdateOptions::default().progress(&sink).cancel(&flag),
    )
    .unwrap_err();
    assert!(matches!(err, UpdateError::Cancelled), "{err}");
    assert_eq!(index_bytes(&s), before);
    assert_no_temp_debris(&s);
}
