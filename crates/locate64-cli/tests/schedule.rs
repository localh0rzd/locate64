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
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(text.contains("Z Config file: "), "{text}");
    assert!(text.contains(" ok"), "{text}");

    // a failing run appends its two directory lines and then its result, which is the last line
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
    assert_eq!(text.lines().count(), 6, "{text}");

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
            .env("USERNAME", "tester")
            .env_remove("USERDOMAIN")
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
        .env("USERNAME", "tester")
        .env_remove("USERDOMAIN")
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
    for backend in ["cron", "launchd", "systemd", "windows"] {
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

// ---- Task Scheduler backend (selected with the hidden --backend windows) ----

impl Env {
    fn task_xml_copy(&self) -> PathBuf {
        self.bin.path().join("task-copy.xml")
    }

    fn task_installed_marker(&self) -> PathBuf {
        self.bin.path().join("task.installed")
    }

    /// A fake `schtasks`: records its arguments, keeps a copy of the `/XML`
    /// file it was given, and answers `/Query` like the real one in `/FO LIST` form.
    fn fake_schtasks(&self) {
        let path = self.bin.path().join("schtasks");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{calls}'\n\
             case \"$1\" in\n\
             /Create) prev=; for a in \"$@\"; do [ \"$prev\" = /XML ] && cp \"$a\" '{copy}'; prev=$a; done; touch '{marker}';;\n\
             /Delete) [ -f '{marker}' ] || {{ echo 'ERROR: The system cannot find the file specified.' >&2; exit 1; }}; rm -f '{marker}';;\n\
             /Query) [ -f '{qerr}' ] && {{ cat '{qerr}' >&2; exit 1; }}\n\
             [ -f '{marker}' ] || {{ echo 'ERROR: The system cannot find the file specified.' >&2; exit 1; }}\n\
             echo 'Folder: \\'; echo 'TaskName:                             \\locate64 update (tester)'; \
             echo 'Next Run Time:                        12/4/2026 3:00:00 AM'; \
             echo 'Status:                               Ready'; \
             if [ -f '{never}' ]; then \
             echo 'Last Run Time:                        30/11/1999 00:00:00'; \
             echo 'Last Result:                          267011'; else \
             echo 'Last Run Time:                        12/3/2026 3:00:00 AM'; \
             echo 'Last Result:                          0'; fi;;\n\
             esac\nexit 0\n",
            calls = self.calls_file().display(),
            copy = self.task_xml_copy().display(),
            marker = self.task_installed_marker().display(),
            qerr = self.bin.path().join("query-error").display(),
            never = self.bin.path().join("never-run").display()
        );
        write_script(&path, &script);
    }

    fn windows(&self, args: &[&str]) -> Output {
        self.fake_schtasks();
        let mut all = vec!["--today", "2026-12-03"];
        all.extend_from_slice(args);
        self.run_backend("windows", &all)
    }

    /// The task definition `schtasks /Create` was given, decoded.
    fn read_task_xml(&self) -> String {
        let bytes = fs::read(self.task_xml_copy()).unwrap();
        assert_eq!(bytes[..2], [0xFF, 0xFE], "UTF-16 LE byte order mark");
        let units: Vec<u16> = bytes[2..]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).unwrap()
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.calls_file())
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

