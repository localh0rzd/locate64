//! `locate64 service` through the binary, with `--root`, `--name` and
//! `--backend`. Systemd cases that never call `systemctl` run on every
//! platform; the ones that do use a fake `systemctl` shell script first on
//! `PATH` (so no real systemd is touched) and are unix only. The Windows
//! Service Control Manager cases are in the `scm` module (Windows only).
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use tempfile::TempDir;

const NAME: &str = "locate64-test-server";

struct Env {
    root: TempDir,
    #[cfg(unix)]
    bin: TempDir,
}

impl Env {
    fn new() -> Env {
        Env {
            root: TempDir::new().unwrap(),
            #[cfg(unix)]
            bin: TempDir::new().unwrap(),
        }
    }

    /// A path of the Service below the root, built component by component so it
    /// prints as the binary prints it on every platform.
    fn below(&self, parts: &[&str]) -> PathBuf {
        parts
            .iter()
            .fold(self.root.path().to_path_buf(), |p, part| p.join(part))
    }

    fn unit(&self) -> PathBuf {
        self.below(&["etc", "systemd", "system", &format!("{NAME}.service")])
    }

    fn seed(&self) -> PathBuf {
        self.below(&["etc", "locate64", "seed.toml"])
    }

    #[cfg(unix)]
    fn data_dir(&self) -> PathBuf {
        self.below(&["var", "lib", "locate64"])
    }

    fn run_as(&self, elevated: &str, args: &[&str]) -> Output {
        self.run_with(elevated, args, "0")
    }

