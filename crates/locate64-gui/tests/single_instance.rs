//! One GUI per user: a second launch forwards its link to the first and
//! exits. The two "processes" are re-runs of this test binary (the
//! `child_*` tests, which do nothing unless their role variable is set).
#![cfg(unix)]

use locate64_gui::single_instance::{Launch, Timing, acquire, acquire_with};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(15);
const LOCK_FILE: &str = "locate64-gui.lock";
const SOCKET_FILE: &str = "locate64-gui.sock";

/// Takes the lock another instance would hold; it is held while the file lives.
fn hold_lock(dir: &Path) -> std::fs::File {
    use std::os::unix::io::AsRawFd;
    let lock = std::fs::File::create(dir.join(LOCK_FILE)).unwrap();
    // SAFETY: the descriptor is open.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    lock
}

fn role() -> Option<String> {
    std::env::var("L64_SI_ROLE").ok()
}

fn runtime_dir() -> PathBuf {
    PathBuf::from(std::env::var("L64_SI_DIR").unwrap())
}

/// The first instance: reports readiness, then the first message it gets.
#[test]
fn child_primary() {
    if role().as_deref() != Some("primary") {
        return;
    }
    let Launch::Primary(primary) = acquire(&runtime_dir(), "").unwrap() else {
        println!("L64 NOT-PRIMARY");
        return;
    };
    let (tx, rx) = channel();
    primary.listen(move |m| {
        let _ = tx.send(m);
    });
    println!("L64 READY");
    match rx.recv_timeout(WAIT) {
        Ok(m) => println!("L64 GOT {m}"),
        Err(_) => println!("L64 TIMEOUT"),
    }
}

/// A later launch with a link.
#[test]
fn child_secondary() {
    if role().as_deref() != Some("secondary") {
        return;
    }
    let link = std::env::var("L64_SI_LINK").unwrap();
    match acquire(&runtime_dir(), &link).unwrap() {
        Launch::Forwarded => println!("L64 FORWARDED"),
        Launch::Primary(_) => println!("L64 PRIMARY"),
    }
}

/// What follows `L64 ` on a line (the harness prints `test name ... ` before it).
fn marker(line: &str) -> Option<String> {
    line.split_once("L64 ").map(|(_, m)| m.trim().to_string())
}

/// A spawned test process, killed and reaped on drop so a failing test
/// leaves none behind.
struct KillOnDrop(Child);

impl std::ops::Deref for KillOnDrop {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for KillOnDrop {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn(role: &str, dir: &Path, link: &str, test: &str) -> KillOnDrop {
    // Test names carry this module's path inside the one test binary.
    let test = format!(
        "{}::{test}",
        module_path!().split_once("::").map_or("", |(_, m)| m)
    );
    KillOnDrop(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test, "--nocapture", "--test-threads=1"])
            .env("L64_SI_ROLE", role)
            .env("L64_SI_DIR", dir)
            .env("L64_SI_LINK", link)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    )
}

/// Waits for the child to exit, killing it after `WAIT`; its `L64 ` lines.
fn finish(mut child: KillOnDrop) -> (bool, Vec<String>) {
    let out = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        BufReader::new(out)
            .lines()
            .map_while(Result::ok)
            .filter_map(|l| marker(&l))
            .collect::<Vec<_>>()
    });
    let start = Instant::now();
    let ok = loop {
        match child.try_wait().unwrap() {
            Some(status) => break status.success(),
            None if start.elapsed() > WAIT => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    (ok, reader.join().unwrap())
}

/// Reads the primary's stdout until `READY` (bounded by the harness' timeout).
fn wait_ready(child: &mut Child) -> BufReader<std::process::ChildStdout> {
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let start = Instant::now();
    loop {
        let mut line = String::new();
        if out.read_line(&mut line).unwrap() == 0 || start.elapsed() > WAIT {
            panic!("the first instance never became ready");
        }
        if marker(&line).as_deref() == Some("READY") {
            return out;
        }
    }
}

#[test]
fn a_second_process_forwards_its_link_to_the_first_and_exits() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = spawn("primary", dir.path(), "", "child_primary");
    let first_out = wait_ready(&mut first);

    let link = "locate64://reveal?server=http%3A%2F%2Fa&db=d&path=%2Fx";
    let (ok, lines) = finish(spawn("secondary", dir.path(), link, "child_secondary"));
    assert!(ok, "the second launch did not exit cleanly");
    assert_eq!(lines, ["FORWARDED"]);

    // The first instance got the link.
    let mut got = String::new();
    for line in first_out.lines().map_while(Result::ok) {
        if let Some(m) = marker(&line) {
            got = m;
            break;
        }
    }
    assert_eq!(got, format!("GOT {link}"));
    let _ = first.wait();
}

#[test]
fn the_first_launch_becomes_the_instance() {
    let dir = tempfile::tempdir().unwrap();
    let (ok, lines) = finish(spawn("secondary", dir.path(), "x", "child_secondary"));
    assert!(ok);
    assert_eq!(lines, ["PRIMARY"]);
}

