//! `locate64 schedule` through the binary, with an injected home directory and
//! (for the non-dry-run cases) a fake `systemctl`, so no real systemd user
//! instance is touched. One opt-in test (`LOCATE64_TEST_SYSTEMD=1`) uses the
//! real one.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

struct Env {
    home: TempDir,
    data: TempDir,
    bin: TempDir,
}

impl Env {
    fn new() -> Env {
        Env {
            home: TempDir::new().unwrap(),
            data: TempDir::new().unwrap(),
            bin: TempDir::new().unwrap(),
        }
    }

    fn unit_dir(&self) -> PathBuf {
        self.home.path().join(".config/systemd/user")
    }

    fn next_file(&self) -> PathBuf {
        self.bin.path().join("next.txt")
    }

    fn calls_file(&self) -> PathBuf {
        self.bin.path().join("calls.txt")
    }

    /// A fake `systemctl` that records its arguments and answers `show`.
    fn fake_systemctl(&self) -> PathBuf {
        let path = self.bin.path().join("systemctl");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\n\
             case \"$*\" in\n\
             *\" show \"*) echo 'ActiveState=active'; echo 'UnitFileState=enabled'; \
             echo 'LastTriggerUSec=Fri 2026-11-20 03:00:00 UTC'; \
             echo \"NextElapseUSecRealtime=$(cat '{}')\";;\n\
             esac\nexit 0\n",
            self.calls_file().display(),
            self.next_file().display()
        );
        if !self.next_file().exists() {
            fs::write(self.next_file(), "Sat 2026-11-21 03:00:00 UTC").unwrap();
        }
        write_script(&path, &script);
        path
    }

    /// `PATH` with the fake `systemctl` first.
    fn path_with_fake(&self) -> std::ffi::OsString {
        self.fake_systemctl();
        self.fake_crontab();
        let mut dirs = vec![self.bin.path().to_path_buf()];
        dirs.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        std::env::join_paths(dirs).unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_locate64"))
            .arg("--data-dir")
            .arg(self.data.path())
            .arg("schedule")
            .arg("--home")
            .arg(self.home.path())
            .args(["--backend", "systemd"])
            .args(args)
            .env("PATH", self.path_with_fake())
            .env("LOCATE64_RUNTIME_DIR", self.data.path().join("run"))
            .output()
            .unwrap()
    }
}