    /// `install` waits `wait_seconds` for `/healthz` (0: the first-run step is
    /// skipped, for the tests that are not about it).
    fn run_with(&self, elevated: &str, args: &[&str], wait_seconds: &str) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_locate64"));
        command
            .arg("service")
            .arg("--root")
            .arg(self.root.path())
            .args([
                "--name",
                NAME,
                "--backend",
                "systemd",
                "--elevated",
                elevated,
            ])
            .args(args);
        if args.contains(&"install") {
            command.args(["--wait-seconds", wait_seconds]);
            // the readability check looks at a binary every user can run, not
            // at wherever cargo put this one, unless the test names its own
            #[cfg(unix)]
            if !args.contains(&"--check-binary") {
                command.arg("--check-binary").arg(self.open_binary());
            }
        }
        #[cfg(unix)]
        command.env("PATH", self.path_with_fake());
        command.output().unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_as("true", args)
    }
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn files_under(dir: &std::path::Path) -> Vec<PathBuf> {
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

#[cfg(not(any(target_os = "linux", windows)))]
#[test]
fn without_a_backend_service_is_not_supported_here() {
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .args(["service", "status"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(stderr(&out).contains("not supported"), "{}", stderr(&out));
}

/// The lines of a unit that carry settings, without comments and `ExecStart=`.
fn settings(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| {
            !l.is_empty()
                && !l.starts_with('#')
                && !l.starts_with("ExecStart=")
                && !l.starts_with("bind = ")
        })
        .map(str::to_string)
        .collect()
}

#[test]
fn dry_run_prints_the_unit_and_the_starter_seed_and_writes_nothing() {
    let env = Env::new();
    let out = env.run(&["install", "--dry-run", "--bind", "0.0.0.0:26464"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains(&env.unit().display().to_string()), "{text}");
    assert!(text.contains(&env.seed().display().to_string()), "{text}");
    assert!(text.contains("bind = \"0.0.0.0:26464\""), "{text}");
    // the starter seed's hint follows --name
    assert!(
        text.contains(&format!("systemctl restart {NAME}.service")),
        "{text}"
    );
    assert!(
        text.contains("ExecStart=") && text.contains(" serve --config %d/seed.toml --data-dir "),
        "{text}"
    );
    assert!(files_under(env.root.path()).is_empty());
}

fn example_unit() -> String {
    fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/systemd/locate64-server.service"),
    )
    .unwrap()
}

#[test]
fn the_rendered_unit_is_the_documented_examples_with_only_the_listed_differences() {
    let example = example_unit();
    let env = Env::new();
    let out = env.run(&["install", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let rendered = stdout(&out);
    // the documented differences are the comments, the binary path and the
    // commented `SupplementaryGroups=` line (`--group`); every setting is the same
    assert_eq!(settings(&rendered), settings(&example));
    // ExecStart= differs in the binary path only
    let exec_args = |text: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix("ExecStart="))
            .and_then(|l| l.split_once(" serve "))
            .map(|(_, args)| args.to_string())
            .unwrap_or_default()
    };
    assert_eq!(
        exec_args(&example),
        "--config %d/seed.toml --data-dir /var/lib/locate64"
    );
    assert_eq!(exec_args(&rendered), exec_args(&example));
}

/// The value of the setting `name` in a unit text.
fn unit_setting(text: &str, name: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix(&format!("{name}=")))
        .map(str::to_string)
}

/// cloudflared runs in the Service's cgroup under the same hardening: it
/// reaches the internet over IPv4/IPv6 (TCP and QUIC), its Go runtime asks the
/// kernel for the interfaces over netlink, and it dies with the unit.
#[test]
fn the_unit_lets_cloudflared_connect_and_stops_it_with_the_cgroup() {
    let example = example_unit();
    let env = Env::new();
    let out = env.run(&["install", "--dry-run"]);
    let rendered = stdout(&out);
    for unit in [&rendered, &example] {
        let families = unit_setting(unit, "RestrictAddressFamilies").unwrap();
        let families: Vec<&str> = families.split_whitespace().collect();
        assert_eq!(
            families,
            ["AF_INET", "AF_INET6", "AF_UNIX", "AF_NETLINK"],
            "{unit}"
        );
        assert_eq!(
            unit_setting(unit, "KillMode").as_deref(),
            Some("control-group")
        );
        // the Server's default shutdown grace is 10 s; cloudflared's stop is within it
        let timeout: u64 = unit_setting(unit, "TimeoutStopSec")
            .unwrap()
            .parse()
            .unwrap();
        assert!(timeout > 10, "{timeout}");
        // nothing that would keep a Go program or its outbound traffic from running
        for denied in [
            "PrivateNetwork",
            "IPAddressDeny",
            "SystemCallFilter",
            "MemoryDenyWriteExecute",
        ] {
            assert_eq!(unit_setting(unit, denied), None, "{denied}");
        }
    }
}

#[test]
fn group_adds_supplementary_groups_to_the_unit() {
    let env = Env::new();
    let out = env.run(&["install", "--dry-run", "--group", "media"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.lines().any(|l| l == "SupplementaryGroups=media"),
        "{text}"
    );
    let plain = env.run(&["install", "--dry-run"]);
    assert!(!stdout(&plain).contains("SupplementaryGroups="));
}

#[test]
fn check_binary_without_root_is_refused() {
    let out = Command::new(env!("CARGO_BIN_EXE_locate64"))
        .args(["service", "--name", NAME, "--backend", "systemd"])
        .args(["--elevated", "true", "install", "--dry-run"])
        .args(["--check-binary", "/tmp/x"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(stderr(&out).contains("--root"), "{}", stderr(&out));
}

#[test]
fn a_group_name_that_is_not_a_plain_name_is_refused() {
    let env = Env::new();
    let out = env.run(&["install", "--dry-run", "--group", "a b\nExecStart=x"]);
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(stderr(&out).contains("--group"), "{}", stderr(&out));
}

#[test]
fn a_data_dir_outside_var_lib_is_refused() {
    let env = Env::new();
    let out = env.run(&["--data-dir", "/srv/locate64", "install", "--dry-run"]);
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("/var/lib"), "{err}");
    assert!(files_under(env.root.path()).is_empty());
}

#[test]
fn bind_with_an_existing_seed_file_is_refused() {
    let env = Env::new();
    fs::create_dir_all(env.seed().parent().unwrap()).unwrap();
    fs::write(env.seed(), "bind = \"127.0.0.1:9999\"\n").unwrap();
    let out = env.run(&["install", "--bind", "0.0.0.0:26464"]);
    assert_eq!(out.status.code(), Some(2));
    let err = stderr(&out);
    assert!(err.contains("`bind`"), "{err}");
    assert!(err.contains(&env.seed().display().to_string()), "{err}");
    assert!(!env.unit().exists());
}

#[test]
fn install_and_remove_without_root_are_refused() {
    let env = Env::new();
    let out = env.run_as("false", &["install"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("sudo locate64 service install"),
        "{}",
        stderr(&out)
    );
    let out = env.run_as("false", &["remove"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("root"), "{}", stderr(&out));
    assert!(files_under(env.root.path()).is_empty());
}

#[test]
fn status_and_remove_of_nothing_installed_succeed_and_touch_nothing() {
    let env = Env::new();
    let out = env.run(&["status"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("not installed"), "{}", stdout(&out));
    let out = env.run(&["remove"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(files_under(env.root.path()).is_empty());
}

#[test]
fn status_reads_the_binary_seed_and_data_dir_from_the_unit_file() {
    let env = Env::new();
    fs::create_dir_all(env.unit().parent().unwrap()).unwrap();
    fs::create_dir_all(env.seed().parent().unwrap()).unwrap();
    fs::write(
        env.unit(),
        "[Service]\nExecStart=/opt/bin/locate64 serve --config %d/seed.toml --data-dir /var/lib/x\n\
         LoadCredential=seed.toml:/etc/locate64/seed.toml\n",
    )
    .unwrap();
    fs::write(env.seed(), "bind = \"127.0.0.1:9999\"\n").unwrap();
    // `running`/`enabled` come from whichever systemctl is (not) there: not asserted
    let out = env.run_as("false", &["status"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("installed\n"), "{text}");
    assert!(text.contains("url: https://127.0.0.1:9999"), "{text}");
    assert!(text.contains("binary: /opt/bin/locate64"), "{text}");
    assert!(
        text.contains(&format!("seed file: {}", env.seed().display())),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "data directory: {}",
            env.below(&["var", "lib", "x"]).display()
        )),
        "{text}"
    );
}

#[test]
fn status_says_why_the_url_is_unknown_when_the_seed_is_missing() {
    let env = Env::new();
    fs::create_dir_all(env.unit().parent().unwrap()).unwrap();
    fs::write(
        env.unit(),
        "[Service]\nExecStart=/opt/bin/locate64 serve --config %d/seed.toml --data-dir /var/lib/x\n\
         LoadCredential=seed.toml:/etc/locate64/seed.toml\n",
    )
    .unwrap();
    let out = env.run(&["status"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("url: unknown ("), "{text}");
}

#[cfg(unix)]
impl Env {
    /// A fake `systemctl` that records its arguments and answers `show`, and a
    /// fake `journalctl` (see `first_run`); both go first on `PATH`.
    /// `disable-fails` makes `disable` fail; `not-loaded` makes `show` report
    /// `LoadState=not-found`.
    fn fake_systemctl(&self) {
        use std::os::unix::fs::PermissionsExt;
        let path = self.bin.path().join("systemctl");
        let dir = self.bin.path().display();
        fs::write(
            &path,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{dir}/calls.txt'\n\
                 case \"$1\" in\n\
                 show) echo 'ActiveState=active'; echo 'UnitFileState=enabled'; \
                 if [ -e '{dir}/not-loaded' ]; then echo 'LoadState=not-found'; else echo 'LoadState=loaded'; fi;;\n\
                 disable) if [ -e '{dir}/disable-fails' ]; then echo 'boom' >&2; exit 1; fi;;\n\
                 esac\nexit 0\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        // a fake `journalctl`: prints journal.txt, or tail.txt for `-n`
        let journalctl = self.bin.path().join("journalctl");
        fs::write(
            &journalctl,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{dir}/journal-calls.txt'\n\
                 case \"$*\" in\n\
                 *' -n '*) cat '{dir}/tail.txt' 2>/dev/null;;\n\
                 *) cat '{dir}/journal.txt' 2>/dev/null;;\n\
                 esac\nexit 0\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&journalctl, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A file every user may run, in a directory every user may enter.
    fn open_binary(&self) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = self.bin.path();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        let path = dir.join("open-locate64");
        fs::write(&path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A runnable file in a directory with the given mode, the directory in
    /// our own group.
    fn binary_in_dir_with_mode(&self, mode: u32) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        // the directory of private/ is a tempfile 0700 one; open it up so only
        // private/ decides
        fs::set_permissions(self.bin.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let dir = self.bin.path().join("private");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("locate64");
        fs::write(&path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    /// `PATH` with the fake `systemctl` first.
    fn path_with_fake(&self) -> std::ffi::OsString {
        self.fake_systemctl();
        let mut dirs = vec![self.bin.path().to_path_buf()];
        dirs.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        std::env::join_paths(dirs).unwrap()
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.bin.path().join("calls.txt"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

#[cfg(unix)]
mod with_fake_systemctl {
    use super::{Env, NAME, stderr, stdout};
    use std::fs;

    #[test]
    fn dry_run_does_not_call_systemctl() {
        let env = Env::new();
        assert_eq!(env.run(&["install", "--dry-run"]).status.code(), Some(0));
        assert!(env.calls().is_empty());
    }

    #[test]
    fn install_writes_the_unit_and_a_private_seed_and_enables_the_service() {
        use std::os::unix::fs::PermissionsExt;
        let env = Env::new();
        let out = env.run(&["install"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let unit = fs::read_to_string(env.unit()).unwrap();
        let exe = env!("CARGO_BIN_EXE_locate64");
        assert!(
            unit.contains(&format!(
                "ExecStart={exe} serve --config %d/seed.toml --data-dir /var/lib/locate64"
            )),
            "{unit}"
        );
        assert!(
            unit.contains("LoadCredential=seed.toml:/etc/locate64/seed.toml"),
            "{unit}"
        );
        assert!(unit.contains("StateDirectory=locate64\n"), "{unit}");
        let seed = fs::read_to_string(env.seed()).unwrap();
        assert!(seed.contains("bind = \"127.0.0.1:26464\""), "{seed}");
        let mode = fs::metadata(env.seed()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            env.calls(),
            [
                "daemon-reload".to_string(),
                format!("enable --now {NAME}.service")
            ]
        );
    }

    #[test]
    fn config_and_a_data_dir_below_var_lib_override_the_defaults() {
        let env = Env::new();
        // paths of the Service: on disk they sit below the root
        let out = env.run(&[
            "--config",
            "/srv/locate64/seed.toml",
            "--data-dir",
            "/var/lib/locate64/custom",
            "install",
        ]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(
            env.root.path().join("srv/locate64/seed.toml").exists(),
            "the seed file is created below the root"
        );
        let unit = fs::read_to_string(env.unit()).unwrap();
        assert!(
            unit.contains("LoadCredential=seed.toml:/srv/locate64/seed.toml"),
            "{unit}"
        );
        assert!(
            unit.contains("--data-dir /var/lib/locate64/custom"),
            "{unit}"
        );
        assert!(unit.contains("StateDirectory=locate64/custom\n"), "{unit}");
    }

    #[test]
    fn a_second_install_rewrites_the_unit_keeps_the_seed_and_restarts() {
        let env = Env::new();
        assert_eq!(env.run(&["install"]).status.code(), Some(0));
        fs::write(env.seed(), "bind = \"127.0.0.1:9999\"\n# mine\n").unwrap();
        fs::write(env.unit(), "stale").unwrap();
        let out = env.run(&["install"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(
            fs::read_to_string(env.unit())
                .unwrap()
                .contains("DynamicUser=yes")
        );
        assert_eq!(
            fs::read_to_string(env.seed()).unwrap(),
            "bind = \"127.0.0.1:9999\"\n# mine\n"
        );
        let calls = env.calls();
        assert_eq!(
            calls.last().map(String::as_str),
            Some(format!("restart {NAME}.service").as_str()),
            "{calls:?}"
        );
    }

    fn own_group() -> String {
        let out = std::process::Command::new("id")
            .arg("-gn")
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    #[test]
    fn a_binary_in_a_directory_others_cannot_enter_is_refused_naming_the_path() {
        let env = Env::new();
        let binary = env.binary_in_dir_with_mode(0o750);
        let out = env.run(&["install", "--check-binary", binary.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
        let err = stderr(&out);
        assert!(err.contains(&binary.display().to_string()), "{err}");
        let blocking = binary.parent().unwrap().display().to_string();
        assert!(err.contains(&format!("{blocking} (mode 0750)")), "{err}");
        assert!(err.contains("/usr/local/bin"), "{err}");
        assert!(!env.unit().exists());
        assert!(env.calls().is_empty());
    }

    #[test]
    fn the_same_binary_is_accepted_when_group_grants_access() {
        let env = Env::new();
        let binary = env.binary_in_dir_with_mode(0o750);
        let group = own_group();
        let out = env.run(&[
            "install",
            "--check-binary",
            binary.to_str().unwrap(),
            "--group",
            &group,
        ]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let unit = fs::read_to_string(env.unit()).unwrap();
        assert!(
            unit.contains(&format!("\nSupplementaryGroups={group}\n")),
            "{unit}"
        );
    }

    #[test]
    fn an_unknown_group_is_refused() {
        let env = Env::new();
        let out = env.run(&["install", "--group", "no-such-group-locate64"]);
        assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
        assert!(
            stderr(&out).contains("no-such-group-locate64"),
            "{}",
            stderr(&out)
        );
        assert!(!env.unit().exists());
    }

    #[test]
    fn a_reinstall_with_a_changed_flag_prints_the_changed_definition_lines() {
        let env = Env::new();
        let first = env.run(&["install"]);
        assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
        assert!(
            !stdout(&first).contains("changed"),
            "a fresh install has nothing to compare: {}",
            stdout(&first)
        );
        let out = env.run(&["--data-dir", "/var/lib/locate64/other", "install"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.contains(&"-StateDirectory=locate64"), "{text}");
        assert!(lines.contains(&"+StateDirectory=locate64/other"), "{text}");
        assert!(
            !lines.iter().any(|l| l.contains("DynamicUser")),
            "unchanged lines are not listed: {text}"
        );
    }

    #[test]
    fn an_unchanged_reinstall_says_nothing_changed() {
        let env = Env::new();
        assert_eq!(env.run(&["install"]).status.code(), Some(0));
        let out = env.run(&["install"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(
            stdout(&out).contains("Service definition unchanged"),
            "{}",
            stdout(&out)
        );
    }

    #[test]
    fn remove_keeps_the_seed_and_data_and_a_second_remove_is_a_no_op() {
        let env = Env::new();
        assert_eq!(env.run(&["install"]).status.code(), Some(0));
        fs::create_dir_all(env.data_dir()).unwrap();
        fs::write(env.data_dir().join("state.db"), "x").unwrap();
        let out = env.run(&["remove"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        assert!(text.contains(&env.seed().display().to_string()), "{text}");
        assert!(
            text.contains(&env.data_dir().display().to_string()),
            "{text}"
        );
        assert!(!env.unit().exists());
        assert!(env.seed().exists());
        assert!(env.data_dir().join("state.db").exists());
        let calls = env.calls();
        assert!(
            calls.contains(&format!("disable --now {NAME}.service")),
            "{calls:?}"
        );
        assert_eq!(calls.last().map(String::as_str), Some("daemon-reload"));

        let before = env.calls().len();
        let again = env.run(&["remove"]);
        assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
        assert_eq!(env.calls().len(), before, "nothing installed, no calls");
    }

    #[test]
    fn a_failed_disable_is_an_error_and_keeps_the_unit_unless_it_was_never_loaded() {
        let env = Env::new();
        assert_eq!(env.run(&["install"]).status.code(), Some(0));
        fs::write(env.bin.path().join("disable-fails"), "").unwrap();
        let out = env.run(&["remove"]);
        assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
        assert!(stderr(&out).contains("boom"), "{}", stderr(&out));
        assert!(env.unit().exists());

        fs::write(env.bin.path().join("not-loaded"), "").unwrap();
        let out = env.run(&["remove"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(!env.unit().exists());
    }

    #[test]
    fn status_prints_the_fields_from_systemctl_show() {
        let env = Env::new();
        assert_eq!(env.run(&["install"]).status.code(), Some(0));
        // status works without root
        let out = env.run_as("false", &["status"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        assert!(text.contains("installed\n"), "{text}");
        assert!(text.contains("running: yes"), "{text}");
        assert!(text.contains("enabled at boot: yes"), "{text}");
        assert!(text.contains("url: https://127.0.0.1:26464"), "{text}");
        assert!(
            text.contains(&format!("binary: {}", env!("CARGO_BIN_EXE_locate64"))),
            "{text}"
        );
        assert!(
            text.contains(&format!("seed file: {}", env.seed().display())),
            "{text}"
        );
        assert!(
            text.contains(&format!("data directory: {}", env.data_dir().display())),
            "{text}"
        );
    }
}

/// First run of `install`: wait for `/healthz`, then the URL and the setup
/// token (or why there is none). A fake `journalctl` stands in for the
/// journal, a local listener or a real `serve` for the Server.
#[cfg(unix)]
mod first_run {
    use super::{Env, NAME, stderr, stdout};
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    const TOKEN_LINE: &str = "Admin setup token (one-time): s3cr3t-token";

    impl Env {
        /// What the fake `journalctl` prints for the log since the start.
        fn journal(&self, text: &str) {
            fs::write(self.bin.path().join("journal.txt"), text).unwrap();
        }

        /// What it prints for the last lines (`-n`).
        fn journal_tail(&self, text: &str) {
            fs::write(self.bin.path().join("tail.txt"), text).unwrap();
        }

        fn journal_calls(&self) -> Vec<String> {
            fs::read_to_string(self.bin.path().join("journal-calls.txt"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }

        /// A seed file the Service reads: plain HTTP on `port`.
        fn seed_for(&self, port: u16, more: &str) {
            fs::create_dir_all(self.seed().parent().unwrap()).unwrap();
            fs::write(
                self.seed(),
                format!("bind = \"127.0.0.1:{port}\"\ntls = \"off\"\n{more}"),
            )
            .unwrap();
        }
    }

    /// A `/healthz` that answers 200; records each request line.
    fn healthz(paths: &Arc<Mutex<Vec<String>>>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let paths = paths.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                paths
                    .lock()
                    .unwrap()
                    .push(head.lines().next().unwrap_or("").to_string());
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        port
    }

    #[test]
    fn install_prints_the_url_and_the_setup_token_from_the_journal() {
        let env = Env::new();
        let port = healthz(&Arc::default());
        env.seed_for(port, "");
        env.journal(&format!("starting\n{TOKEN_LINE}\nlistening\n"));
        let out = env.run_with("true", &["install"], "30");
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        assert!(
            text.contains(&format!("url: http://127.0.0.1:{port}")),
            "{text}"
        );
        assert!(text.contains("setup token: s3cr3t-token"), "{text}");
        // only this start's log: `--since` a time, for this unit
        let calls = env.journal_calls();
        assert!(
            calls
                .iter()
                .any(|c| c.contains(&format!("-u {NAME}.service")) && c.contains("--since @")),
            "{calls:?}"
        );
    }

    #[test]
    fn an_admin_who_already_has_a_password_is_told_so_and_gets_no_token() {
        let env = Env::new();
        let port = healthz(&Arc::default());
        env.seed_for(port, "");
        env.journal("Admin password is already set; no setup step needed\n");
        let out = env.run_with("true", &["install"], "30");
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        assert!(text.contains("the Admin is already set up"), "{text}");
        assert!(!text.contains("setup token:"), "{text}");
    }

    #[test]
    fn without_a_token_line_install_prints_the_journalctl_command() {
        let env = Env::new();
        let port = healthz(&Arc::default());
        env.seed_for(port, "");
        env.journal("starting\nlistening\n");
        let out = env.run_with("true", &["install"], "30");
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        assert!(
            text.contains(&format!("journalctl -u {NAME}.service")),
            "{text}"
        );
        assert!(!text.contains("setup token:"), "{text}");
    }

    #[test]
    fn a_healthz_that_never_answers_fails_within_the_timeout_with_the_last_log_lines() {
        let env = Env::new();
        // accepts the connection and never replies
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let held = std::thread::spawn(move || {
            let mut open = Vec::new();
            for stream in listener.incoming().flatten() {
                open.push(stream);
            }
        });
        env.seed_for(port, "");
        env.journal_tail("boom: cannot open the database\n");
        // how long it waits is proven in-process, where a busy machine cannot
        // stretch it: the wait cuts each ask short (service_first_run) and an
        // ask honours its budget against a silent Server (healthcheck_cmd);
        // a wall-clock bound on this whole command failed under load
        let out = env.run_with("true", &["install"], "2");
        assert_ne!(out.status.code(), Some(0));
        let err = stderr(&out);
        assert!(err.contains("boom: cannot open the database"), "{err}");
        assert!(err.contains("/healthz"), "{err}");
        drop(held);
    }

    #[test]
    fn the_healthcheck_follows_the_seed_files_base_path_and_a_wildcard_bind() {
        let env = Env::new();
        let paths = Arc::default();
        let port = healthz(&paths);
        fs::create_dir_all(env.seed().parent().unwrap()).unwrap();
        // 0.0.0.0 is not an address to connect to: the check goes to loopback
        fs::write(
            env.seed(),
            format!("bind = \"0.0.0.0:{port}\"\ntls = \"off\"\nbase_path = \"/lc\"\n"),
        )
        .unwrap();
        env.journal(&format!("{TOKEN_LINE}\n"));
        let out = env.run_with("true", &["install"], "30");
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(
            stdout(&out).contains(&format!("url: http://127.0.0.1:{port}/lc")),
            "{}",
            stdout(&out)
        );
        let seen = paths.lock().unwrap().clone();
        assert_eq!(seen, ["GET /lc/healthz HTTP/1.1"]);
    }

    #[test]
    fn the_healthcheck_accepts_the_servers_self_signed_certificate() {
        use std::process::{Command, Stdio};
        let env = Env::new();
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        // TLS is the default: the seed file says nothing about it
        fs::create_dir_all(env.seed().parent().unwrap()).unwrap();
        fs::write(env.seed(), format!("bind = \"127.0.0.1:{port}\"\n")).unwrap();
        let data = tempfile::TempDir::new().unwrap();
        let serve_log = env.bin.path().join("serve.log");
        let mut server = Command::new(env!("CARGO_BIN_EXE_locate64"))
            .arg("serve")
            .arg("--config")
            .arg(env.seed())
            .arg("--data-dir")
            .arg(data.path())
            .stderr(Stdio::from(fs::File::create(&serve_log).unwrap()))
            .spawn()
            .unwrap();
        env.journal(&format!("{TOKEN_LINE}\n"));
        let out = env.run_with("true", &["install"], "30");
        server.kill().unwrap();
        server.wait().unwrap();
        let served = fs::read_to_string(&serve_log).unwrap_or_default();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}
serve said:
{served}",
            stderr(&out)
        );
        let text = stdout(&out);
        assert!(
            text.contains(&format!("url: https://127.0.0.1:{port}")),
            "{text}"
        );
    }
}

/// The Windows SCM backend. Everything here but the opt-in real-SCM test runs
/// without Administrator rights: `--dry-run`, the refusals, and `status` and
/// `remove` of a service that is not there only need to connect to the SCM.
#[cfg(windows)]
mod scm {
    use super::{stderr, stdout};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};
    use tempfile::TempDir;

    const NAME: &str = "l64test-unit";

    fn locate64(args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_locate64"))
            .args(args)
            .output()
            .unwrap()
    }

    fn service(extra: &[&str], action: &[&str]) -> Output {
        let mut args = vec!["service", "--name", NAME, "--backend", "scm"];
        args.extend_from_slice(extra);
        args.extend_from_slice(action);
        locate64(&args)
    }

    #[test]
    fn dry_run_prints_the_service_parameters_and_registers_nothing() {
        let dir = TempDir::new().unwrap();
        let seed = dir.path().join("seed.toml");
        let data = dir.path().join("data");
        let out = locate64(&[
            "--config",
            seed.to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "service",
            "--name",
            NAME,
            "--backend",
            "scm",
            "install",
            "--dry-run",
        ]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        assert!(text.contains(&format!("name: {NAME}\n")), "{text}");
        assert!(
            text.contains(&format!("account: NT SERVICE\\{NAME}")),
            "{text}"
        );
        assert!(text.contains("start: automatic"), "{text}");
        assert!(text.contains("on failure: restart"), "{text}");
        assert!(
            text.contains(&format!(
                "serve --windows-service --config {} --data-dir {}",
                seed.display(),
                data.display()
            )),
            "{text}"
        );
        assert!(!data.exists(), "dry-run creates nothing");
        assert!(!seed.exists());
        assert!(stdout(&service(&[], &["status"])).contains("not installed"));
    }

    #[test]
    fn install_and_remove_without_administrator_rights_are_refused() {
        for action in ["install", "remove"] {
            let out = service(&["--elevated", "false"], &[action]);
            assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
            let err = stderr(&out);
            assert!(err.contains("Administrator"), "{err}");
            assert!(err.contains("elevated prompt"), "{err}");
        }
    }

    #[test]
    fn status_and_remove_of_a_service_that_is_not_installed_say_so() {
        let out = service(&[], &["status"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(stdout(&out).contains("not installed"), "{}", stdout(&out));
        // `--elevated true` skips the rights check; the SCM is only asked to connect
        let out = service(&["--elevated", "true"], &["remove"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(
            stdout(&out).contains("nothing to remove"),
            "{}",
            stdout(&out)
        );
    }

    fn install_args<'a>(seed: &'a Path, data: &'a Path, more: &[&'a str]) -> Output {
        // the binary under test sits in a profile the Service could not read, so the
        // check looks at a system binary instead; `--root` is the drive itself, which
        // leaves every path as it is
        let root = seed.ancestors().last().unwrap().to_str().unwrap();
        let system = format!(r"{}\System32\cmd.exe", std::env::var("SystemRoot").unwrap());
        let mut args = vec![
            "--config",
            seed.to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "service",
            "--name",
            NAME,
            "--backend",
            "scm",
            "--elevated",
            "true",
            "--root",
            root,
            "install",
            "--check-binary",
            &system,
        ];
        args.extend_from_slice(more);
        locate64(&args)
    }

    #[test]
    fn dry_run_shows_the_access_rights_and_the_starter_seed() {
        let dir = TempDir::new().unwrap();
        let seed = dir.path().join("conf").join("seed.toml");
        let data = dir.path().join("data");
        let out = install_args(&seed, &data, &["--dry-run", "--bind", "0.0.0.0:9000"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        assert!(
            text.contains(&format!("# access rights of {}\n", data.display())),
            "{text}"
        );
        // the seed's directory does not exist yet, so install makes and protects it too
        assert!(
            text.contains(&format!(
                "# access rights of {}\n",
                seed.parent().unwrap().display()
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!("# access rights of {}\n", seed.display())),
            "{text}"
        );
        assert!(text.contains("owner: Administrators"), "{text}");
        assert!(
            text.contains("inherited access from the parent folder: removed"),
            "{text}"
        );
        assert!(
            text.contains(&format!(r"NT SERVICE\{NAME}: modify")),
            "{text}"
        );
        assert!(text.contains("SYSTEM: full control"), "{text}");
        assert!(text.contains(&format!("# {}\n", seed.display())), "{text}");
        assert!(text.contains("bind = \"0.0.0.0:9000\""), "{text}");
        assert!(
            text.contains("system shutdown: the Service gets 30 s"),
            "{text}"
        );
        assert!(!data.exists() && !seed.exists());
    }

    #[test]
    fn the_starter_seed_binds_to_the_default_address() {
        let dir = TempDir::new().unwrap();
        let out = install_args(
            &dir.path().join("seed.toml"),
            &dir.path().join("data"),
            &["--dry-run"],
        );
        let text = stdout(&out);
        assert!(
            text.contains(&format!("bind = \"{}\"", locate64_server::DEFAULT_BIND)),
            "{text}"
        );
    }

    #[test]
    fn bind_with_an_existing_seed_file_is_refused() {
        let dir = TempDir::new().unwrap();
        let seed = dir.path().join("seed.toml");
        std::fs::write(&seed, "bind = \"127.0.0.1:9999\"\n").unwrap();
        let out = install_args(&seed, &dir.path().join("data"), &["--bind", "0.0.0.0:1"]);
        assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
        let err = stderr(&out);
        assert!(
            err.contains("`bind`") && err.contains(&seed.display().to_string()),
            "{err}"
        );
    }

    /// A directory junction, made the way an unprivileged user can.
    fn junction(link: &Path, target: &Path) {
        let made = Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", stdout(&made));
    }

    #[test]
    fn a_data_directory_that_is_a_junction_is_refused_before_anything_is_registered() {
        let dir = TempDir::new().unwrap();
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        let data = dir.path().join("data");
        junction(&data, &elsewhere);
        let out = install_args(&dir.path().join("seed.toml"), &data, &[]);
        assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
        let err = stderr(&out);
        assert!(err.contains(&data.display().to_string()), "{err}");
        assert!(err.contains("junction"), "{err}");
        assert!(stdout(&service(&[], &["status"])).contains("not installed"));
    }

    #[test]
    fn a_seed_file_with_a_second_hard_link_is_refused() {
        let dir = TempDir::new().unwrap();
        let seed = dir.path().join("seed.toml");
        std::fs::write(&seed, "bind = \"127.0.0.1:9999\"\n").unwrap();
        std::fs::hard_link(&seed, dir.path().join("alias.toml")).unwrap();
        let out = install_args(&seed, &dir.path().join("data"), &[]);
        assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
        let err = stderr(&out);
        assert!(err.contains(&seed.display().to_string()), "{err}");
        assert!(err.contains("hard links"), "{err}");
        assert!(stdout(&service(&[], &["status"])).contains("not installed"));
    }

    #[test]
    fn a_binary_only_the_installing_user_can_read_is_refused_before_anything_is_registered() {
        let dir = TempDir::new().unwrap();
        let binary = dir.path().join("locate64.exe");
        std::fs::write(&binary, "x").unwrap();
        // like a binary in a user's profile: no access for Users
        let user = std::env::var("USERNAME").unwrap();
        let icacls = Command::new("icacls.exe")
            .arg(&binary)
            .args(["/inheritance:r", "/grant:r"])
            .arg(format!("{user}:F"))
            .output()
            .unwrap();
        assert!(icacls.status.success(), "{}", stdout(&icacls));
        let root = dir.path().join("root");
        let seed = dir.path().join("seed.toml");
        let data = dir.path().join("data");
        let out = locate64(&[
            "--config",
            seed.to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "service",
            "--name",
            NAME,
            "--backend",
            "scm",
            "--elevated",
            "true",
            "--root",
            root.to_str().unwrap(),
            "install",
            "--check-binary",
            binary.to_str().unwrap(),
        ]);
        assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
        let err = stderr(&out);
        assert!(err.contains(&binary.display().to_string()), "{err}");
        assert!(err.contains("cannot read and execute"), "{err}");
        assert!(!root.exists() && !data.exists() && !seed.exists());
        assert!(stdout(&service(&[], &["status"])).contains("not installed"));
    }

    #[test]
    fn serve_windows_service_from_a_console_explains_itself() {
        let out = locate64(&["serve", "--windows-service"]);
        assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
        let err = stderr(&out);
        assert!(err.contains("Service Control Manager"), "{err}");
    }

    // ---- the real SCM (Administrator rights; `LOCATE64_TEST_WINDOWS_SERVICE=1`) ----

    /// Prefix of the service names this test creates.
    const REAL_PREFIX: &str = "l64test-scm-";

    fn sc(args: &[&str]) -> Output {
        Command::new("sc.exe").args(args).output().unwrap()
    }

    fn delete_event_source(name: &str) {
        let _ = Command::new("reg.exe")
            .args([
                "delete",
                &format!(r"HKLM\SYSTEM\CurrentControlSet\Services\EventLog\Application\{name}"),
                "/f",
            ])
            .output();
    }

    /// Stops and deletes a service and its Event Log source; harmless when absent.
    fn wipe(name: &str) {
        let _ = sc(&["stop", name]);
        let _ = sc(&["delete", name]);
        delete_event_source(name);
    }

    /// Deletes the services a killed earlier run of this test left behind.
    fn sweep_leftovers() {
        let listed = sc(&["query", "type=", "service", "state=", "all"]);
        for line in String::from_utf8_lossy(&listed.stdout).lines() {
            if let Some(name) = line.trim().strip_prefix("SERVICE_NAME:")
                && name.trim().starts_with(REAL_PREFIX)
            {
                wipe(name.trim());
            }
        }
    }

    /// Wipes the service however the test ends.
    struct Wipe(String);

    impl Drop for Wipe {
        fn drop(&mut self) {
            wipe(&self.0);
        }
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn healthz_answers(addr: &str) -> bool {
        use std::io::{Read, Write};
        let Ok(mut tcp) = std::net::TcpStream::connect(addr) else {
            return false;
        };
        let _ = tcp.write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        let mut reply = String::new();
        let _ = tcp.read_to_string(&mut reply);
        reply.starts_with("HTTP/1.1 200")
    }

    fn state_of(name: &str) -> String {
        stdout(&sc(&["query", name]))
    }

    /// Runs only with `LOCATE64_TEST_WINDOWS_SERVICE=1` in an elevated shell. The
    /// test binary must not be under a user profile (install refuses it; a `target` directory in
    /// `C:\Users\<you>` is): the virtual account `NT SERVICE\<name>` cannot read the
    /// binary there and the Service would not start. The Windows CI runner's
    /// workspace is outside any profile.
    ///
    /// To run it locally, from an elevated PowerShell (Run as administrator), with the
    /// build output outside any profile:
    ///
    /// ```text
    /// $env:LOCATE64_TEST_WINDOWS_SERVICE = "1"
    /// $env:CARGO_TARGET_DIR = "C:\locate64-target"
    /// cargo test -p locate64-cli --test integration install_run_stop_and_remove_against_the_real_service_control_manager
    /// ```
    ///
    /// It installs, stops and removes services named `l64test-scm-<pid>` and deletes
    /// leftovers of a killed earlier run; it changes nothing else on the machine.
    #[test]
    fn install_run_stop_and_remove_against_the_real_service_control_manager() {
        if std::env::var_os("LOCATE64_TEST_WINDOWS_SERVICE").is_none_or(|v| v != "1") {
            eprintln!("skipped: set LOCATE64_TEST_WINDOWS_SERVICE=1 and run elevated");
            return;
        }
        sweep_leftovers();
        let name = format!("{REAL_PREFIX}{}", std::process::id());
        let _wipe = Wipe(name.clone());
        let dir = TempDir::new().unwrap();
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let seed: PathBuf = dir.path().join("seed.toml");
        std::fs::write(&seed, format!("bind = \"{addr}\"\ntls = \"off\"\n")).unwrap();
        let data = dir.path().join("data");
        // a file that is already there when install protects the directory
        std::fs::create_dir(&data).unwrap();
        std::fs::write(data.join("old.txt"), "old").unwrap();
        let run = |action: &[&str]| {
            let mut args = vec![
                "--config",
                seed.to_str().unwrap(),
                "--data-dir",
                data.to_str().unwrap(),
                "service",
                "--name",
                &name,
            ];
            args.extend_from_slice(action);
            locate64(&args)
        };

        let out = run(&["install"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        crate::cli::until("/healthz answers", || healthz_answers(&addr));
        // install waited for /healthz and printed the URL and the one-time setup token
        let text = stdout(&out);
        assert!(text.contains(&format!("url: http://{addr}")), "{text}");
        let token = text
            .lines()
            .find_map(|l| l.strip_prefix("setup token: "))
            .unwrap_or_else(|| panic!("install prints the setup token: {text}"));
        assert!(!token.trim().is_empty(), "{text}");

        // a reinstall leaves the seed file byte for byte as it is and reports no change
        let seed_before = std::fs::read(&seed).unwrap();
        let again = run(&["install"]);
        assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
        assert_eq!(std::fs::read(&seed).unwrap(), seed_before);
        assert!(
            stdout(&again).contains("Service definition unchanged"),
            "{}",
            stdout(&again)
        );
        crate::cli::until("/healthz answers after the reinstall", || {
            healthz_answers(&addr)
        });

        let status = stdout(&run(&["status"]));
        assert!(status.contains("running: yes"), "{status}");
        assert!(status.contains("enabled at boot: yes"), "{status}");
        assert!(
            status.contains(&format!("url: https://{addr}"))
                || status.contains(&format!("url: http://{addr}")),
            "{status}"
        );
        assert!(
            status.contains(&format!("seed file: {}", seed.display())),
            "{status}"
        );
        assert!(
            status.contains(&format!("data directory: {}", data.display())),
            "{status}"
        );

        // the account and the restart actions are what the ticket asks for
        let config = stdout(&sc(&["qc", &name]));
        assert!(config.contains(&format!(r"NT SERVICE\{name}")), "{config}");
        assert!(config.contains("AUTO_START"), "{config}");
        let failure = stdout(&sc(&["qfailure", &name]));
        assert!(failure.contains("RESTART"), "{failure}");

        // the access rights install set: the service account, SYSTEM and Administrators only
        assert_only_service_system_and_administrators(&data, &name, "(M)");
        assert_only_service_system_and_administrators(&seed, &name, "(R)");
        // what was already in the data directory inherits the same three accounts
        let old = Command::new("icacls.exe")
            .arg(data.join("old.txt"))
            .output()
            .unwrap();
        let old = stdout(&old);
        let entries: Vec<&str> = old.lines().filter(|l| l.contains(":(")).collect();
        assert_eq!(entries.len(), 3, "{old}");
        assert!(entries.iter().all(|l| l.contains("(I)")), "{old}");
        assert!(
            !old.contains(r"BUILTIN\Users") && !old.contains("Everyone"),
            "{old}"
        );

        // stop through the SCM: the Server shuts down gracefully
        let stopped = sc(&["stop", &name]);
        assert!(stopped.status.success(), "{}", stdout(&stopped));
        crate::cli::until("the service is stopped", || {
            state_of(&name).contains("STOPPED")
        });
        let log = std::fs::read_to_string(Path::new(&data).join("serve.log")).unwrap();
        assert!(log.contains("locate64 server shutting down"), "{log}");
        assert!(!healthz_answers(&addr));

        let out = run(&["remove"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        assert!(text.contains(&seed.display().to_string()), "{text}");
        assert!(text.contains(&data.display().to_string()), "{text}");
        assert_eq!(sc(&["query", &name]).status.code(), Some(1060));
        assert!(
            data.join("serve.log").exists(),
            "the data directory remains"
        );
        assert!(seed.exists());
        assert!(stdout(&run(&["status"])).contains("not installed"));

        // a start failure (a `bind` that is no address): `StartService` succeeds
        // once the dispatcher connects, so the Service is registered and started,
        // then install's first-run wait says it cannot start (exit 2), and the
        // explanation is in the Event Log
        std::fs::write(&seed, "bind = \"not an address\"\n").unwrap();
        let out = run(&["install"]);
        assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
        assert!(
            stderr(&out).contains("the Service cannot start"),
            "{}",
            stderr(&out)
        );
        crate::cli::until("the start failure is in the Event Log", || {
            let events = Command::new("wevtutil.exe")
                .args([
                    "qe",
                    "Application",
                    &format!("/q:*[System[Provider[@Name='{name}']]]"),
                    "/c:5",
                    "/rd:true",
                    "/f:text",
                ])
                .output()
                .unwrap();
            stdout(&events).contains("locate64 server failed")
        });
        // the SCM may be restarting the failed Service; remove copes with that
        assert_eq!(run(&["remove"]).status.code(), Some(0));

        // the removed service must be gone before its name is used again
        crate::cli::until("the removed service is gone", || {
            sc(&["query", &name]).status.code() == Some(1060)
        });

        // without a seed file install makes a starter one, under protected access rights
        let fresh = dir.path().join("fresh");
        let starter = fresh.join("conf").join("seed.toml");
        let fresh_data = fresh.join("data");
        let bind = format!("127.0.0.1:{}", free_port());
        let out = locate64(&[
            "--config",
            starter.to_str().unwrap(),
            "--data-dir",
            fresh_data.to_str().unwrap(),
            "service",
            "--name",
            &name,
            "install",
            "--bind",
            &bind,
        ]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        // a finished install starts at boot
        assert!(stdout(&sc(&["qc", &name])).contains("AUTO_START"));
        let text = std::fs::read_to_string(&starter).unwrap();
        assert!(text.contains(&format!("bind = \"{bind}\"")), "{text}");
        for (path, rights) in [
            (&starter, "(R)"),
            (&starter.parent().unwrap().to_path_buf(), "(R)"),
            (&fresh_data, "(M)"),
        ] {
            assert_only_service_system_and_administrators(path, &name, rights);
        }
        assert_eq!(run_for(&starter, &fresh_data, &name, "remove"), 0);
    }

    /// `icacls` lists the service account, SYSTEM and Administrators and nothing
    /// else (no Users, no Everyone, no inherited entry).
    fn assert_only_service_system_and_administrators(
        path: &Path,
        name: &str,
        service_rights: &str,
    ) {
        let out = Command::new("icacls.exe").arg(path).output().unwrap();
        let listing = stdout(&out);
        let entries = listing.lines().filter(|l| l.contains(":(")).count();
        assert!(
            !listing.contains("(I)"),
            "inherited access on {}: {listing}",
            path.display()
        );
        for who in [
            r"BUILTIN\Users",
            "Everyone",
            r"NT AUTHORITY\Authenticated Users",
        ] {
            assert!(
                !listing.contains(who),
                "{who} on {}: {listing}",
                path.display()
            );
        }
        assert!(
            listing.contains(&format!(r"NT SERVICE\{name}")),
            "{listing}"
        );
        let service_line = listing
            .lines()
            .find(|l| l.contains(&format!(r"NT SERVICE\{name}:")))
            .unwrap_or("");
        assert!(
            service_line.contains(service_rights),
            "{service_line} on {}",
            path.display()
        );
        assert!(listing.contains(r"NT AUTHORITY\SYSTEM"), "{listing}");
        assert!(listing.contains(r"BUILTIN\Administrators"), "{listing}");
        assert_eq!(entries, 3, "{listing}");
    }

    fn run_for(seed: &Path, data: &Path, name: &str, action: &str) -> i32 {
        locate64(&[
            "--config",
            seed.to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "service",
            "--name",
            name,
            action,
        ])
        .status
        .code()
        .unwrap_or(-1)
    }
}
