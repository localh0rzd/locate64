//! `locate64 schedule` against the real Windows Task Scheduler (`schtasks`),
//! without admin rights. The task name derives from `USERDOMAIN`/`USERNAME`,
//! so the test sets both on the child to get a task of its own that cannot
//! touch the user's real one, and deletes it however the test ends.
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Task {
    data: TempDir,
    user: String,
}

/// Deletes the tasks a killed earlier run of this test left behind.
fn sweep_leftovers() {
    let listed = Command::new("schtasks")
        .args(["/Query", "/FO", "CSV", "/NH"])
        .output()
        .unwrap();
    for line in String::from_utf8_lossy(&listed.stdout).lines() {
        let name = line.split("\",\"").next().unwrap_or("").trim_matches('"');
        if let Some(name) = name.strip_prefix('\\')
            && name.starts_with("locate64 update (L64TEST.")
        {
            let _ = Command::new("schtasks")
                .args(["/Delete", "/TN", name, "/F"])
                .output();
        }
    }
}

impl Task {
    fn new() -> Task {
        sweep_leftovers();
        let data = TempDir::new().unwrap();
        // the scheduled Update reads this config, not the user's own
        let root = data.path().join("root");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("a.txt"), b"x").unwrap();
        let scan = root
            .display()
            .to_string()
            .replace(std::path::MAIN_SEPARATOR, "/");
        std::fs::write(
            data.path().join("config.toml"),
            format!("[databases.main]\n[[databases.main.roots]]\nscan_path = '{scan}'\n"),
        )
        .unwrap();
        Task {
            data,
            user: format!("l64test{}", std::process::id()),
        }
    }

    fn name(&self) -> String {
        format!("locate64 update (L64TEST.{})", self.user)
    }

    fn schedule(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_locate64"))
            .arg("--config")
            .arg(self.data.path().join("config.toml"))
            .arg("--data-dir")
            .arg(self.data.path())
            .arg("schedule")
            .args(args)
            .env("USERDOMAIN", "L64TEST")
            .env("USERNAME", &self.user)
            .env("LOCATE64_RUNTIME_DIR", self.data.path().join("run"))
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.schedule(args);
        assert!(
            out.status.success(),
            "schedule {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn registered(&self) -> bool {
        Command::new("schtasks")
            .args(["/Query", "/TN", &self.name()])
            .output()
            .unwrap()
            .status
            .success()
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        let _ = Command::new("schtasks")
            .args(["/Delete", "/TN", &self.name(), "/F"])
            .output();
    }
}

fn xml_in(dir: &Path) -> std::path::PathBuf {
    dir.join("update-task.xml")
}

#[test]
fn install_status_remove_round_trip_against_the_real_task_scheduler() {
    let t = Task::new();
    assert!(!t.registered());
    assert!(t.ok(&["status"]).contains("not installed"));

    // --daily: accepted without admin rights, never run yet
    assert!(
        t.ok(&["install", "--daily", "03:00"])
            .contains("daily 03:00")
    );
    assert!(t.registered(), "the task is under the per-user name");
    let status = t.ok(&["status"]);
    assert!(status.contains("installed\n"), "{status}");
    assert!(status.contains("schedule: daily 03:00"), "{status}");
    assert!(status.contains("timer: Ready\n"), "{status}");
    assert!(status.contains("last run: -\n"), "{status}");
    assert!(!status.contains("next run: -"), "{status}");

    // --every: replaces the daily task in place
    assert!(t.ok(&["install", "--every", "6h"]).contains("every 6h"));
    let status = t.ok(&["status"]);
    assert!(status.contains("schedule: every 6h"), "{status}");
    assert!(status.contains("last run: -\n"), "{status}");
    assert!(!status.contains("next run: -"), "{status}");

    // a real run: the Task Scheduler starts it, and `status` then shows when
    // and how it ended (what the run does is `locate64 update`, covered elsewhere)
    let run = Command::new("schtasks")
        .args(["/Run", "/TN", &t.name()])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        let status = t.ok(&["status"]);
        // finished: a last run time, and no longer "Running"
        if !status.contains("last run: -\n") && !status.contains("timer: Running") {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "the task did not finish: {status}"
        );
        std::thread::sleep(Duration::from_millis(250));
    };
    assert!(status.contains("(last result 0)"), "{status}");

    // remove leaves nothing, and a second remove is harmless
    t.ok(&["remove"]);
    assert!(!t.registered());
    assert!(!xml_in(t.data.path()).exists());
    assert!(t.ok(&["status"]).contains("not installed"));
    t.ok(&["remove"]);
}