#[test]
fn a_stale_socket_from_a_dead_instance_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    // A first instance that ends right away leaves its socket file behind.
    let (ok, lines) = finish(spawn("secondary", dir.path(), "x", "child_secondary"));
    assert!(ok && lines == ["PRIMARY"]);
    let (ok, lines) = finish(spawn("secondary", dir.path(), "y", "child_secondary"));
    assert!(ok);
    assert_eq!(lines, ["PRIMARY"]);
}

#[test]
fn a_launch_without_a_link_forwards_an_empty_message() {
    let dir = tempfile::tempdir().unwrap();
    let Launch::Primary(primary) = acquire(dir.path(), "").unwrap() else {
        panic!("not the first launch");
    };
    let (tx, rx) = channel();
    primary.listen(move |m| {
        let _ = tx.send(m);
    });
    // Same process, but a different launch: the lock is per open file.
    match acquire(dir.path(), "").unwrap() {
        Launch::Forwarded => {}
        Launch::Primary(_) => panic!("two primaries"),
    }
    assert_eq!(rx.recv_timeout(WAIT).unwrap(), "");
}

/// The waits of a test: short, so that "too slow" is quick to reach.
fn quick() -> Timing {
    Timing {
        peer_timeout: Duration::from_millis(100),
        connect_wait: Duration::from_millis(150),
        ack_wait: WAIT,
        retry: Duration::from_millis(5),
    }
}

fn listening_with(dir: &Path, timing: Timing) -> std::sync::mpsc::Receiver<String> {
    let Launch::Primary(primary) = acquire_with(dir, "", timing).unwrap() else {
        panic!("not the first launch");
    };
    let (tx, rx) = channel();
    primary.listen(move |m| {
        let _ = tx.send(m);
    });
    rx
}

fn listening(dir: &Path) -> std::sync::mpsc::Receiver<String> {
    listening_with(dir, Timing::default())
}

#[test]
fn a_second_launch_waits_for_a_first_that_is_slow_to_start() {
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    // The first instance holds the lock and has bound the socket, but
    // accepts only after longer than a peer may take to send.
    let _lock = hold_lock(dir.path());
    let listener = std::os::unix::net::UnixListener::bind(dir.path().join(SOCKET_FILE)).unwrap();
    let path = dir.path().to_path_buf();
    // A peer timeout of a few ms, so that waiting past it takes no time.
    let timing = Timing {
        peer_timeout: Duration::from_millis(5),
        ..quick()
    };
    let second = std::thread::spawn(move || acquire_with(&path, "late link", timing));
    // The second launch has connected once this returns; it now waits to be
    // taken. (No event says that a timer did not fire, so this waits for
    // three peer timeouts, 15 ms.)
    let (mut conn, _) = listener.accept().unwrap();
    std::thread::sleep(3 * timing.peer_timeout);
    let mut message = String::new();
    conn.read_to_string(&mut message).unwrap();
    drop(conn); // taking the message
    match second.join().unwrap().unwrap() {
        Launch::Forwarded => {}
        Launch::Primary(_) => panic!("a second instance started"),
    }
    assert_eq!(message, "late link");
}

#[test]
fn a_peer_that_never_finishes_does_not_stall_the_next_launch_for_long() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let rx = listening_with(dir.path(), quick());
    let socket = dir.path().join(SOCKET_FILE);
    let mut slow = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    // Trickles bytes until the first instance hangs up on it (bounded, so a
    // first instance that never does fails the test instead of hanging it).
    let trickle = std::thread::spawn(move || {
        for _ in 0..2000 {
            if slow.write_all(b"x").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let start = Instant::now();
    assert!(matches!(
        acquire_with(dir.path(), "real", quick()).unwrap(),
        Launch::Forwarded
    ));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    // The trickled bytes were never handled as a message.
    assert_eq!(rx.recv_timeout(WAIT).unwrap(), "real");
    trickle.join().unwrap();
}

#[test]
fn a_message_over_the_limit_is_dropped_not_truncated() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let rx = listening(dir.path());
    let mut big = std::os::unix::net::UnixStream::connect(dir.path().join(SOCKET_FILE)).unwrap();
    let _ = big.write_all(&vec![b'a'; 200_000]);
    drop(big);
    assert!(matches!(
        acquire(dir.path(), "after").unwrap(),
        Launch::Forwarded
    ));
    assert_eq!(rx.recv_timeout(WAIT).unwrap(), "after");
}

#[test]
fn a_lock_held_with_no_socket_never_lets_a_second_instance_start() {
    let dir = tempfile::tempdir().unwrap();
    // Some other process holds the lock and never listens.
    let _lock = hold_lock(dir.path());
    let start = Instant::now();
    let result = acquire_with(dir.path(), "x", quick());
    assert!(
        matches!(
            result,
            Err(locate64_gui::single_instance::AcquireError::Forward(_))
        ),
        "must not start or forward"
    );
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}
