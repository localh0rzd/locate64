//! End-to-end: the built `locate64` binary against a temp config and tree.
//! Matching semantics are covered in core; these check wiring only.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

struct Env {
    tree: TempDir,
    data: TempDir,
    cfg: TempDir,
    /// The runtime directory (`LOCATE64_RUNTIME_DIR`).
    runtime: TempDir,
}

impl Env {
    fn new() -> Env {
        Env {
            tree: TempDir::new().unwrap(),
            data: TempDir::new().unwrap(),
            cfg: TempDir::new().unwrap(),
            runtime: TempDir::new().unwrap(),
        }
    }

    fn root(&self) -> PathBuf {
        self.tree.path().to_path_buf()
    }

    fn config_path(&self) -> PathBuf {
        self.cfg.path().join("config.toml")
    }

    /// One Database per `(name, root)`.
    fn write_config(&self, dbs: &[(&str, &Path)]) {
        let text: String = dbs
            .iter()
            .map(|(name, root)| {
                format!(
                    "[databases.'{name}']\n[[databases.'{name}'.roots]]\nscan_path = '{}'\n",
                    root.display()
                )
            })
            .collect();
        fs::write(self.config_path(), text).unwrap();
    }

    /// The binary with this Env's `--config` and `--data-dir`, plus `args`.
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_locate64"));
        c.arg("--config")
            .arg(self.config_path())
            .arg("--data-dir")
            .arg(self.data.path())
            .args(args)
            .env("LOCATE64_RUNTIME_DIR", self.runtime.path());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn write_config_and_update(&self) {
        self.write_config(&[("main", &self.root())]);
        let out = self.run(&["update"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    }
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// Search output lines with the tree root stripped, in output order.
fn lines(env: &Env, o: &Output) -> Vec<String> {
    let root = locate64_core::canonical_published_path(env.root().to_str().unwrap());
    stdout(o)
        .lines()
        .map(|l| l.strip_prefix(&root).unwrap_or(l).to_string())
        .collect()
}

fn populate(env: &Env) {
    let r = env.root();
    fs::create_dir(r.join("sub")).unwrap();
    fs::write(r.join("movie.mkv"), vec![0u8; 3000]).unwrap();
    fs::write(r.join("note.txt"), b"hi").unwrap();
    fs::write(r.join("sub/clip.mkv"), vec![0u8; 10]).unwrap();
}

#[test]
fn update_then_search_prints_plain_paths_and_exits_0() {
    let env = Env::new();
    populate(&env);
    env.write_config(&[("main", &env.root())]);

    let up = env.run(&["update"]);
    assert_eq!(up.status.code(), Some(0), "{}", stderr(&up));
    assert!(stdout(&up).contains("main"), "{}", stdout(&up));

    let out = env.run(&["search", "mkv"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(lines(&env, &out), ["/movie.mkv", "/sub/clip.mkv"]);
}

#[test]
fn search_without_hits_exits_1() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    let out = env.run(&["search", "nothing-matches-this"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
}

#[test]
fn update_named_database_only_touches_that_database() {
    let env = Env::new();
    populate(&env);
    let other = TempDir::new().unwrap();
    fs::write(other.path().join("other.mkv"), b"x").unwrap();
    env.write_config(&[("main", &env.root()), ("other", other.path())]);

    let up = env.run(&["update", "other"]);
    assert_eq!(up.status.code(), Some(0), "{}", stderr(&up));

    let out = env.run(&["search", "mkv"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out).lines().count(), 1);
    // `main` was never updated: the user is told how to fix that.
    assert!(stderr(&out).contains("main"));
    assert!(
        stderr(&out).contains("locate64 update main"),
        "{}",
        stderr(&out)
    );
    // The hint repeats the paths the user gave.
    // (the hint quotes a path that needs it: on Windows, every path)
    let config = env.config_path().display().to_string();
    assert!(
        stderr(&out).contains(&format!("--config {config}"))
            || stderr(&out).contains(&format!("--config '{config}'")),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("--data-dir"), "{}", stderr(&out));
}

#[test]
fn update_exits_non_zero_when_a_database_fails_but_updates_the_others() {
    let env = Env::new();
    populate(&env);
    let missing = env.root().join("does-not-exist");
    env.write_config(&[("bad", &missing), ("main", &env.root())]);

    let up = env.run(&["update"]);
    assert_eq!(up.status.code(), Some(2));
    assert!(stderr(&up).contains("bad"), "{}", stderr(&up));

    let out = env.run(&["search", "db:main mkv"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[cfg(unix)]
#[test]
fn update_survives_its_stderr_reader_going_away() {
    // The GUI pipes the Update's stderr and may exit before it ends.
    let env = Env::new();
    populate(&env);
    let missing = env.root().join("does-not-exist");
    env.write_config(&[("bad", &missing), ("main", &env.root())]);
    let mut child = env
        .command(&["update"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    // 2 = a Database failed; 101 would be a panic on the broken pipe
    assert_eq!(child.wait().unwrap().code(), Some(2));
}

#[test]
fn update_of_an_unknown_database_is_an_error() {
    let env = Env::new();
    env.write_config(&[("main", &env.root())]);
    let up = env.run(&["update", "nope"]);
    assert_eq!(up.status.code(), Some(2));
    assert!(stderr(&up).contains("nope"));
}

#[test]
fn update_refuses_while_locked_unless_wait_is_given() {
    let env = Env::new();
    populate(&env);
    env.write_config(&[("main", &env.root())]);
    let lock = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(locate64_core::lock_path(env.data.path(), "main"))
        .unwrap();
    fs4::FileExt::lock(&lock).unwrap();

    let refused = env.command(&["update"]).output().unwrap();
    assert_eq!(refused.status.code(), Some(2));
    assert!(stderr(&refused).contains("running"), "{}", stderr(&refused));

    let mut waiting = KillOnDrop(
        env.command(&["update", "--wait"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    // "updating main..." is printed just before the child takes the lock
    // (and blocks on it): wait for that line, then check it has not finished.
    let mut out = std::io::BufReader::new(waiting.0.stdout.take().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::BufRead::read_line(&mut out, &mut line);
        let _ = tx.send(line);
        // keep reading so the child never blocks on a full pipe
        let _ = std::io::copy(&mut out, &mut std::io::sink());
    });
    let line = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the child announced its Update");
    assert!(line.starts_with("updating"), "{line}");
    assert!(waiting.try_wait().unwrap().is_none(), "should still wait");
    drop(lock);
    assert_eq!(waiting.wait().unwrap().code(), Some(0));
}

/// Polls `cond` every few ms until it holds; fails the test after 10 s.
/// Costs nothing when it passes: it only bounds a failure.
pub(crate) fn until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !cond() {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// A spawned child that is killed and reaped when the test ends, however it
/// ends, so a failing assertion leaves no process behind.
struct KillOnDrop(std::process::Child);

impl std::ops::Deref for KillOnDrop {
    type Target = std::process::Child;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for KillOnDrop {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn hold_lock(env: &Env) -> fs::File {
    let lock = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(locate64_core::lock_path(env.data.path(), "main"))
        .unwrap();
    fs4::FileExt::lock(&lock).unwrap();
    lock
}

#[test]
fn update_stop_on_an_idle_database_says_not_running() {
    let env = Env::new();
    let out = env.run(&["update", "--stop", "main"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stdout(&out).contains("main: not running"),
        "{}",
        stdout(&out)
    );
    assert!(!env.runtime.path().join("main.stop").exists());
}

#[test]
fn update_stop_asks_a_running_update_to_stop_and_waits_for_its_lock() {
    let env = Env::new();
    let lock = hold_lock(&env);
    let stop_file = env.runtime.path().join("main.stop");
    // The fake Update: lets go of the lock once the stop request appears.
    let fake = std::thread::spawn({
        let stop_file = stop_file.clone();
        move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            while !stop_file.exists() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let seen = stop_file.exists();
            drop(lock);
            seen
        }
    });
    let out = env.run(&["update", "--stop", "main"]);
    assert!(fake.join().unwrap(), "a stop request was written");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("main: stopped"), "{}", stdout(&out));
}

/// A real `locate64 update` stopped through `update --stop`. The Update is
/// held with its lock taken by a FIFO standing where it writes its first
/// progress snapshot (`main.progress.tmp`): the write blocks until a reader
/// opens the FIFO, so the scan cannot finish before the stop is polled.
#[cfg(unix)]
#[test]
fn a_stopped_update_reports_cancelled_and_exits_130() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    /// Leaves no child behind on any failure path: frees the FIFO, then
    /// kills and reaps (the `KillOnDrop` field drops after this runs).
    struct Guard(KillOnDrop, PathBuf);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&self.1);
        }
    }

    let env = Env::new();
    populate(&env);
    let other = TempDir::new().unwrap();
    fs::write(other.path().join("x.txt"), b"x").unwrap();
    env.write_config(&[("main", &env.root()), ("other", other.path())]);
    // a stale stop file: its removal shows the Update holds the lock and is
    // clearing requests from before it
    let stale = env.runtime.path().join("main.stop");
    fs::write(&stale, b"").unwrap();
    let fifo = env.runtime.path().join("main.progress.tmp");
    let c_path = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);

    let log = env.cfg.path().join("update.log");
    let mut child = Guard(
        KillOnDrop(
            env.command(&["update", "main", "other", "--log", log.to_str().unwrap()])
                // test-only short stop-file poll
                .env("LOCATE64_UPDATE_POLL_MS", "10")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        ),
        fifo.clone(),
    );
    until("the Update took its lock", || !stale.exists());
    assert!(locate64_core::request_stop(env.runtime.path(), env.data.path(), "main").unwrap());
    // the stop file going away is the poll taking the request
    let stop = env.runtime.path().join("main.stop");
    until("the stop was polled", || !stop.exists());
    // release the FIFO; keep this reader open until the child is gone
    let _reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(s) = child.0.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < deadline, "the stopped Update did not end");
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.0.stdout.take().unwrap(), &mut out).unwrap();
    assert_eq!(status.code(), Some(130));
    assert!(out.contains("main: cancelled"), "{out}");
    // the stop was for `main` only: the next Database still ran
    assert!(out.contains("other: 2 entries"), "{out}");
    // a cancelled timer run is logged as such, not as an error
    let logged = fs::read_to_string(&log).unwrap();
    assert!(logged.trim_end().ends_with(" main: cancelled"), "{logged}");
    let left: Vec<_> = fs::read_dir(env.runtime.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn update_prints_no_progress_line_when_stderr_is_not_a_terminal() {
    let env = Env::new();
    populate(&env);
    env.write_config(&[("main", &env.root())]);
    let out = env.run(&["update"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(!stderr(&out).contains('\r'), "{:?}", stderr(&out));
    assert!(!stderr(&out).contains("scanning"), "{:?}", stderr(&out));
    // and the progress file is gone afterwards
    let left = fs::read_dir(env.runtime.path())
        .map(|d| d.count())
        .unwrap_or(0);
    assert_eq!(left, 0);
}

/// Search output as a sorted list of root-relative paths.
fn found(env: &Env, args: &[&str]) -> Vec<String> {
    let out = env.run(args);
    assert!(
        matches!(out.status.code(), Some(0 | 1)),
        "{args:?}: {}",
        stderr(&out)
    );
    let mut l = lines(env, &out);
    l.sort();
    l
}

#[test]
fn each_convenience_flag_gives_the_same_hits_as_the_equivalent_query_text() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    // (flag args, equivalent Query text, expected number of Hits)
    let cases: &[(&[&str], &str, usize)] = &[
        (&["--ext", "mkv"], "ext:mkv", 2),
        (&["--ext", "mkv", "--ext", "txt"], "ext:mkv,txt", 3),
        (&["--type", "dir"], "type:dir", 2),
        (&["--size", ">1K"], "size:>1K", 1),
        (&["--modified", "<1d"], "modified:<1d", 5),
        (&["--db", "main", "--ext", "txt"], "db:main ext:txt", 1),
        (&["--case", "note"], "case: note", 1),
        (&["--case", "NOTE"], "case: NOTE", 0),
        (&["-i", "NOTE"], "case: NOTE", 0),
        (&["--ext", "mkv", "clip"], "clip ext:mkv", 1),
        // The user's Query stays whole when flags are ANDed to it.
        (
            &["--ext", "mkv", "clip OR note"],
            "(clip OR note) ext:mkv",
            1,
        ),
    ];
    for (flags, equivalent, expected) in cases {
        let mut args = vec!["search"];
        args.extend_from_slice(flags);
        let flagged = found(&env, &args);
        let plain = found(&env, &["search", equivalent]);
        assert_eq!(flagged, plain, "{flags:?} vs {equivalent}");
        assert_eq!(flagged.len(), *expected, "{flags:?}");
    }
}

#[cfg_attr(
    windows,
    ignore = "file names with a quote or a backslash are not allowed on Windows"
)]
#[test]
fn flag_values_with_spaces_quotes_and_backslashes_are_quoted_in_the_translated_query() {
    let env = Env::new();
    let r = env.root();
    fs::write(r.join("a.my ext"), b"x").unwrap();
    fs::write(r.join("b.say\"hi\""), b"x").unwrap();
    fs::write(r.join("c.back\\slash"), b"x").unwrap();
    fs::write(r.join("d.plain"), b"x").unwrap();
    env.write_config_and_update();

    for (ext, expected) in [
        ("my ext", "/a.my ext"),
        ("say\"hi\"", "/b.say\"hi\""),
        ("back\\slash", "/c.back\\slash"),
    ] {
        let out = env.run(&["search", "--ext", ext]);
        assert_eq!(out.status.code(), Some(0), "{ext}: {}", stderr(&out));
        assert_eq!(lines(&env, &out), [expected], "{ext}");
    }
}

#[test]
fn several_db_flags_are_alternatives() {
    let env = Env::new();
    populate(&env);
    let other = TempDir::new().unwrap();
    fs::write(other.path().join("other.txt"), b"x").unwrap();
    let third = TempDir::new().unwrap();
    fs::write(third.path().join("third.txt"), b"x").unwrap();
    env.write_config(&[
        ("main", &env.root()),
        ("other", other.path()),
        ("third", third.path()),
    ]);
    assert_eq!(env.run(&["update"]).status.code(), Some(0));
    let out = env.run(&["search", "--db", "other", "--db", "main", "txt"]);
    assert_eq!(stdout(&out).lines().count(), 2, "{}", stdout(&out));
    assert!(!stdout(&out).contains("third"));
}

#[cfg_attr(
    windows,
    ignore = "a file name with a newline is not allowed on Windows"
)]
#[test]
fn nul_output_survives_names_with_newlines() {
    let env = Env::new();
    fs::write(env.root().join("two\nlines.txt"), b"x").unwrap();
    fs::write(env.root().join("plain.txt"), b"x").unwrap();
    env.write_config_and_update();
    let out = env.run(&["search", "-0", "txt"]);
    assert_eq!(out.status.code(), Some(0));
    let names: Vec<&[u8]> = out.stdout.split(|b| *b == 0).collect();
    // Trailing separator leaves one empty slice.
    assert_eq!(names.len(), 3);
    assert_eq!(names[2], b"");
    let root = locate64_core::canonical_published_path(env.root().to_str().unwrap());
    let mut got: Vec<String> = names[..2]
        .iter()
        .map(|n| String::from_utf8(n.to_vec()).unwrap().replace(&root, ""))
        .collect();
    got.sort();
    assert_eq!(got, ["/plain.txt", "/two\nlines.txt"]);
}

#[test]
fn json_and_ndjson_carry_every_hit_field() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    let expected_keys = [
        "btime",
        "database",
        "entry_count",
        "flags",
        "folded_name",
        "folder_size",
        "matched_via_folded_name",
        "mtime",
        "name",
        "name_match_ranges",
        "path",
        "path_match_ranges",
        "rank_class",
        "size",
        "type",
    ];
    let keys = |v: &serde_json::Value| -> Vec<String> {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };

    let out = env.run(&["search", "--json", "movie"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let hit = &v.as_array().unwrap()[0];
    assert_eq!(keys(hit), expected_keys);
    assert_eq!(hit["name"], "movie.mkv");
    assert_eq!(hit["database"], "main");
    assert_eq!(hit["type"], "file");
    assert_eq!(hit["size"], 3000);
    assert_eq!(hit["name_match_ranges"], serde_json::json!([[0, 5]]));
    assert_eq!(hit["rank_class"], "prefix");
    assert_eq!(hit["flags"]["hidden"], false);

    let out = env.run(&["search", "--ndjson", "mkv"]);
    let objs: Vec<serde_json::Value> = stdout(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(objs.len(), 2);
    assert!(objs.iter().all(|o| keys(o) == expected_keys));

    // Directories carry Folder size and Entry count.
    let out = env.run(&["search", "--json", "type:dir sub"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let dir = &v.as_array().unwrap()[0];
    assert_eq!(dir["folder_size"], 10);
    assert_eq!(dir["entry_count"], 1);
    let out = env.run(&["search", "--ndjson", "type:dir sub"]);
    let dir: serde_json::Value =
        serde_json::from_str(stdout(&out).lines().next().unwrap()).unwrap();
    assert_eq!(dir["size"], serde_json::Value::Null);
    assert_eq!(dir["folder_size"], 10);
    assert_eq!(dir["entry_count"], 1);
}

#[test]
fn columns_show_size_modified_and_path() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    let out = env.run(&["search", "--columns", "movie"]);
    let line = stdout(&out);
    let cols: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(cols[0], "3000");
    assert_eq!(cols[1].len(), 10, "date: {}", cols[1]);
    assert_eq!(cols[2].len(), 8, "time: {}", cols[2]);
    assert!(cols[3].ends_with("/movie.mkv"));
}

#[test]
fn columns_show_folder_size_in_the_size_column_for_directories() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    let out = env.run(&["search", "--columns", "type:dir sub"]);
    let line = stdout(&out);
    assert_eq!(line.lines().count(), 1, "{line}");
    let cols: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(cols[0], "10");
    assert!(cols[3].ends_with("/sub"), "{line}");
}

#[test]
fn type_dir_size_filters_folders_by_folder_size() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    // Wiring only; matching semantics are tested in core. The Root's top
    // directory (Folder size 3012) is the only folder over 1K.
    assert_eq!(found(&env, &["search", "type:dir size:>1K"]), [""]);
    assert!(found(&env, &["search", "type:dir size:>1G"]).is_empty());
}

#[test]
fn sort_reverse_limit_and_count() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    let out = env.run(&["search", ".mkv", "--sort", "size", "--reverse", "-n", "1"]);
    assert_eq!(lines(&env, &out), ["/movie.mkv"]);
    let out = env.run(&["search", ".mkv", "--sort", "size"]);
    assert_eq!(lines(&env, &out), ["/sub/clip.mkv", "/movie.mkv"]);

    let out = env.run(&["search", ".mkv", "--count"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "2\n");
    let out = env.run(&["search", "zzz.nothing", "--count"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "0\n");
}

#[test]
fn reverse_without_sort_is_a_usage_error() {
    let env = Env::new();
    env.write_config_and_update();
    assert_eq!(
        env.run(&["search", "x", "--reverse"]).status.code(),
        Some(2)
    );
}

#[test]
fn parse_errors_print_the_query_with_a_caret_and_exit_2() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    let out = env.run(&["search", "movie size:>1Q"]);
    assert_eq!(out.status.code(), Some(2));
    let err = stderr(&out);
    let query_line = err.lines().find(|l| l.contains("movie size:>1Q")).unwrap();
    let caret_line = err.lines().find(|l| l.trim() == "^").unwrap();
    // The caret sits under the byte of the bad size.
    let at = query_line.find("1Q").unwrap();
    assert!(
        (at..=at + 1).contains(&caret_line.find('^').unwrap()),
        "{err}"
    );

    // With flags, the caret still points into the user's own text.
    let out = env.run(&["search", "(movie", "--ext", "mkv"]);
    assert_eq!(out.status.code(), Some(2));
    let err = stderr(&out);
    let query_line = err.lines().find(|l| l.contains("(movie")).unwrap();
    assert!(!query_line.contains("ext:"), "{err}");
    let caret_line = err.lines().find(|l| l.trim() == "^").unwrap();
    assert_eq!(caret_line.find('^'), query_line.find('('), "{err}");

    // An unbalanced `)` cannot swallow or escape the flag clauses.
    let out = env.run(&["search", "a) (b", "--ext", "mkv"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
}

#[test]
fn bad_flag_values_and_unknown_databases_exit_2() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    assert_eq!(
        env.run(&["search", "--type", "banana"]).status.code(),
        Some(2)
    );
    assert_eq!(env.run(&["search", "--db", "nope"]).status.code(), Some(2));
}

#[test]
fn missing_config_exits_2() {
    let env = Env::new();
    let out = env.run(&["search", "x"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("config"));
}

/// The caret line's column in the error output, and the echoed Query line.
fn caret_of(out: &Output) -> (usize, String) {
    let err = stderr(out);
    let lines: Vec<&str> = err.lines().collect();
    let i = lines.iter().position(|l| l.trim() == "^").expect(&err);
    (lines[i].find('^').unwrap(), lines[i - 1].to_string())
}

#[test]
fn caret_column_counts_display_width() {
    let env = Env::new();
    env.write_config_and_update();
    // Baseline: two-column prefix, the bad size starts after `size:>`.
    let (ascii, _) = caret_of(&env.run(&["search", "ab size:>1Q"]));
    // Wide characters take two columns each.
    let (wide, line) = caret_of(&env.run(&["search", "\u{65e5} size:>1Q"]));
    assert_eq!(wide, ascii, "{line}");
    // A combining mark takes none.
    let (combining, line) = caret_of(&env.run(&["search", "a\u{301} size:>1Q"]));
    assert_eq!(combining, ascii - 1, "{line}");
    // Absolute: 2 indent + 9 (`ab size:>`) display columns.
    assert_eq!(ascii, 2 + 9);
}

#[test]
fn control_characters_in_the_query_echo_as_spaces() {
    let env = Env::new();
    env.write_config_and_update();
    let out = env.run(&["search", "a\tb\n(c"]);
    assert_eq!(out.status.code(), Some(2));
    let (col, line) = caret_of(&out);
    assert_eq!(line, "  a b (c");
    assert_eq!(col, 2 + 4);
}

#[test]
fn a_query_starting_with_a_hyphen_is_a_query_not_a_flag() {
    let env = Env::new();
    populate(&env);
    fs::write(env.root().join("other.txt"), b"x").unwrap();
    env.write_config_and_update();
    let out = env.run(&["search", "--ext", "txt", "--", "-note txt"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(lines(&env, &out), ["/other.txt"]);
    // `-n` still sets the limit, also in the attached form.
    let out = env.run(&["search", "-n", "1", "mkv"]);
    assert_eq!(stdout(&out).lines().count(), 1, "{}", stderr(&out));
    let out = env.run(&["search", "-n1", "mkv"]);
    assert_eq!(stdout(&out).lines().count(), 1, "{}", stderr(&out));
}

#[test]
fn a_misspelt_flag_is_a_usage_error_not_a_query() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    let out = env.run(&["search", "--sort", "size", "--revrse"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stdout(&out).is_empty());
}

#[test]
fn search_with_no_configured_databases_says_so() {
    let env = Env::new();
    fs::write(env.config_path(), "").unwrap();
    let out = env.run(&["search", "x"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("the config defines no databases"));
}

#[test]
fn no_usable_index_exits_2_but_a_searched_index_keeps_0_and_1() {
    let env = Env::new();
    populate(&env);
    let other = TempDir::new().unwrap();
    fs::write(other.path().join("other.txt"), b"x").unwrap();
    env.write_config(&[("main", &env.root()), ("other", other.path())]);

    // Nothing updated yet.
    let out = env.run(&["search", "x"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("locate64 update"));
    assert_eq!(env.run(&["search", "x", "--count"]).status.code(), Some(2));

    assert_eq!(env.run(&["update", "other"]).status.code(), Some(0));
    // `main` still has no Index: a warning, but `other` is searched.
    let hit = env.run(&["search", "other"]);
    assert_eq!(hit.status.code(), Some(0));
    assert!(stderr(&hit).contains("locate64 update main"));
    assert_eq!(env.run(&["search", "zzz"]).status.code(), Some(1));
    // Restricted to the Database without an Index.
    assert_eq!(
        env.run(&["search", "x", "--db", "main"]).status.code(),
        Some(2)
    );
    assert_eq!(
        env.run(&["search", "other", "--db", "other"]).status.code(),
        Some(0)
    );
}

#[test]
fn count_carries_its_warnings() {
    let env = Env::new();
    populate(&env);
    let other = TempDir::new().unwrap();
    fs::write(other.path().join("other.txt"), b"x").unwrap();
    env.write_config(&[("main", &env.root()), ("other", other.path())]);
    assert_eq!(env.run(&["update", "other"]).status.code(), Some(0));
    let out = env.run(&["search", "txt", "--count"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "1\n");
    assert!(
        stderr(&out).contains("locate64 update main"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn count_conflicts_with_limit_sort_and_formats() {
    let env = Env::new();
    env.write_config_and_update();
    for extra in [&["-n", "1"][..], &["--sort", "size"], &["--json"], &["-0"]] {
        let mut args = vec!["search", "x", "--count"];
        args.extend_from_slice(extra);
        assert_eq!(env.run(&args).status.code(), Some(2), "{extra:?}");
    }
}

#[test]
fn update_dedupes_database_names() {
    let env = Env::new();
    populate(&env);
    env.write_config(&[("main", &env.root())]);
    let out = env.run(&["update", "main", "main"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).matches("updating main").count(), 1);
}

#[test]
fn a_closed_stdout_pipe_does_not_panic() {
    let env = Env::new();
    populate(&env);
    env.write_config_and_update();
    for args in [
        &["search", "mkv", "--count"][..],
        &["search", "mkv"],
        &["update"],
    ] {
        let mut child = env
            .command(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        let out = child.wait_with_output().unwrap();
        assert_ne!(out.status.code(), Some(101), "{args:?}: {}", stderr(&out));
    }
}

#[test]
fn serve_fails_cleanly_on_an_invalid_seed() {
    let dir = TempDir::new().unwrap();
    let seed = dir.path().join("seed.toml");
    fs::write(
        &seed,
        "[databases.docs]\n[[databases.docs.roots]]\nscan_path = 'relative'\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--config")
        .arg(&seed)
        .arg("--data-dir")
        .arg(dir.path().join("data"))
        .arg("serve")
        .env_remove("LOCATE64_DATA_DIR")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("error:") && err.contains("docs"), "{err}");
}

#[test]
fn serve_starts_from_the_environment_alone_and_answers_healthz() {
    use std::io::{BufRead, BufReader, Read, Write};
    let dir = TempDir::new().unwrap();
    let mut child = KillOnDrop(
        Command::new(env!("CARGO_BIN_EXE_locate64"))
            .arg("serve")
            .env("LOCATE64_DATA_DIR", dir.path())
            .env("LOCATE64_BIND", "127.0.0.1:0")
            .env("LOCATE64_TLS", "off")
            .env("LOCATE64_ADMIN_PASSWORD", "pw")
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    // other start-up lines (such as "ffmpeg: <path>") may come first
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = lines
        .by_ref()
        .map_while(Result::ok)
        .find(|l| l.contains("listening on"))
        .expect("the Server announced its address");
    let addr = line.trim().rsplit("http://").next().unwrap().to_string();
    let mut tcp = std::net::TcpStream::connect(&addr).unwrap();
    tcp.write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut reply = String::new();
    tcp.read_to_string(&mut reply).unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(reply.starts_with("HTTP/1.1 200"), "{line} / {reply}");
}

// unix only: elsewhere the data dir default is the platform one (`%APPDATA%` on
// Windows), which `XDG_DATA_HOME` does not redirect, so a run would write into
// the real user's directory.
#[cfg(unix)]
#[test]
fn serve_defaults_to_its_own_subdirectory_of_the_data_dir() {
    use std::io::{BufRead, BufReader};
    let dir = TempDir::new().unwrap();
    let mut child = KillOnDrop(
        Command::new(env!("CARGO_BIN_EXE_locate64"))
            .arg("serve")
            .env("XDG_DATA_HOME", dir.path())
            .env("LOCATE64_BIND", "127.0.0.1:0")
            .env("LOCATE64_ADMIN_PASSWORD", "pw")
            .env_remove("LOCATE64_DATA_DIR")
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = lines
        .by_ref()
        .map_while(Result::ok)
        .find(|l| l.contains("listening on"))
        .expect("the Server started listening");
    child.kill().unwrap();
    child.wait().unwrap();
    // `locate64 update` writes its Index files directly in <data dir>/locate64
    assert!(
        dir.path().join("locate64/server/state.sqlite3").exists(),
        "{line}"
    );
    assert!(!dir.path().join("locate64/state.sqlite3").exists());
}

/// Starts `locate64 serve` with the given extra arguments and environment,
/// and returns the child with a channel of its stderr lines. The caller must
/// kill the child.
fn spawn_serve(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> (KillOnDrop, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, BufReader};
    let mut command = Command::new(env!("CARGO_BIN_EXE_locate64"));
    command
        .arg("serve")
        .args(args)
        // a developer shell may be under systemd or have a level set
        .env_remove("JOURNAL_STREAM")
        .env_remove("LOCATE64_LOG")
        .env("LOCATE64_DATA_DIR", dir)
        .env("LOCATE64_BIND", "127.0.0.1:0")
        .env("LOCATE64_ADMIN_PASSWORD", "pw")
        .stderr(std::process::Stdio::piped());
    for (k, v) in env {
        command.env(k, v);
    }
    let mut child = KillOnDrop(command.spawn().unwrap());
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    (child, rx)
}

/// The stderr lines up to and including the "listening on" one (waiting at
/// most 20 seconds in all).
fn lines_until_listening(rx: &std::sync::mpsc::Receiver<String>) -> Vec<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut lines = Vec::new();
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        let Ok(line) = rx.recv_timeout(left) else {
            break;
        };
        let done = line.contains("listening on");
        lines.push(line);
        if done {
            return lines;
        }
    }
    panic!("the Server did not start listening: {lines:?}");
}

#[test]
fn serve_with_insecure_http_answers_plain_http() {
    use std::io::{Read, Write};
    let dir = TempDir::new().unwrap();
    let (mut child, rx) = spawn_serve(dir.path(), &["--insecure-http"], &[]);
    let lines = lines_until_listening(&rx);
    let listening = lines.last().unwrap();
    let addr = listening
        .trim()
        .rsplit("http://")
        .next()
        .unwrap()
        .to_string();
    assert!(listening.contains("http://") && !listening.contains("https://"));
    let mut tcp = std::net::TcpStream::connect(&addr).unwrap();
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    tcp.write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut reply = String::new();
    tcp.read_to_string(&mut reply).unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
}

#[test]
fn serve_without_tls_settings_uses_https_and_prints_the_fingerprint() {
    let dir = TempDir::new().unwrap();
    let (mut child, rx) = spawn_serve(dir.path(), &[], &[]);
    let lines = lines_until_listening(&rx);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        has_line(&lines, "TLS certificate SHA-256 fingerprint: "),
        "{lines:?}"
    );
    assert!(lines.last().unwrap().contains("https://"), "{lines:?}");
}

#[cfg(unix)]
#[test]
fn serve_stops_promptly_on_sigterm() {
    let dir = TempDir::new().unwrap();
    let (mut child, rx) = spawn_serve(dir.path(), &["--insecure-http"], &[]);
    lines_until_listening(&rx);
    let sent = Command::new("kill")
        .arg("-TERM")
        .arg(child.id().to_string())
        .status()
        .unwrap();
    assert!(sent.success());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() > deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the Server did not stop after SIGTERM");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(status.success(), "{status:?}");
}

/// The address in a "listening on <scheme>://<addr>" line.
fn listening_addr(lines: &[String]) -> String {
    let last = lines.last().unwrap();
    last.trim().rsplit("://").next().unwrap().to_string()
}

fn run_healthcheck(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_locate64"));
    c.arg("healthcheck")
        .args(args)
        .env_remove("LOCATE64_BIND")
        .env_remove("LOCATE64_TLS")
        .env_remove("LOCATE64_BASE_PATH")
        .env("LOCATE64_DATA_DIR", std::env::temp_dir());
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().unwrap()
}

#[test]
fn healthcheck_exits_0_when_the_server_is_up_and_1_when_not() {
    let dir = TempDir::new().unwrap();
    let (mut child, rx) = spawn_serve(dir.path(), &["--insecure-http"], &[]);
    let addr = listening_addr(&lines_until_listening(&rx));
    let up = run_healthcheck(&["--url", &format!("http://{addr}/healthz")], &[]);
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(up.status.code(), Some(0), "{}", stderr(&up));
    let down = run_healthcheck(&["--url", &format!("http://{addr}/healthz")], &[]);
    assert_eq!(down.status.code(), Some(1), "{}", stderr(&down));
}

#[test]
fn healthcheck_without_a_url_follows_bind_tls_and_base_path_from_the_environment() {
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port().to_string()
    };
    let bind = format!("0.0.0.0:{port}");
    let dir = TempDir::new().unwrap();
    let env = [
        ("LOCATE64_BASE_PATH", "/lc"),
        ("LOCATE64_BIND", bind.as_str()),
    ];
    let (mut child, rx) = spawn_serve(dir.path(), &["--insecure-http"], &env);
    lines_until_listening(&rx);
    let up = run_healthcheck(
        &[],
        &[
            ("LOCATE64_TLS", "off"),
            ("LOCATE64_BASE_PATH", "/lc/"),
            ("LOCATE64_BIND", &bind),
        ],
    );
    // the base path is missing, so /healthz is a 404
    let wrong_path = run_healthcheck(&[], &[("LOCATE64_TLS", "off"), ("LOCATE64_BIND", &bind)]);
    // the Server speaks plain HTTP but the environment says TLS
    let wrong_tls = run_healthcheck(
        &[],
        &[("LOCATE64_BASE_PATH", "/lc"), ("LOCATE64_BIND", &bind)],
    );
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(up.status.code(), Some(0), "{}", stderr(&up));
    assert_eq!(wrong_path.status.code(), Some(1));
    assert_eq!(wrong_tls.status.code(), Some(1));
}

#[test]
fn healthcheck_accepts_the_self_signed_certificate() {
    let dir = TempDir::new().unwrap();
    let (mut child, rx) = spawn_serve(dir.path(), &[], &[]);
    let addr = listening_addr(&lines_until_listening(&rx));
    let up = run_healthcheck(&["--url", &format!("https://{addr}/healthz")], &[]);
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(up.status.code(), Some(0), "{}", stderr(&up));
}

#[test]
fn healthcheck_exits_1_for_unusable_settings_or_a_bad_url() {
    let bad_bind = run_healthcheck(&[], &[("LOCATE64_BIND", "not-an-address")]);
    assert_eq!(bad_bind.status.code(), Some(1), "{}", stderr(&bad_bind));
    assert!(
        stderr(&bad_bind).starts_with("unhealthy:"),
        "{}",
        stderr(&bad_bind)
    );
    for url in [
        "ftp://x/healthz",
        "http://",
        "http://[::1/healthz",
        "http://h:port/",
    ] {
        let out = run_healthcheck(&["--url", url], &[]);
        assert_eq!(out.status.code(), Some(1), "{url}: {}", stderr(&out));
    }
}

/// The Server re-runs its own executable as the SVG renderer, so the
/// shipped binary carries that hidden mode (and does not list it).
#[test]
fn the_binary_renders_an_svg_in_its_hidden_mode() {
    use std::io::Write;
    use std::process::Stdio;
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="100">
        <rect width="400" height="100" fill="#0000ff"/></svg>"##;
    let run = |args: &[&str], input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_locate64"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // a run that fails on its arguments may exit before reading stdin
        if let Err(e) = child.stdin.take().unwrap().write_all(input) {
            assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
        }
        child.wait_with_output().unwrap()
    };
    let out = run(&["__svg-render", "128", "1000000", "5"], svg);
    assert!(out.status.success());
    // a tag byte, then a WebP (the drawing has an alpha channel), 128x32
    assert_eq!(out.stdout[0], b'W');
    assert_eq!(&out.stdout[1..5], b"RIFF");
    // arguments that are not three integers, or a bucket that is not one, fail
    for args in [
        &["__svg-render", "128", "1000000"][..],
        &["__svg-render", "128", "x", "5"],
        &["__svg-render", "100", "1000000", "5"],
    ] {
        assert!(!run(args, svg).status.success(), "{args:?}");
    }
    assert!(
        !run(&["__svg-render", "128", "1000000", "5"], b"not svg")
            .status
            .success()
    );
    // the mode is not part of the command line the parser knows
    let help = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&help.stdout).contains("svg-render"));
}

#[test]
fn update_prints_the_number_of_excluded_directories() {
    let env = Env::new();
    populate(&env);
    fs::create_dir_all(env.root().join("a/node_modules/x")).unwrap();
    fs::create_dir(env.root().join("node_modules")).unwrap();
    let text = format!(
        "[databases.main]\n[[databases.main.roots]]\nscan_path = '{}'\nexclude = ['node_modules']\n",
        env.root().display()
    );
    fs::write(env.config_path(), text).unwrap();
    let up = env.run(&["update"]);
    assert_eq!(up.status.code(), Some(0), "{}", stderr(&up));
    assert!(
        stdout(&up).contains("skipped 2 excluded directories"),
        "{}",
        stdout(&up)
    );
}

#[test]
fn version_prints_semver_commit_and_target() {
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let line = text.trim_end();
    // "locate64 0.1.0 (commit 1a2b3c4d5e6f, x86_64-unknown-linux-gnu)"
    let rest = line.strip_prefix("locate64 ").expect(line);
    let (semver, rest) = rest.split_once(" (commit ").expect(line);
    assert_eq!(semver, env!("CARGO_PKG_VERSION"));
    let (commit, rest) = rest.split_once(", ").expect(line);
    assert!(
        commit == "unknown"
            || (commit.len() == 12 && commit.chars().all(|c| c.is_ascii_hexdigit())),
        "{line}"
    );
    let target = rest.strip_suffix(')').expect(line);
    assert!(target.starts_with(std::env::consts::ARCH), "{line}");
}

/// Runs `locate64 serve --insecure-http` (plus `args`) on a free port until
/// `/healthz` answers, stops it, and returns every line it wrote to stderr.
fn serve_log(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Vec<String> {
    // the port is free when it is picked, but another test's Server may take it
    // before this one binds it: then this one exits, and another port is tried
    for _ in 0..5 {
        if let Some(lines) = serve_log_once(dir, args, env) {
            return lines;
        }
    }
    panic!("the Server exits at the start, whatever the port");
}

/// `serve_log` on one port; `None` when the Server exited by itself.
fn serve_log_once(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Option<Vec<String>> {
    use std::io::{Read, Write};
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let bind = format!("127.0.0.1:{port}");
    let mut all_args = vec!["--insecure-http"];
    all_args.extend_from_slice(args);
    let mut all_env = vec![("LOCATE64_BIND", bind.as_str())];
    all_env.extend_from_slice(env);
    let (mut child, rx) = spawn_serve(dir, &all_args, &all_env);
    let mut exited = false;
    until("the Server answers /healthz", || {
        // who answers is this Server only as long as it runs
        exited = child.try_wait().unwrap().is_some();
        if exited {
            return true;
        }
        let Ok(mut tcp) = std::net::TcpStream::connect(&bind) else {
            return false;
        };
        let _ = tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        let _ = tcp.write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        let mut reply = String::new();
        let _ = tcp.read_to_string(&mut reply);
        // a Server that lost the port may still have been starting above
        reply.starts_with("HTTP/1.1 200") && child.try_wait().unwrap().is_none()
    });
    if exited {
        return None;
    }
    stop_serve(&mut child);
    let mut lines = Vec::new();
    while let Ok(line) = rx.recv_timeout(std::time::Duration::from_secs(5)) {
        lines.push(line);
    }
    Some(lines)
}

/// Stops a spawned Server so that every line it logged is in the pipe: with
/// SIGTERM it shuts down and exits by itself. A kill as soon as /healthz
/// answers can beat the "listening on" line, which is logged after the accept
/// loop has started, so a busy machine lost it now and then. Windows has no
/// SIGTERM to send, and keeps that race.
#[cfg(unix)]
fn stop_serve(child: &mut KillOnDrop) {
    let sent = Command::new("kill")
        .arg("-TERM")
        .arg(child.id().to_string())
        .status()
        .unwrap();
    assert!(sent.success());
    until("the Server exits after SIGTERM", || {
        child.try_wait().unwrap().is_some()
    });
}

#[cfg(not(unix))]
fn stop_serve(child: &mut KillOnDrop) {
    child.kill().unwrap();
    child.wait().unwrap();
}

fn has_line(lines: &[String], text: &str) -> bool {
    lines.iter().any(|l| l.contains(text))
}

/// Lines a dependency wrote: `<target>: <message>` with a module path as target.
fn dependency_lines(lines: &[String]) -> Vec<&String> {
    lines
        .iter()
        .filter(|l| {
            let text = l.split_once(' ').map_or(l.as_str(), |(_, rest)| rest);
            text.split_once(": ")
                .is_some_and(|(target, _)| target.contains("::") && !target.contains(' '))
        })
        .collect()
}

/// Starts the Server with no Admin password, so that it logs a setup token.
const NO_ADMIN_PASSWORD: (&str, &str) = ("LOCATE64_ADMIN_PASSWORD", "");

/// Whether `line` starts with a `YYYY-MM-DDTHH:MM:SSZ ` stamp.
fn has_utc_stamp(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() > 20
        && b[..20].iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
        && b[20] == b' '
}

#[test]
fn serve_logs_its_lines_at_the_default_level_with_a_utc_stamp() {
    let dir = TempDir::new().unwrap();
    let lines = serve_log(dir.path(), &[], &[NO_ADMIN_PASSWORD]);
    assert!(
        has_line(&lines, "Admin setup token (one-time): "),
        "{lines:?}"
    );
    assert!(
        has_line(&lines, "locate64 server listening on http://"),
        "{lines:?}"
    );
    assert!(lines.iter().all(|l| has_utc_stamp(l)), "{lines:?}");
    assert!(
        !has_line(&lines, "log filter"),
        "debug is hidden: {lines:?}"
    );
}

#[test]
fn serve_under_the_journal_writes_lines_without_a_stamp() {
    let dir = TempDir::new().unwrap();
    let lines = serve_log(dir.path(), &[], &[("JOURNAL_STREAM", "8:1234")]);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("locate64 server listening on http://")),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|l| has_utc_stamp(l)), "{lines:?}");
}

#[test]
fn serve_quiet_hides_info_lines_but_keeps_warnings() {
    let dir = TempDir::new().unwrap();
    // a trusted header without trusted proxies is warned about at start
    let env = [("LOCATE64_TRUSTED_HEADER", "X-Forwarded-User")];
    let lines = serve_log(dir.path(), &["-q"], &env);
    assert!(
        has_line(&lines, "warning: a trusted auth header"),
        "{lines:?}"
    );
    assert!(!has_line(&lines, "listening on"), "{lines:?}");
    // the setup token is a warning: -q still says how to set up the Admin
    let fresh = TempDir::new().unwrap();
    let lines = serve_log(fresh.path(), &["-q"], &[NO_ADMIN_PASSWORD]);
    assert!(
        has_line(&lines, "Admin setup token (one-time): "),
        "{lines:?}"
    );
    assert!(!has_line(&lines, "listening on"), "{lines:?}");
    let lines = serve_log(dir.path(), &["-q"], &[]);
    assert!(
        has_line(&lines, "Admin password is already set"),
        "{lines:?}"
    );
    let lines = serve_log(dir.path(), &[], &env);
    assert!(
        has_line(&lines, "warning: a trusted auth header"),
        "{lines:?}"
    );
    assert!(has_line(&lines, "listening on"), "{lines:?}");
}

#[test]
fn serve_verbose_shows_debug_events() {
    let dir = TempDir::new().unwrap();
    let lines = serve_log(dir.path(), &["-v"], &[]);
    assert!(has_line(&lines, "log filter: "), "{lines:?}");
    assert!(has_line(&lines, "listening on"), "{lines:?}");
    // -v is for our crates (the dependencies write nothing at trace in this build, so the
    // unit tests in logging.rs carry the proof that they are hidden)
    assert!(dependency_lines(&lines).is_empty(), "{lines:?}");
    let lines = serve_log(dir.path(), &["-vv"], &[]);
    assert!(has_line(&lines, "log filter: trace"), "{lines:?}");
}

#[test]
fn serve_honours_locate64_log_as_a_level_or_a_filter() {
    let dir = TempDir::new().unwrap();
    let lines = serve_log(dir.path(), &[], &[("LOCATE64_LOG", "debug,hyper=info")]);
    assert!(
        has_line(&lines, "log filter: ") && has_line(&lines, "hyper=info"),
        "{lines:?}"
    );
    let lines = serve_log(dir.path(), &[], &[("LOCATE64_LOG", "warn")]);
    assert!(!has_line(&lines, "listening on"), "{lines:?}");
}

#[test]
fn serve_takes_log_level_from_the_seed_file_and_environment_then_flags_override_it() {
    let dir = TempDir::new().unwrap();
    let seed = dir.path().join("seed.toml");
    fs::write(&seed, "log_level = \"debug\"\n").unwrap();
    let seed_arg = seed.to_str().unwrap();
    let lines = serve_log(dir.path(), &["--config", seed_arg], &[]);
    assert!(has_line(&lines, "log filter: locate64=debug"), "{lines:?}");
    // a bare level in the seed file is for our crates alone
    assert!(dependency_lines(&lines).is_empty(), "{lines:?}");
    // the environment beats the seed file
    let env = [("LOCATE64_LOG", "warn")];
    let lines = serve_log(dir.path(), &["--config", seed_arg], &env);
    assert!(!has_line(&lines, "log filter"), "{lines:?}");
    assert!(!has_line(&lines, "listening on"), "{lines:?}");
    // and a flag beats both
    let lines = serve_log(dir.path(), &["--config", seed_arg, "-q"], &[]);
    assert!(!has_line(&lines, "log filter"), "{lines:?}");
    assert!(!has_line(&lines, "listening on"), "{lines:?}");
    let lines = serve_log(dir.path(), &["--config", seed_arg, "-v"], &env);
    assert!(has_line(&lines, "log filter: locate64=debug"), "{lines:?}");
}

#[test]
fn a_log_filter_that_does_not_parse_stops_serve_with_an_error() {
    let dir = TempDir::new().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("serve")
        .env("LOCATE64_DATA_DIR", dir.path())
        .env("LOCATE64_LOG", "loud[")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("error:") && err.contains("loud["), "{err}");
}

#[test]
fn serve_logs_a_startup_summary_naming_the_sources_and_quiet_hides_it() {
    let dir = TempDir::new().unwrap();
    let other = TempDir::new().unwrap();
    let seed = dir.path().join("seed.toml");
    fs::write(&seed, "server_name = \"seeded\"\n").unwrap();
    let seed_arg = seed.to_str().unwrap();
    let lines = serve_log(dir.path(), &["--config", seed_arg], &[]);
    assert!(
        has_line(
            &lines,
            &format!(
                "Server data directory: {} (from LOCATE64_DATA_DIR)",
                dir.path().display()
            )
        ),
        "{lines:?}"
    );
    assert!(
        has_line(&lines, &format!("Seed file: {seed_arg}")),
        "{lines:?}"
    );
    assert!(has_line(&lines, "Base path: none (default)"), "{lines:?}");
    // the flag beats the variable
    let flag = other.path().to_str().unwrap();
    let lines = serve_log(dir.path(), &["--data-dir", flag], &[]);
    assert!(
        has_line(
            &lines,
            &format!("Server data directory: {flag} (from --data-dir)")
        ),
        "{lines:?}"
    );
    assert!(has_line(&lines, "Seed file: none"), "{lines:?}");
    // -q hides the summary
    let lines = serve_log(dir.path(), &["-q"], &[]);
    assert!(!has_line(&lines, "Server data directory"), "{lines:?}");
}

#[test]
fn serve_insecure_http_names_its_flag_as_the_tls_source() {
    let dir = TempDir::new().unwrap();
    // `serve_log` always passes `--insecure-http`
    let lines = serve_log(dir.path(), &[], &[]);
    assert!(
        has_line(&lines, "TLS: off (from --insecure-http)"),
        "{lines:?}"
    );
}

#[test]
fn update_says_which_config_file_and_data_directory_it_uses() {
    let env = Env::new();
    env.write_config(&[("main", &env.root())]);
    let out = env.run(&["update"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(
        err.contains(&format!(
            "Config file: {} (from --config)\n",
            env.config_path().display()
        )),
        "{err}"
    );
    assert!(
        err.contains(&format!(
            "Local data directory: {} (from --data-dir)\n",
            env.data.path().display()
        )),
        "{err}"
    );
    // quiet: only warnings and errors
    let quiet = env.run(&["-q", "update"]);
    assert_eq!(quiet.status.code(), Some(0), "{}", stderr(&quiet));
    assert!(
        !stderr(&quiet).contains("Config file"),
        "{}",
        stderr(&quiet)
    );
}

#[test]
fn search_is_silent_on_stderr_until_verbose_and_keeps_hits_on_stdout() {
    let env = Env::new();
    fs::write(env.root().join("needle.txt"), "x").unwrap();
    env.write_config_and_update();
    let out = env.run(&["search", "needle"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stderr(&out), "");
    assert!(stdout(&out).contains("needle.txt"));
    let verbose = env.run(&["-v", "search", "needle"]);
    let err = stderr(&verbose);
    assert!(err.contains("Config file: "), "{err}");
    assert!(err.contains("Local data directory: "), "{err}");
    assert!(!stdout(&verbose).contains("Config file"));
}

#[test]
fn a_timer_update_log_records_the_directories_it_used() {
    let env = Env::new();
    env.write_config(&[("main", &env.root())]);
    let log = env.cfg.path().join("update.log");
    let out = env.run(&["update", "--log", log.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    for l in &lines {
        assert_eq!(l.find('Z'), Some(19), "{text}");
    }
    assert!(
        lines[0].ends_with(&format!(
            "Z Config file: {} (from --config)",
            env.config_path().display()
        )),
        "{text}"
    );
    assert!(
        lines[1].contains("Z Local data directory: ") && lines[1].ends_with("(from --data-dir)"),
        "{text}"
    );
    assert!(lines[2].ends_with("Z ok"), "{text}");
}

#[test]
fn update_log_records_the_directories_even_when_the_level_hides_them_on_stderr() {
    let env = Env::new();
    env.write_config(&[("main", &env.root())]);
    let log = env.cfg.path().join("update.log");
    let out = env
        .command(&["-q", "update", "--log", log.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!stderr(&out).contains("Config file"), "{}", stderr(&out));
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("Z Config file: "), "{text}");
    assert!(text.contains("Z Local data directory: "), "{text}");
}

#[cfg(target_os = "linux")]
#[test]
fn errors_prints_the_last_updates_error_list() {
    use std::os::unix::ffi::OsStrExt;
    let env = Env::new();
    let bad = env.root().join(std::ffi::OsStr::from_bytes(b"bad-\xff"));
    if fs::create_dir(&bad).is_err() {
        return;
    }
    env.write_config_and_update();

    let out = env.run(&["errors", "main"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!(
            "{}/bad-\u{fffd}: name is not valid UTF-8; skipped\n",
            env.root().display()
        )
    );
}

#[cfg(target_os = "linux")]
#[test]
fn errors_writes_a_newline_in_a_path_as_two_characters() {
    use std::os::unix::ffi::OsStrExt;
    let env = Env::new();
    let bad = env.root().join(std::ffi::OsStr::from_bytes(b"a\nb\r\xff"));
    if fs::create_dir(&bad).is_err() {
        return;
    }
    env.write_config_and_update();

    let out = env.run(&["errors", "main"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!(
            "{}/a\\nb\\r{}: name is not valid UTF-8; skipped\n",
            env.root().display(),
            '\u{fffd}'
        )
    );
}

#[test]
fn errors_prints_nothing_without_an_error_list() {
    let env = Env::new();
    env.write_config_and_update();
    let out = env.run(&["errors", "main"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), "");
}

#[test]
fn errors_fails_on_an_unknown_database() {
    let env = Env::new();
    env.write_config_and_update();
    let out = env.run(&["errors", "nope"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("unknown database `nope`"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn errors_fails_on_a_list_it_cannot_read() {
    let env = Env::new();
    env.write_config_and_update();
    fs::write(env.data.path().join("main.errors.zst"), b"damaged").unwrap();
    let out = env.run(&["errors", "main"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(stdout(&out), "");
}

#[test]
fn update_warns_when_the_error_list_cannot_be_replaced() {
    let env = Env::new();
    env.write_config(&[("main", &env.root())]);
    // a non-empty directory where the list goes
    fs::create_dir_all(env.data.path().join("main.errors.zst/x")).unwrap();
    let out = env.run(&["update"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let err = stderr(&out);
    let warning = err
        .lines()
        .find(|l| l.contains("error list"))
        .unwrap_or_else(|| panic!("no warning in {err:?}"));
    // the GUI must not read it as a path the Update could not scan
    assert_eq!(locate64_core::parse_path_error_line(warning), None);
}
