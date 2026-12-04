//! `locate64 service` through the binary, with `--root`, `--name` and
//! `--backend systemd`. Cases that never call `systemctl` run on every
//! platform; the ones that do use a fake `systemctl` shell script first on
//! `PATH` (so no real systemd is touched) and are unix only.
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

#[cfg(not(target_os = "linux"))]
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

#[test]
fn the_rendered_unit_is_the_documented_examples_with_only_the_listed_differences() {
    let example = fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/systemd/locate64-server.service"),
    )
    .unwrap();
    let mut expected: Vec<String> = settings(&example)
        .into_iter()
        // the settings come from the seed file alone
        .filter(|l| {
            !l.starts_with("EnvironmentFile=")
                && !l.starts_with("ReadOnlyPaths=")
                && !l.starts_with("Environment=LOCATE64_DATA_DIR=")
        })
        .map(|l| {
            if l == "ProtectHome=yes" {
                "ProtectHome=read-only".into()
            } else {
                l
            }
        })
        .collect();
    // the root-only seed file reaches the dynamic user as a credential
    let at = expected
        .iter()
        .position(|l| l == "TimeoutStopSec=30")
        .unwrap();
    expected.insert(
        at,
        "LoadCredential=seed.toml:/etc/locate64/seed.toml".into(),
    );
    let env = Env::new();
    let out = env.run(&["install", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(settings(&stdout(&out)), expected);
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
    /// A fake `systemctl` that records its arguments and answers `show`.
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