/// Writes an executable shell script.
fn write_script(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.extend(files_under(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn dry_run_daily_renders_service_and_timer_without_writing() {
    let env = Env::new();
    let out = env.run(&["install", "--daily", "03:00", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    let exe = env!("CARGO_BIN_EXE_locate64");
    let log = env.data.path().join("update.log");
    assert!(text.contains("locate64-update.service"), "{text}");
    assert!(text.contains("locate64-update.timer"), "{text}");
    assert!(text.contains("OnCalendar=*-*-* 03:00:00"), "{text}");
    assert!(text.contains("Persistent=true"), "{text}");
    assert!(text.contains("Nice=19"), "{text}");
    assert!(text.contains("IOSchedulingClass=idle"), "{text}");
    assert!(
        text.contains(&format!(
            "ExecStart={exe} --data-dir {} update --trigger timer --log {}",
            env.data.path().display(),
            log.display()
        )),
        "{text}"
    );
    assert!(files_under(env.home.path()).is_empty());
    assert!(
        !env.calls_file().exists(),
        "dry run must not call systemctl"
    );
}

#[test]
fn dry_run_interval_renders_a_repeating_timer() {
    let env = Env::new();
    let out = env.run(&["install", "--every", "6h", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("OnCalendar=*-*-* 00/6:00:00"), "{text}");
    assert!(text.contains("Persistent=true"), "{text}");
    assert!(!text.contains("OnUnitActiveSec"), "{text}");
    assert!(!text.contains("OnBootSec"), "{text}");
}

#[test]
fn invalid_schedules_are_rejected_with_exit_code_2() {
    let env = Env::new();
    for args in [
        &["install", "--daily", "25:00"][..],
        &["install", "--daily", "3pm"],
        &["install", "--daily", "03:60"],
        &["install", "--every", "0h"],
        &["install", "--every", "6"],
        &["install", "--every", "5h"],
        &["install", "--every", "48h"],
        &["install", "--every", "xh"],
        &["install"],
        &["install", "--daily", "03:00", "--every", "6h"],
    ] {
        let out = env.run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", stderr(&out));
    }
    assert!(files_under(env.home.path()).is_empty());
}

#[test]
fn install_writes_the_units_and_enables_the_timer() {
    let env = Env::new();
    let out = env.run(&["install", "--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let timer = fs::read_to_string(env.unit_dir().join("locate64-update.timer")).unwrap();
    assert!(timer.contains("OnCalendar=*-*-* 03:00:00"));
    assert!(env.unit_dir().join("locate64-update.service").exists());
    let calls = fs::read_to_string(env.calls_file()).unwrap();
    assert!(
        calls.contains("--user enable --now locate64-update.timer"),
        "{calls}"
    );
}

#[test]
fn install_is_idempotent_and_replaces_an_older_schedule() {
    let env = Env::new();
    assert_eq!(
        env.run(&["install", "--daily", "03:00"]).status.code(),
        Some(0)
    );
    assert_eq!(
        env.run(&["install", "--every", "6h"]).status.code(),
        Some(0)
    );
    assert_eq!(
        env.run(&["install", "--every", "6h"]).status.code(),
        Some(0)
    );
    let timer = fs::read_to_string(env.unit_dir().join("locate64-update.timer")).unwrap();
    assert!(timer.contains("OnCalendar=*-*-* 00/6:00:00"));
    assert!(!timer.contains("03:00"));
    assert_eq!(files_under(env.home.path()).len(), 2);
}

#[test]
fn remove_leaves_nothing_and_is_harmless_when_nothing_is_installed() {
    let env = Env::new();
    assert_eq!(env.run(&["remove"]).status.code(), Some(0));
    assert_eq!(
        env.run(&["install", "--daily", "03:00"]).status.code(),
        Some(0)
    );
    let out = env.run(&["remove"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(files_under(env.home.path()).is_empty());
    let calls = fs::read_to_string(env.calls_file()).unwrap();
    assert!(
        calls.contains("--user disable --now locate64-update.timer"),
        "{calls}"
    );
}

#[test]
fn status_reports_not_installed_then_schedule_and_runs() {
    let env = Env::new();
    let before = env.run(&["status"]);
    assert_eq!(before.status.code(), Some(0), "{}", stderr(&before));
    assert!(
        stdout(&before).contains("not installed"),
        "{}",
        stdout(&before)
    );

    env.run(&["install", "--daily", "03:00"]);
    let after = stdout(&env.run(&["status"]));
    assert!(after.contains("installed"), "{after}");
    assert!(!after.contains("not installed"), "{after}");
    assert!(after.contains("daily 03:00"), "{after}");
    assert!(
        after.contains("last run: Fri 2026-11-20 03:00:00 UTC"),
        "{after}"
    );
    assert!(
        after.contains("next run: Sat 2026-11-21 03:00:00 UTC"),
        "{after}"
    );
    assert!(after.contains("last result: (no log yet)"), "{after}");
    assert!(after.contains("timer: enabled, active"), "{after}");

    env.run(&["install", "--every", "6h"]);
    assert!(stdout(&env.run(&["status"])).contains("every 6h"));
}

#[test]
fn update_log_appends_a_result_line_that_status_reports() {
    let env = Env::new();
    let tree = TempDir::new().unwrap();
    fs::write(tree.path().join("a.txt"), "x").unwrap();
    let cfg = env.home.path().join("config.toml");
    fs::write(
        &cfg,
        format!(
            "[databases.main]\n[[databases.main.roots]]\nscan_path = '{}'\n",
            tree.path().display()
        ),
    )
    .unwrap();
    let log = env.data.path().join("update.log");
    let update = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--config")
        .arg(&cfg)
        .arg("--data-dir")
        .arg(env.data.path())
        .args(["update", "--log"])
        .arg(&log)
        .env("LOCATE64_RUNTIME_DIR", env.data.path().join("run"))
        .output()
        .unwrap();
    assert_eq!(update.status.code(), Some(0), "{}", stderr(&update));
    let text = fs::read_to_string(&log).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains(" ok"), "{text}");

    // a failing run appends a second line, which is the last result
    let failed = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--config")
        .arg(&cfg)
        .arg("--data-dir")
        .arg(env.data.path())
        .args(["update", "nope", "--log"])
        .arg(&log)
        .env("LOCATE64_RUNTIME_DIR", env.data.path().join("run"))
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(2));
    let text = fs::read_to_string(&log).unwrap();
    assert_eq!(text.lines().count(), 2, "{text}");

    env.run(&["install", "--daily", "03:00"]);
    let status = stdout(&env.run(&["status"]));
    let last = text.lines().last().unwrap();
    assert!(
        status.contains(&format!("last result: {last}")),
        "{status}\n{text}"
    );
    assert!(last.contains("nope"), "{last}");
}

#[test]
fn status_shows_a_dash_for_an_empty_next_run() {
    let env = Env::new();
    env.run(&["install", "--daily", "03:00"]);
    fs::write(env.next_file(), "").unwrap();
    let status = stdout(&env.run(&["status"]));
    assert!(status.contains("next run: -\n"), "{status}");
}

#[test]
fn status_without_systemctl_still_reports_the_schedule() {
    let env = Env::new();
    env.run(&["install", "--every", "6h"]);
    let empty = TempDir::new().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--data-dir")
        .arg(env.data.path())
        .args(["schedule", "--backend", "systemd", "--home"])
        .arg(env.home.path())
        .arg("status")
        .env("PATH", empty.path())
        .env("LOCATE64_RUNTIME_DIR", env.data.path().join("run"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("schedule: every 6h"), "{text}");
    assert!(text.contains("timer: -"), "{text}");
    assert!(text.contains("next run: -"), "{text}");
}

#[test]
fn dry_run_quotes_a_data_dir_with_a_space_and_a_percent() {
    let env = Env::new();
    let odd = env.data.path().join("my data 50%");
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--data-dir")
        .arg(&odd)
        .args(["schedule", "--backend", "systemd", "--home"])
        .arg(env.home.path())
        .args(["install", "--daily", "03:00", "--dry-run"])
        .env("LOCATE64_RUNTIME_DIR", env.data.path().join("run"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    let dir = odd.display().to_string().replace('%', "%%");
    assert!(
        text.contains(&format!(
            "--data-dir \"{dir}\" update --trigger timer --log \"{dir}/update.log\""
        )),
        "{text}"
    );
}

#[test]
fn a_non_utf8_data_dir_is_rejected() {
    use std::os::unix::ffi::OsStrExt;
    let env = Env::new();
    let bad = std::ffi::OsStr::from_bytes(b"/tmp/\xff\xfe");
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--data-dir")
        .arg(bad)
        .args(["schedule", "--backend", "systemd", "--home"])
        .arg(env.home.path())
        .args(["install", "--daily", "03:00", "--dry-run"])
        .env("LOCATE64_RUNTIME_DIR", env.data.path().join("run"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(stderr(&out).contains("UTF-8"), "{}", stderr(&out));
}

#[test]
fn update_log_records_a_config_failure() {
    let env = Env::new();
    let cfg = env.home.path().join("config.toml");
    fs::write(&cfg, "this is [not toml").unwrap();
    let log = env.data.path().join("update.log");
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--config")
        .arg(&cfg)
        .arg("--data-dir")
        .arg(env.data.path())
        .args(["update", "--log"])
        .arg(&log)
        .env("LOCATE64_RUNTIME_DIR", env.data.path().join("run"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains(" error: "), "{text}");
}

/// Real install, status, remove against the current user's systemd instance.
/// Opt-in: set `LOCATE64_TEST_SYSTEMD=1` on a runner that has one.
#[test]
fn real_systemd_cycle() {
    if std::env::var_os("LOCATE64_TEST_SYSTEMD").is_none() {
        eprintln!("skipped: LOCATE64_TEST_SYSTEMD is not set");
        return;
    }
    let existing = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join(".config/systemd/user/locate64-update.timer"));
    if existing.is_none_or(|p| p.exists()) {
        eprintln!(
            "skipped: a locate64-update.timer already exists (or HOME is unset); not clobbering it"
        );
        return;
    }
    let bin = env!("CARGO_BIN_EXE_locate64");
    let data = TempDir::new().unwrap();
    let run = |args: &[&str]| {
        Command::new(bin)
            .arg("--data-dir")
            .arg(data.path())
            .arg("schedule")
            .args(["--backend", "systemd"])
            .args(args)
            .output()
            .unwrap()
    };
    let install = run(&["install", "--daily", "03:00"]);
    assert_eq!(install.status.code(), Some(0), "{}", stderr(&install));
    let status = run(&["status"]);
    assert!(
        stdout(&status).contains("daily 03:00"),
        "{}",
        stdout(&status)
    );
    let remove = run(&["remove"]);
    assert_eq!(remove.status.code(), Some(0), "{}", stderr(&remove));
    assert!(stdout(&run(&["status"])).contains("not installed"));
}

// ---- launchd and crontab backends (selected with the hidden --backend) ----

impl Env {
    fn crontab_file(&self) -> PathBuf {
        self.bin.path().join("crontab.txt")
    }

    /// A fake `crontab` (first on `PATH`) that keeps the user's table in `crontab.txt`.
    fn fake_crontab(&self) {
        let path = self.bin.path().join("crontab");
        let script = format!(
            "#!/bin/sh\ncase \"$1\" in\n\
             -l) [ -f '{0}' ] || {{ echo 'no crontab for user' >&2; exit 1; }}; cat '{0}';;\n\
             -) cat > '{0}';;\n\
             -r) rm -f '{0}';;\n\
             *) exit 64;;\nesac\n",
            self.crontab_file().display()
        );
        write_script(&path, &script);
    }

    fn fake_launchctl(&self) {
        let path = self.bin.path().join("launchctl");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\n\
             case \"$1\" in\nprint) printf '\\tstate = waiting\\n\\tlast exit code = 0\\n';;\nesac\nexit 0\n",
            self.calls_file().display()
        );
        write_script(&path, &script);
    }

    fn run_backend(&self, backend: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_locate64"))
            .arg("--data-dir")
            .arg(self.data.path())
            .arg("schedule")
            .arg("--home")
            .arg(self.home.path())
            .args(["--backend", backend])
            .args(args)
            .env("PATH", self.path_with_fake())
            .env("LOCATE64_RUNTIME_DIR", self.data.path().join("run"))
            .output()
            .unwrap()
    }

    fn plist(&self) -> PathBuf {
        self.home
            .path()
            .join("Library/LaunchAgents/dev.locate64.update.plist")
    }
}

#[test]
fn launchd_dry_run_daily_renders_a_calendar_plist() {
    let env = Env::new();
    env.fake_launchctl();
    let out = env.run_backend("launchd", &["install", "--daily", "03:30", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    let exe = env!("CARGO_BIN_EXE_locate64");
    assert!(text.contains(&env.plist().display().to_string()), "{text}");
    assert!(text.contains("<key>Label</key>"), "{text}");
    assert!(
        text.contains("<string>dev.locate64.update</string>"),
        "{text}"
    );
    assert!(text.contains("<key>StartCalendarInterval</key>"), "{text}");
    assert!(
        text.contains("<key>Hour</key>\n\t\t<integer>3</integer>"),
        "{text}"
    );
    assert!(
        text.contains("<key>Minute</key>\n\t\t<integer>30</integer>"),
        "{text}"
    );
    assert!(!text.contains("StartInterval"), "{text}");
    assert!(
        text.contains("<key>LowPriorityIO</key>\n\t<true/>"),
        "{text}"
    );
    assert!(
        text.contains("<key>Nice</key>\n\t<integer>19</integer>"),
        "{text}"
    );
    assert!(text.contains(&format!("<string>{exe}</string>")), "{text}");
    assert!(text.contains("<string>--trigger</string>"), "{text}");
    assert!(
        text.contains(&format!(
            "<string>{}</string>",
            env.data.path().join("update.log").display()
        )),
        "{text}"
    );
    assert!(!text.contains("--wait"), "{text}");
    assert!(files_under(env.home.path()).is_empty());
    assert!(
        !env.calls_file().exists(),
        "dry run must not call launchctl"
    );
}

#[test]
fn launchd_dry_run_interval_renders_one_calendar_dict_per_hour() {
    let env = Env::new();
    let out = env.run_backend("launchd", &["install", "--every", "6h", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(!text.contains("StartInterval"), "{text}");
    assert!(
        text.contains("<key>StartCalendarInterval</key>\n\t<array>"),
        "{text}"
    );
    for hour in [0, 6, 12, 18] {
        assert!(
            text.contains(&format!(
                "<key>Hour</key>\n\t\t\t<integer>{hour}</integer>\n\t\t\t<key>Minute</key>\n\t\t\t<integer>0</integer>"
            )),
            "{text}"
        );
    }
    assert_eq!(text.matches("<key>Hour</key>").count(), 4, "{text}");
}

#[test]
fn launchd_install_status_and_remove() {
    let env = Env::new();
    env.fake_launchctl();
    let out = env.run_backend("launchd", &["install", "--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(env.plist().exists());
    let uid = current_uid();
    let calls = fs::read_to_string(env.calls_file()).unwrap();
    assert!(
        calls.contains(&format!("bootstrap gui/{uid} {}", env.plist().display())),
        "{calls}"
    );

    // replacing boots the old one out first and leaves a single plist
    assert_eq!(
        env.run_backend("launchd", &["install", "--every", "6h"])
            .status
            .code(),
        Some(0)
    );
    let calls = fs::read_to_string(env.calls_file()).unwrap();
    assert!(
        calls.contains(&format!("bootout gui/{uid}/dev.locate64.update")),
        "{calls}"
    );
    assert_eq!(files_under(env.home.path()).len(), 1);

    let status = stdout(&env.run_backend("launchd", &["status"]));
    assert!(status.contains("schedule: every 6h"), "{status}");
    assert!(status.contains("timer: waiting"), "{status}");

    let out = env.run_backend("launchd", &["remove"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(files_under(env.home.path()).is_empty());
    assert!(stdout(&env.run_backend("launchd", &["status"])).contains("not installed"));
    assert_eq!(
        env.run_backend("launchd", &["remove"]).status.code(),
        Some(0)
    );
}

#[test]
fn cron_dry_run_renders_the_tagged_line_for_both_forms() {
    let env = Env::new();
    let exe = env!("CARGO_BIN_EXE_locate64");
    let tail = format!(
        "/usr/bin/nice -n 19 {exe} --data-dir {} update --trigger timer --log {}",
        env.data.path().display(),
        env.data.path().join("update.log").display()
    );
    let daily = stdout(&env.run_backend("cron", &["install", "--daily", "03:05", "--dry-run"]));
    assert!(
        daily.contains(&format!("5 3 * * * {tail} # locate64-update: daily 03:05")),
        "{daily}"
    );
    let every = stdout(&env.run_backend("cron", &["install", "--every", "6h", "--dry-run"]));
    assert!(
        every.contains(&format!(
            "0 0,6,12,18 * * * {tail} # locate64-update: every 6h"
        )),
        "{every}"
    );
    let day = stdout(&env.run_backend("cron", &["install", "--every", "24h", "--dry-run"]));
    assert!(day.contains("0 0 * * * "), "{day}");
    assert!(
        !env.crontab_file().exists(),
        "dry run must not write the crontab"
    );
}

#[test]
fn cron_install_replaces_and_remove_deletes_only_its_tagged_line() {
    let env = Env::new();
    let others = "MAILTO=me\n0 5 * * 1 /usr/bin/backup # weekly\n30 2 * * * /bin/other\n";
    fs::write(env.crontab_file(), others).unwrap();

    let out = env.run_backend("cron", &["install", "--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let table = fs::read_to_string(env.crontab_file()).unwrap();
    assert!(table.starts_with(others), "{table}");
    assert_eq!(table.matches("# locate64-update").count(), 1, "{table}");

    for args in [
        &["install", "--every", "6h"][..],
        &["install", "--every", "6h"],
    ] {
        assert_eq!(env.run_backend("cron", args).status.code(), Some(0));
    }
    let table = fs::read_to_string(env.crontab_file()).unwrap();
    assert!(table.starts_with(others), "{table}");
    assert_eq!(table.matches("# locate64-update").count(), 1, "{table}");
    assert!(table.contains("0 0,6,12,18 * * *"), "{table}");
    assert!(!table.contains("03:00"), "{table}");

    let status = stdout(&env.run_backend("cron", &["status"]));
    assert!(status.contains("schedule: every 6h"), "{status}");

    assert_eq!(env.run_backend("cron", &["remove"]).status.code(), Some(0));
    assert_eq!(fs::read_to_string(env.crontab_file()).unwrap(), others);
    assert!(stdout(&env.run_backend("cron", &["status"])).contains("not installed"));
}

#[test]
fn cron_works_without_an_existing_crontab_and_remove_is_harmless() {
    let env = Env::new();
    assert_eq!(env.run_backend("cron", &["remove"]).status.code(), Some(0));
    assert!(!env.crontab_file().exists());
    assert!(stdout(&env.run_backend("cron", &["status"])).contains("not installed"));
    let out = env.run_backend("cron", &["install", "--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        fs::read_to_string(env.crontab_file())
            .unwrap()
            .lines()
            .count(),
        1
    );
}

fn current_uid() -> u32 {
    // ask `id -u`: the test binary has no libc dependency
    let out = Command::new("id").arg("-u").output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

fn dry_run_with_data_dir(env: &Env, backend: &str, dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--data-dir")
        .arg(dir)
        .args(["schedule", "--backend", backend, "--home"])
        .arg(env.home.path())
        .args(["install", "--dry-run"])
        .args(args)
        .env("PATH", env.path_with_fake())
        .env("LOCATE64_RUNTIME_DIR", env.data.path().join("run"))
        .output()
        .unwrap()
}

#[test]
fn cron_dry_run_labels_the_line_and_quotes_the_command() {
    let env = Env::new();
    let odd = env.data.path().join("my d'ata 50%");
    let out = dry_run_with_data_dir(&env, "cron", &odd, &["--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with("# crontab line\n"), "{text}");
    assert!(
        text.contains(r"/my d'\''ata 50\%' update --trigger timer --log "),
        "{text}"
    );
    assert!(text.contains(r"/my d'\''ata 50\%/update.log'"), "{text}");
}

#[test]
fn launchd_dry_run_escapes_xml_in_arguments() {
    let env = Env::new();
    let odd = env.data.path().join("a&b<c>d");
    let out = dry_run_with_data_dir(&env, "launchd", &odd, &["--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("/a&amp;b&lt;c&gt;d</string>"), "{text}");
    assert!(!text.contains("a&b"), "{text}");
}

#[test]
fn control_characters_in_the_command_are_rejected_for_every_backend() {
    let env = Env::new();
    let bad = env.data.path().join("x\n* * * * * evil");
    for backend in ["cron", "launchd", "systemd"] {
        let out = dry_run_with_data_dir(&env, backend, &bad, &["--daily", "03:00"]);
        assert_eq!(out.status.code(), Some(2), "{backend}: {}", stdout(&out));
        assert!(
            stderr(&out).contains("control character"),
            "{}",
            stderr(&out)
        );
    }
}

#[test]
fn cron_ignores_look_alike_lines() {
    let env = Env::new();
    let others = "0 1 * * * /bin/a # locate64-update-old\n\
                  0 2 * * * /bin/b # locate64-update\n\
                  #0 3 * * * /bin/c # locate64-update: daily 03:00\n\
                  0 4 * * * /bin/d # locate64-update: sometimes\n";
    fs::write(env.crontab_file(), others).unwrap();
    assert!(stdout(&env.run_backend("cron", &["status"])).contains("not installed"));
    assert_eq!(
        env.run_backend("cron", &["install", "--daily", "03:00"])
            .status
            .code(),
        Some(0)
    );
    let table = fs::read_to_string(env.crontab_file()).unwrap();
    assert!(table.starts_with(others), "{table}");
    assert_eq!(table.lines().count(), 5, "{table}");
    assert_eq!(env.run_backend("cron", &["remove"]).status.code(), Some(0));
    assert_eq!(fs::read_to_string(env.crontab_file()).unwrap(), others);
}

#[test]
fn cron_remove_deletes_the_crontab_when_nothing_else_is_left() {
    let env = Env::new();
    assert_eq!(
        env.run_backend("cron", &["install", "--daily", "03:00"])
            .status
            .code(),
        Some(0)
    );
    assert!(env.crontab_file().exists());
    assert_eq!(env.run_backend("cron", &["remove"]).status.code(), Some(0));
    assert!(!env.crontab_file().exists(), "expected `crontab -r`");
}

#[test]
fn launchd_reinstall_of_an_unchanged_agent_does_not_boot_it_out() {
    let env = Env::new();
    env.fake_launchctl();
    for _ in 0..2 {
        let out = env.run_backend("launchd", &["install", "--daily", "03:00"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    }
    let calls = fs::read_to_string(env.calls_file()).unwrap();
    assert_eq!(calls.matches("bootstrap").count(), 1, "{calls}");
    assert_eq!(calls.matches("bootout").count(), 1, "{calls}"); // the first install's cleanup only
}

#[test]
fn launchd_bootstrap_is_retried_once_and_failure_mentions_the_gui_session() {
    let env = Env::new();
    // fails the first bootstrap only
    let marker = env.bin.path().join("failed-once");
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> '{}'\n\
         if [ \"$1\" = bootstrap ] && [ ! -f '{1}' ]; then touch '{1}'; echo boom >&2; exit 5; fi\nexit 0\n",
        env.calls_file().display(),
        marker.display()
    );
    let path = env.bin.path().join("launchctl");
    write_script(&path, &script);
    let out = env.run_backend("launchd", &["install", "--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let calls = fs::read_to_string(env.calls_file()).unwrap();
    assert_eq!(calls.matches("bootstrap").count(), 2, "{calls}");

    // always failing
    fs::write(
        &path,
        "#!/bin/sh\necho boom >&2\n[ \"$1\" = bootstrap ] && exit 5\nexit 0\n",
    )
    .unwrap();
    let out = env.run_backend("launchd", &["install", "--daily", "04:00"]);
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    let err = stderr(&out);
    assert!(
        err.contains("GUI login session") && err.contains("boom"),
        "{err}"
    );
}

#[test]
fn launchd_status_reports_state_and_last_exit_code() {
    let env = Env::new();
    env.fake_launchctl();
    env.run_backend("launchd", &["install", "--daily", "03:00"]);
    let status = stdout(&env.run_backend("launchd", &["status"]));
    assert!(
        status.contains("timer: waiting (last exit code 0)"),
        "{status}"
    );
}

#[test]
fn tabs_are_fine_everywhere_but_other_control_characters_are_not_for_a_plist() {
    let env = Env::new();
    let tabbed = env.data.path().join("a\tb");
    let bell = env.data.path().join("a\x07b");
    for backend in ["systemd", "cron", "launchd"] {
        let out = dry_run_with_data_dir(&env, backend, &tabbed, &["--daily", "03:00"]);
        assert_eq!(out.status.code(), Some(0), "{backend}: {}", stderr(&out));
    }
    for backend in ["systemd", "cron"] {
        let out = dry_run_with_data_dir(&env, backend, &bell, &["--daily", "03:00"]);
        assert_eq!(out.status.code(), Some(0), "{backend}: {}", stderr(&out));
    }
    let out = dry_run_with_data_dir(&env, "launchd", &bell, &["--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("control character"),
        "{}",
        stderr(&out)
    );
}
