//! `locate64-gui --register-protocol | --unregister-protocol`, and a launch
//! with a link while an instance runs, against the real binary. Everything
//! is under a sandboxed profile; none of these launches opens a window.
#![cfg(target_os = "linux")]

use locate64_gui::protocol::freedesktop::Profile;
use locate64_gui::single_instance::{Launch, acquire};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const GUI: &str = env!("CARGO_BIN_EXE_locate64-gui");

/// Runs the binary with a sandboxed profile; killed if it takes over 20 s.
fn run(root: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(GUI);
    // xdg-mime must not reach the real desktop's tools or caches.
    Profile::sandboxed(root).apply_env(&mut command);
    let mut child = command
        .args(args)
        .env("XDG_RUNTIME_DIR", root.join("run"))
        // Never reach a display: a launch that wrongly tries to open a window fails.
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            return child.wait_with_output().unwrap();
        }
        if start.elapsed() > Duration::from_secs(20) {
            child.kill().unwrap();
            panic!("{args:?} did not exit");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn sandbox() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for sub in ["home", "data", "config", "run", "cache"] {
        std::fs::create_dir(dir.path().join(sub)).unwrap();
    }
    dir
}

#[test]
fn register_then_unregister_writes_and_removes_the_per_user_entry() {
    let root = sandbox();
    let desktop = root
        .path()
        .join("data/applications/locate64-gui-url.desktop");

    let out = run(root.path(), &["--register-protocol"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = std::fs::read_to_string(&desktop).unwrap();
    assert!(text.contains("x-scheme-handler/locate64"), "{text}");
    assert!(text.contains(env!("CARGO_BIN_EXE_locate64-gui")), "{text}");
    let list = std::fs::read_to_string(root.path().join("config/mimeapps.list")).unwrap();
    assert!(
        list.contains("x-scheme-handler/locate64=locate64-gui-url.desktop"),
        "{list}"
    );

    let out = run(root.path(), &["--unregister-protocol"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!desktop.exists());
    let list = std::fs::read_to_string(root.path().join("config/mimeapps.list")).unwrap();
    assert!(!list.contains("locate64"), "{list}");
}

#[test]
fn a_launch_with_a_link_forwards_it_to_the_running_instance_and_exits() {
    let root = sandbox();
    let Launch::Primary(primary) = acquire(&root.path().join("run"), "").unwrap() else {
        panic!("not the first launch");
    };
    let (tx, rx) = channel();
    primary.listen(move |m| {
        let _ = tx.send(m);
    });

    let link = "locate64://reveal?server=http%3A%2F%2Fnas&db=docs&path=%2Fsrv%2Fa.txt";
    let out = run(root.path(), &[link]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), link);
}

#[test]
fn a_second_launch_without_a_link_just_asks_the_instance_to_come_forward() {
    let root = sandbox();
    let Launch::Primary(primary) = acquire(&root.path().join("run"), "").unwrap() else {
        panic!("not the first launch");
    };
    let (tx, rx) = channel();
    primary.listen(move |m| {
        let _ = tx.send(m);
    });
    let out = run(root.path(), &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), "");
}