#[test]
fn windows_dry_run_daily_renders_a_per_user_task() {
    let env = Env::new();
    let out = env.windows(&["install", "--daily", "03:30", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    let exe = env!("CARGO_BIN_EXE_locate64");
    assert!(text.contains("<Task version=\"1.4\""), "{text}");
    assert!(
        text.contains("<LogonType>InteractiveToken</LogonType>"),
        "{text}"
    );
    assert!(
        text.contains("<RunLevel>LeastPrivilege</RunLevel>"),
        "{text}"
    );
    assert!(
        text.contains("<StartWhenAvailable>true</StartWhenAvailable>"),
        "{text}"
    );
    assert!(text.contains("<WakeToRun>false</WakeToRun>"), "{text}");
    assert!(text.contains("<Priority>7</Priority>"), "{text}");
    assert!(
        text.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"),
        "{text}"
    );
    assert_eq!(text.matches("<CalendarTrigger>").count(), 1, "{text}");
    assert!(
        text.contains("<StartBoundary>2026-12-03T03:30:00</StartBoundary>"),
        "{text}"
    );
    assert!(text.contains("<DaysInterval>1</DaysInterval>"), "{text}");
    assert!(
        text.contains(&format!("<Command>{exe}</Command>")),
        "{text}"
    );
    let log = env.data.path().join("update.log");
    assert!(
        text.contains(&format!(
            "update --trigger timer --log {}</Arguments>",
            log.display()
        )),
        "{text}"
    );
    assert!(!text.contains("--wait"), "{text}");
    assert!(files_under(env.home.path()).is_empty());
    assert!(files_under(env.data.path()).is_empty());
    assert!(!env.calls_file().exists(), "dry run must not call schtasks");
}

#[test]
fn windows_dry_run_interval_renders_one_trigger_per_hour() {
    let env = Env::new();
    let out = env.windows(&["install", "--every", "6h", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.matches("<CalendarTrigger>").count(), 4, "{text}");
    for hour in ["00", "06", "12", "18"] {
        assert!(
            text.contains(&format!(
                "<StartBoundary>2026-12-03T{hour}:00:00</StartBoundary>"
            )),
            "{text}"
        );
    }
    assert!(!text.contains("Repetition"), "{text}");
}

#[test]
fn windows_arguments_are_quoted_for_the_command_line_and_escaped_for_xml() {
    let env = Env::new();
    let dir = env.data.path().join("a b&<c> \"d\"");
    let out = dry_run_with_data_dir(&env, "windows", &dir, &["--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    // command line: the path in quotes with inner quotes backslash-escaped,
    // then XML text escaping of & < > (quotes stay as they are in text)
    let log = format!("{}/update.log", dir.display());
    let quoted = format!("\"{}\"", log.replace('"', "\\\""));
    let escaped = quoted
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    assert!(text.contains(&escaped), "{text}");
}

#[test]
fn windows_install_writes_utf16_xml_and_creates_the_task() {
    let env = Env::new();
    let out = env.windows(&["install", "--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let xml = env.data.path().join("update-task.xml");
    let calls = env.calls();
    assert_eq!(
        calls,
        vec![format!(
            "/Create /TN locate64 update (tester) /XML {} /F",
            xml.display()
        )]
    );
    // the file schtasks read: UTF-16 LE with a byte order mark
    let text = env.read_task_xml();
    assert!(
        text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-16\"?>"),
        "{text}"
    );
    assert!(text.contains("<StartBoundary>2026-12-03T03:00:00</StartBoundary>"));
}

#[test]
fn windows_install_replaces_with_force_and_non_ascii_survives() {
    let env = Env::new();
    env.windows(&["install", "--daily", "03:00"]);
    env.windows(&["install", "--every", "12h"]);
    let calls = env.calls();
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|c| c.ends_with(" /F")
                && c.starts_with("/Create /TN locate64 update (tester) /XML "))
    );
    // the second install's XML replaced the first
    let text = env.read_task_xml();
    assert_eq!(text.matches("<CalendarTrigger>").count(), 2);

    // astral characters are written as surrogate pairs
    let dir = env.data.path().join("Jürgen \u{1F600}");
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--data-dir")
        .arg(&dir)
        .args([
            "schedule",
            "--backend",
            "windows",
            "install",
            "--daily",
            "03:00",
        ])
        .env("PATH", env.path_with_fake())
        .env("USERNAME", "tester")
        .env_remove("USERDOMAIN")
        .output()
        .unwrap();
    // the data dir does not exist yet: install creates it
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = env.read_task_xml();
    assert!(text.contains("Jürgen \u{1F600}"));
}

#[test]
fn windows_status_reports_not_installed_then_schedule_and_runs() {
    let env = Env::new();
    let out = env.windows(&["status"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("not installed"), "{}", stdout(&out));
    assert_eq!(
        env.calls(),
        vec!["/Query /TN locate64 update (tester) /V /FO LIST"]
    );

    env.windows(&["install", "--every", "6h"]);
    let out = env.windows(&["status"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("installed\n"), "{text}");
    assert!(text.contains("schedule: every 6h"), "{text}");
    assert!(text.contains("timer: Ready (last result 0)"), "{text}");
    assert!(text.contains("last run: 12/3/2026 3:00:00 AM"), "{text}");
    assert!(text.contains("next run: 12/4/2026 3:00:00 AM"), "{text}");
}

/// The real `schtasks` reports a task that never ran as `Last Run Time`
/// 30/11/1999 with `Last Result` 267011 (SCHED_S_TASK_HAS_NOT_RUN).
#[test]
fn windows_status_shows_a_task_that_never_ran_as_having_no_run() {
    let env = Env::new();
    env.windows(&["install", "--daily", "03:00"]);
    fs::write(env.bin.path().join("never-run"), "").unwrap();
    let out = env.windows(&["status"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("timer: Ready\n"), "{text}");
    assert!(text.contains("last run: -\n"), "{text}");
    assert!(text.contains("next run: 12/4/2026"), "{text}");
}

#[test]
fn windows_remove_deletes_the_task_and_the_xml_and_is_harmless_when_absent() {
    let env = Env::new();
    let out = env.windows(&["remove"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("schedule removed"),
        "{}",
        stdout(&out)
    );

    env.windows(&["install", "--daily", "03:00"]);
    assert!(env.data.path().join("update-task.xml").exists());
    let out = env.windows(&["remove"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        env.calls().last().unwrap(),
        "/Delete /TN locate64 update (tester) /F"
    );
    assert!(files_under(env.data.path()).is_empty());
    assert!(stdout(&env.windows(&["status"])).contains("not installed"));
}

fn date_today() -> String {
    let out = Command::new("date").arg("+%F").output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn windows_install_uses_todays_date_when_not_pinned() {
    let env = Env::new();
    env.fake_schtasks();
    let before = date_today();
    let out = env.run_backend("windows", &["install", "--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let after = date_today();
    // the day may have changed while the command ran
    let xml = env.read_task_xml();
    assert!(
        [before, after]
            .iter()
            .any(|d| xml.contains(&format!("<StartBoundary>{d}T03:00:00</StartBoundary>"))),
        "{xml}"
    );
}

#[test]
fn windows_task_is_in_the_root_folder_and_named_after_the_user() {
    let env = Env::new();
    env.windows(&["install", "--daily", "03:00"]);
    assert!(env.calls()[0].starts_with("/Create /TN locate64 update (tester) /XML "));
    // no USERNAME: a clear error, nothing is called
    let env = Env::new();
    env.fake_schtasks();
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .arg("--data-dir")
        .arg(env.data.path())
        .args(["schedule", "--backend", "windows", "status"])
        .env("PATH", env.path_with_fake())
        .env_remove("USERNAME")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(stderr(&out).contains("USERNAME"), "{}", stderr(&out));
    assert!(env.calls().is_empty());
}

#[test]
fn windows_status_only_treats_a_missing_task_as_not_installed() {
    let env = Env::new();
    fs::write(
        env.bin.path().join("query-error"),
        "ERROR: Access is denied.\n",
    )
    .unwrap();
    let out = env.windows(&["status"]);
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(
        stderr(&out).contains("Access is denied"),
        "{}",
        stderr(&out)
    );
    fs::write(
        env.bin.path().join("query-error"),
        "ERROR: The system cannot find the file specified.\n",
    )
    .unwrap();
    let out = env.windows(&["status"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("not installed"));
}

#[test]
fn windows_arguments_ending_in_a_backslash_are_doubled_before_the_closing_quote() {
    let env = Env::new();
    let dir = env.data.path().join("a b\\");
    let out = dry_run_with_data_dir(&env, "windows", &dir, &["--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!(
            "--data-dir \"{}\\\\\" ",
            dir.display().to_string().trim_end_matches('\\')
        )),
        "{text}"
    );
}

#[test]
fn windows_rejects_percent_variable_references_in_the_command() {
    let env = Env::new();
    for name in ["x%USERPROFILE%y", "%a%"] {
        let bad = env.data.path().join(name);
        let out = dry_run_with_data_dir(&env, "windows", &bad, &["--daily", "03:00"]);
        assert_eq!(out.status.code(), Some(2), "{name}: {}", stdout(&out));
        assert!(stderr(&out).contains('%'), "{}", stderr(&out));
    }
    // a lone percent sign is not a reference
    let ok = env.data.path().join("50%");
    let out = dry_run_with_data_dir(&env, "windows", &ok, &["--daily", "03:00"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[test]
fn windows_task_name_includes_a_usable_domain() {
    let env = Env::new();
    env.fake_schtasks();
    for (domain, name) in [
        ("WORK", "locate64 update (WORK.tester)"),
        ("WO\\RK", "locate64 update (tester)"),
    ] {
        let _ = fs::remove_file(env.calls_file());
        let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
            .arg("--data-dir")
            .arg(env.data.path())
            .args(["schedule", "--backend", "windows", "status"])
            .env("PATH", env.path_with_fake())
            .env("USERNAME", "tester")
            .env("USERDOMAIN", domain)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert_eq!(env.calls(), vec![format!("/Query /TN {name} /V /FO LIST")]);
    }
}
