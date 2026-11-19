#![cfg(feature = "native")]
//! Atomic swap, Index versions, locking and failed-Update safety.
use fs4::FileExt;
use locate64_core::{
    Config, Index, OpenError, Query, UpdateError, UpdateOptions, UpdateReport, lock_path,
    open_index, update, update_with,
};
use std::fs;
use std::path::Path;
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

    let err = update(db, s.data.path()).unwrap_err();
    assert!(matches!(err, UpdateError::Locked), "{err}");

    let report = std::thread::scope(|scope| {
        let waiter =
            scope.spawn(|| update_with(db, s.data.path(), &UpdateOptions::default().wait(true)));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!waiter.is_finished(), "should still be waiting");
        FileExt::unlock(&lock).unwrap();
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
