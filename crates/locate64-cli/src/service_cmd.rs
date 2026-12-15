//! `locate64 service install|remove|status`: registers the Server as a system
//! Service, shaped like `locate64 schedule`: a backend renders, writes,
//! removes and reads back its own definition. Backends: a systemd system unit (Linux) and the
//! Windows Service Control Manager; other platforms report that `service` is not
//! supported.
use crate::cli::{Cli, ServiceAction, ServiceArgs, ServiceBackend, ServiceInstallArgs};
use crate::schedule_cmd::exec_word;
use crate::service_first_run::{ServiceLog, Setup};
use crate::{Failure, emit};
use locate64_server::DEFAULT_BIND;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// What `install` was asked to set up, resolved by `run_install` and shared by
/// every backend.
pub(crate) struct InstallPlan {
    /// The absolute path of the running binary.
    pub(crate) exe: String,
    /// The seed file as the Service sees it (not prefixed by `--root`).
    pub(crate) seed: PathBuf,
    /// The data directory as the Service sees it.
    pub(crate) data_dir: PathBuf,
    /// The starter seed file's text; `None` when a seed file exists and is kept.
    pub(crate) starter_seed: Option<String>,
    /// `--group`: a supplementary group for the Service (Linux only).
    pub(crate) group: Option<String>,
}

/// One thing `install` creates, as `--dry-run` shows it.
pub(crate) struct Rendered {
    /// The line printed above it (a file's path, or what a registration is).
    pub(crate) header: String,
    /// The on-disk file; `None` for a registration that is not a file.
    pub(crate) path: Option<PathBuf>,
    pub(crate) text: String,
    /// Written readable by its owner only.
    pub(crate) private: bool,
}

/// Where a removed Service left its state.
pub(crate) struct Kept {
    pub(crate) seed: PathBuf,
    pub(crate) data_dir: PathBuf,
}

/// What a backend reports about an installed Service.
pub(crate) struct ServiceStatus {
    /// `None` when the service manager could not be asked.
    pub(crate) running: Option<bool>,
    /// Set while the Service is starting or stopping (`running` is then false and
    /// `status` prints this instead of "no").
    pub(crate) transition: Option<&'static str>,
    pub(crate) enabled: Option<bool>,
    /// The binary, seed file and data directory come from the Service's own
    /// definition, not from the service manager.
    pub(crate) binary: Option<String>,
    pub(crate) seed: PathBuf,
    pub(crate) data_dir: PathBuf,
}

/// One backend: systemd (Linux) or the Windows Service Control Manager.
///
/// Contract, as for `Scheduler`: `install` writes exactly the files `render`
/// returns for the same plan (so `--dry-run` shows what `install` creates), then
/// registers and starts the Service (a Service that was already installed is
/// restarted); `remove` deletes exactly the Service definition, keeps the seed
/// file and the data directory, and returns `None` when nothing is installed.
/// Paths a backend writes or reads are on disk (after `--root`); the paths it
/// puts inside the definition are the Service's own.
pub(crate) trait ServiceManager {
    /// The seed file when `--config` is not given.
    fn default_seed_path(&self) -> PathBuf;
    /// The data directory when `--data-dir` is not given.
    fn default_data_dir(&self) -> PathBuf;
    /// Rejects a data directory this backend cannot give the Service.
    fn check_data_dir(&self, _data_dir: &Path) -> Result<(), Failure> {
        Ok(())
    }
    /// Where a path of the Service lives on this machine.
    fn on_disk(&self, service_path: &Path) -> PathBuf;
    /// Whether this process may install and remove the Service.
    fn is_elevated(&self) -> bool;
    /// What to tell a user who is not elevated; `action` is `install` or `remove`.
    fn elevation_hint(&self, action: &str) -> String;
    /// The command that restarts the Service, for the starter seed's comment.
    fn restart_hint(&self) -> String;
    /// Who can read the seed file, for the message when `status` is denied.
    fn seed_reader(&self) -> &'static str;
    /// Extra comment lines for the starter seed file (each ends with a newline).
    fn seed_notes(&self) -> &'static str {
        ""
    }
    /// Whether `--group` means something to this backend.
    fn supports_group(&self) -> bool {
        false
    }
    /// Refuses a binary the Service's account cannot run, or a `group` that
    /// does not exist. `binary` is the path to examine.
    fn check_binary(&self, _binary: &Path, _group: Option<&str>) -> Result<(), Failure> {
        Ok(())
    }
    /// The text of the installed definition, `None` when not installed (or when
    /// the backend does not report changes).
    fn installed_definition(&self) -> Result<Option<String>, Failure> {
        Ok(None)
    }
    /// The text of the definition `install` writes for `plan` (the same text
    /// `render` returns for it), `None` when the backend does not report changes.
    fn definition_text(&self, _plan: &InstallPlan) -> Option<String> {
        None
    }
    /// What `install` would create: the definition, then the starter seed file
    /// when the plan has one.
    fn render(&self, plan: &InstallPlan) -> Vec<Rendered>;
    fn install(&self, plan: &InstallPlan) -> Result<(), Failure>;
    /// The Service's log, for the first-run step, opened before `install` runs
    /// (so a backend can note where the log ends now); `None` while the backend
    /// does not support reading it.
    fn service_log(&self, _plan: &InstallPlan) -> Option<Box<dyn ServiceLog + '_>> {
        None
    }
    fn remove(&self) -> Result<Option<Kept>, Failure>;
    /// `None` when not installed.
    fn status(&self) -> Result<Option<ServiceStatus>, Failure>;
}

pub fn run(cli: &Cli, args: &ServiceArgs) -> Result<u8, Failure> {
    let manager = backend(args)?;
    match &args.action {
        ServiceAction::Install(install) => run_install(cli, args, manager.as_ref(), install)?,
        ServiceAction::Remove => run_remove(args, manager.as_ref())?,
        ServiceAction::Status => run_status(manager.as_ref())?,
    }
    Ok(0)
}

#[cfg(target_os = "linux")]
fn platform_backend() -> Option<ServiceBackend> {
    Some(ServiceBackend::Systemd)
}

#[cfg(windows)]
fn platform_backend() -> Option<ServiceBackend> {
    Some(ServiceBackend::Scm)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn platform_backend() -> Option<ServiceBackend> {
    None
}

fn backend(args: &ServiceArgs) -> Result<Box<dyn ServiceManager>, Failure> {
    let choice = args.backend.or_else(platform_backend);
    match choice {
        Some(ServiceBackend::Systemd) => {
            Ok(Box::new(Systemd::new(args.root.as_deref(), &args.name)))
        }
        #[cfg(windows)]
        Some(ServiceBackend::Scm) => Ok(Box::new(crate::service_windows::Scm::new(
            args.root.as_deref(),
            &args.name,
        ))),
        None => Err(Failure(
            "`service` is not supported on this platform yet".into(),
        )),
    }
}

/// The text of a starter seed file.
fn starter_seed(bind: &str, restart: &str, notes: &str) -> String {
    format!(
        "# locate64 Server settings, read by the Service. Edit, then restart it\n\
         # (`{restart}`). Every setting is described in\n\
         # docs/deployment.md; add Databases as [databases.<name>] tables, or in\n\
         # the web settings once the Admin has signed in.\n\
         {notes}\
         bind = \"{bind}\"\n"
    )
}

/// `bind` as a socket address, so a typo fails here and not at boot.
fn check_bind(bind: &str) -> Result<(), Failure> {
    bind.parse::<std::net::SocketAddr>()
        .map(|_| ())
        .map_err(|_| {
            Failure(format!(
                "--bind `{bind}` is not a socket address like {DEFAULT_BIND}"
            ))
        })
}

/// A path that goes into a Service definition: UTF-8 and without line breaks.
fn definition_text(p: &Path, what: &str) -> Result<String, Failure> {
    let text = p
        .to_str()
        .ok_or_else(|| Failure(format!("{what} is not valid UTF-8: {}", p.display())))?;
    if text.contains(['\n', '\r', '\0']) {
        return Err(Failure(format!(
            "{what} contains a control character: {}",
            p.display()
        )));
    }
    Ok(text.to_string())
}

fn require_elevation(
    args: &ServiceArgs,
    manager: &dyn ServiceManager,
    action: &str,
) -> Result<(), Failure> {
    if args.elevated.unwrap_or_else(|| manager.is_elevated()) {
        Ok(())
    } else {
        Err(Failure(manager.elevation_hint(action)))
    }
}

fn run_install(
    cli: &Cli,
    args: &ServiceArgs,
    manager: &dyn ServiceManager,
    install: &ServiceInstallArgs,
) -> Result<(), Failure> {
    let absolute = |p: &Path| std::path::absolute(p).map_err(Failure::from);
    let seed = match &cli.config {
        Some(p) => absolute(p)?,
        None => manager.default_seed_path(),
    };
    let data_dir = match &cli.data_dir {
        Some(p) => absolute(p)?,
        None => manager.default_data_dir(),
    };
    manager.check_data_dir(&data_dir)?;
    let seed_exists = manager.on_disk(&seed).exists();
    if let Some(bind) = &install.bind {
        if seed_exists {
            return Err(Failure(format!(
                "--bind is refused: the seed file {} already exists and is left as it is; \
                 change the `bind` setting in it instead",
                manager.on_disk(&seed).display()
            )));
        }
        check_bind(bind)?;
    }
    check_group_name(manager, install.group.as_deref())?;
    if install.check_binary.is_some() && args.root.is_none() {
        return Err(Failure(
            "--check-binary is only for tests and needs --root".into(),
        ));
    }
    let exe = std::env::current_exe()?;
    let plan = InstallPlan {
        exe: definition_text(&exe, "the path of this binary")?,
        seed: PathBuf::from(definition_text(&seed, "the seed file path")?),
        data_dir: PathBuf::from(definition_text(&data_dir, "the data directory path")?),
        starter_seed: (!seed_exists).then(|| {
            starter_seed(
                install.bind.as_deref().unwrap_or(DEFAULT_BIND),
                &manager.restart_hint(),
                manager.seed_notes(),
            )
        }),
        group: install.group.clone(),
    };
    if install.dry_run {
        return emit(|o| {
            for item in manager.render(&plan) {
                writeln!(o, "# {}", item.header)?;
                writeln!(o, "{}", item.text)?;
            }
            Ok(())
        });
    }
    require_elevation(args, manager, "install")?;
    manager.check_binary(
        install.check_binary.as_deref().unwrap_or(&exe),
        install.group.as_deref(),
    )?;
    let log = manager.service_log(&plan);
    let before = manager.installed_definition()?;
    let started = std::time::SystemTime::now();
    manager.install(&plan)?;
    let after = manager.definition_text(&plan);
    emit(|o| {
        writeln!(o, "service installed")?;
        if let (Some(before), Some(after)) = (&before, &after) {
            report_changes(o, before, after)?;
        }
        writeln!(o, "seed file: {}", manager.on_disk(&plan.seed).display())?;
        writeln!(
            o,
            "data directory: {}",
            manager.on_disk(&plan.data_dir).display()
        )
    })?;
    match log {
        Some(log) if install.wait_seconds > 0 => print_first_run(
            manager,
            &plan,
            log.as_ref(),
            Duration::from_secs(install.wait_seconds),
            started,
        ),
        _ => Ok(()),
    }
}

/// `--group` must be a plain group name and only for a backend that has groups.
fn check_group_name(manager: &dyn ServiceManager, group: Option<&str>) -> Result<(), Failure> {
    let Some(group) = group else { return Ok(()) };
    if !manager.supports_group() {
        return Err(Failure(
            "--group is only for the systemd Service (Linux)".into(),
        ));
    }
    let plain = !group.is_empty()
        && group
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if !plain {
        return Err(Failure(format!(
            "--group `{group}` is not a group name (letters, digits, `.`, `_` and `-` only)"
        )));
    }
    Ok(())
}

/// Prints what a reinstall changed in the definition: the lines that are gone
/// (`-`) and the lines that are new (`+`), or that nothing changed.
fn report_changes(o: &mut dyn std::io::Write, before: &str, after: &str) -> std::io::Result<()> {
    let changes = changed_lines(before, after);
    if changes.is_empty() {
        return writeln!(o, "Service definition unchanged");
    }
    writeln!(o, "Service definition changed:")?;
    for line in changes {
        writeln!(o, "{line}")?;
    }
    Ok(())
}

/// `-line` for each line of `before` that `after` lacks, then `+line` for each
/// line of `after` that `before` lacks. It compares sets of lines: a moved or
/// duplicated line is not reported.
fn changed_lines(before: &str, after: &str) -> Vec<String> {
    let missing_in = |from: &str, other: &str, sign: char| -> Vec<String> {
        let other: std::collections::HashSet<&str> = other.lines().collect();
        from.lines()
            .filter(|l| !other.contains(l))
            .map(|l| format!("{sign}{l}"))
            .collect()
    };
    let mut out = missing_in(before, after, '-');
    out.extend(missing_in(after, before, '+'));
    out
}

/// After `install` started the Service: wait for its `/healthz`, then print its
/// URL and the setup token, that the Admin is already set up, or the command
/// that shows the log. The URL and the check come from the seed file the
/// Service reads, resolved as `locate64 healthcheck` resolves them.
fn print_first_run(
    manager: &dyn ServiceManager,
    plan: &InstallPlan,
    log: &dyn ServiceLog,
    wait: Duration,
    started: std::time::SystemTime,
) -> Result<(), Failure> {
    let seed_path = manager.on_disk(&plan.seed);
    let seed_text = std::fs::read_to_string(&seed_path).map_err(|e| {
        Failure(format!(
            "cannot read the seed file {}: {e}",
            seed_path.display()
        ))
    })?;
    let url = url_from_seed(&seed_text, &manager.on_disk(&plan.data_dir)).map_err(|e| {
        Failure(format!(
            "the seed file {} has no usable settings ({e}); the Service cannot start",
            seed_path.display()
        ))
    })?;
    let setup = crate::service_first_run::first_run(
        log,
        &crate::healthcheck_cmd::probe,
        &format!("{url}/healthz"),
        wait,
        crate::healthcheck_cmd::TIMEOUT,
        started,
        crate::service_first_run::SETTLE,
    )
    .map_err(Failure)?;
    emit(|o| {
        writeln!(o, "url: {url}")?;
        match setup {
            Setup::Token(token) => writeln!(
                o,
                "setup token: {token}\n\
                 open the URL and use the one-time setup token to choose the Admin password"
            ),
            Setup::AlreadySet => {
                writeln!(o, "the Admin is already set up; no setup token is needed")
            }
            Setup::NotFound => writeln!(
                o,
                "the setup token is not in the log; if the Admin has no password yet, find it with:\n  {}",
                log.show_hint()
            ),
        }
    })
}

fn run_remove(args: &ServiceArgs, manager: &dyn ServiceManager) -> Result<(), Failure> {
    require_elevation(args, manager, "remove")?;
    let Some(kept) = manager.remove()? else {
        return emit(|o| writeln!(o, "service not installed, nothing to remove"));
    };
    emit(|o| {
        writeln!(o, "service removed")?;
        writeln!(o, "kept the seed file: {}", kept.seed.display())?;
        writeln!(o, "kept the data directory: {}", kept.data_dir.display())
    })
}

/// The URL of the Server a seed file describes, as a browser opens it.
fn url_from_seed(seed_text: &str, data_dir: &Path) -> Result<String, String> {
    // the Service's definition sets no environment, so only the seed file counts
    let options = locate64_server::ServerOptions::resolve_from(
        Some((Path::new("seed.toml"), seed_text)),
        &|_| None,
        Some((
            data_dir.to_path_buf(),
            locate64_server::SettingSource::Flag("--data-dir".to_string()),
        )),
    )
    .map_err(|e| e.to_string())?;
    Ok(crate::serve_cmd::server_url(&options))
}

fn run_status(manager: &dyn ServiceManager) -> Result<(), Failure> {
    let Some(status) = manager.status()? else {
        return emit(|o| writeln!(o, "not installed"));
    };
    let seed_path = manager.on_disk(&status.seed);
    let url = match std::fs::read_to_string(&seed_path) {
        Ok(text) => url_from_seed(&text, &manager.on_disk(&status.data_dir))
            .unwrap_or_else(|e| format!("unknown (the seed file has no usable settings: {e})")),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            format!(
                "unknown (the seed file is readable only by {})",
                manager.seed_reader()
            )
        }
        Err(e) => format!("unknown (cannot read the seed file: {e})"),
    };
    let yes_no = |v: Option<bool>| match v {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    emit(|o| {
        writeln!(o, "installed")?;
        writeln!(
            o,
            "running: {}",
            status.transition.unwrap_or_else(|| yes_no(status.running))
        )?;
        writeln!(o, "enabled at boot: {}", yes_no(status.enabled))?;
        writeln!(o, "url: {url}")?;
        writeln!(o, "binary: {}", status.binary.as_deref().unwrap_or("-"))?;
        writeln!(o, "seed file: {}", seed_path.display())?;
        writeln!(
            o,
            "data directory: {}",
            manager.on_disk(&status.data_dir).display()
        )
    })
}

// ---- systemd system unit --------------------------------------------------

const SYSTEM_UNIT_DIR: &str = "/etc/systemd/system";
const DEFAULT_SEED: &str = "/etc/locate64/seed.toml";
const DEFAULT_DATA_DIR: &str = "/var/lib/locate64";
/// systemd keeps `StateDirectory=` below this directory.
const STATE_ROOT: &str = "/var/lib";
/// The name the seed file has inside the unit's credentials directory (`%d`).
const SEED_CREDENTIAL: &str = "seed.toml";

struct Systemd {
    root: Option<PathBuf>,
    name: String,
}

/// `path` below `root` (a path of the Service, always absolute, becomes
/// relative to the root).
pub(crate) fn below(root: Option<&Path>, path: &Path) -> PathBuf {
    let Some(root) = root else {
        return path.to_path_buf();
    };
    let mut out = root.to_path_buf();
    out.extend(
        path.components()
            .filter(|c| !matches!(c, Component::RootDir | Component::Prefix(_))),
    );
    out
}

/// `data_dir` relative to `/var/lib`, the value of `StateDirectory=`; `None`
/// when it is not below `/var/lib` (or is `/var/lib` itself, or uses `..`), or a
/// name has a character systemd would read specially (only `A-Za-z0-9._-` pass).
fn state_directory(data_dir: &Path) -> Option<String> {
    let rest = data_dir.strip_prefix(STATE_ROOT).ok()?;
    if rest.as_os_str().is_empty()
        || rest
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let names: Vec<&str> = rest.iter().map(|c| c.to_str()).collect::<Option<_>>()?;
    let plain = |n: &str| {
        n.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    };
    if !names.iter().all(|n| plain(n)) {
        return None;
    }
    Some(names.join("/"))
}

impl Systemd {
    fn new(root: Option<&Path>, name: &str) -> Systemd {
        Systemd {
            root: root.map(Path::to_path_buf),
            name: name.to_string(),
        }
    }

    fn unit_name(&self) -> String {
        format!("{}.service", self.name)
    }

    fn unit_path(&self) -> PathBuf {
        below(self.root.as_deref(), Path::new(SYSTEM_UNIT_DIR)).join(self.unit_name())
    }

    /// The unit file's text, `None` when not installed.
    fn read_unit(&self) -> Result<Option<String>, Failure> {
        match std::fs::read_to_string(self.unit_path()) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// `systemctl <args>`, found on `PATH`.
    fn systemctl(&self, args: &[&str]) -> Result<std::process::Output, Failure> {
        Command::new("systemctl")
            .args(args)
            .output()
            .map_err(|e| Failure(format!("cannot run systemctl: {e}")))
    }

    fn systemctl_checked(&self, args: &[&str]) -> Result<(), Failure> {
        let out = self.systemctl(args)?;
        if out.status.success() {
            Ok(())
        } else {
            Err(Failure(format!(
                "systemctl {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        }
    }
}

/// The unit file: the hardening of `examples/systemd/locate64-server.service`,
/// except that:
/// - `ExecStart=` is this binary with the seed file and data directory;
/// - the seed file, which only root can read, reaches the dynamic user as a
///   credential (`LoadCredential=`, read as `%d/seed.toml`);
/// - the settings come from the seed file alone (no `EnvironmentFile=`, no
///   `Environment=LOCATE64_DATA_DIR=`);
/// - `StateDirectory=` is the data directory's place below `/var/lib`;
/// - `ProtectHome=read-only` lets a Root under `/home` be read.
/// - `SupplementaryGroups=` is added when `--group` is given.
fn render_unit(plan: &InstallPlan) -> String {
    let exe = exec_word(&plan.exe);
    let data_dir = exec_word(&plan.data_dir.to_string_lossy());
    // `%d` must stay as it is, so it does not go through `exec_word`
    let exec = format!("{exe} serve --config %d/{SEED_CREDENTIAL} --data-dir {data_dir}");
    let credential = plan.seed.to_string_lossy().replace('%', "%%");
    let state = state_directory(&plan.data_dir).unwrap_or_else(|| "locate64".into());
    let state_path = plan.data_dir.display();
    let group = plan
        .group
        .as_ref()
        .map(|g| {
            format!(
                "SupplementaryGroups={g}
"
            )
        })
        .unwrap_or_default();
    format!(
        "\
# locate64 Server, installed by `locate64 service install`: run it again to
# rewrite this file. The Server's settings are in the seed file named below.
#
# The Server runs as a transient user (DynamicUser=), sees the whole file system
# read-only (ProtectSystem=strict) and may write only to its state directory
# {state_path} (StateDirectory=), which holds its SQLite state, the Indexes,
# the thumbnail cache and the self-signed certificate.
[Unit]
Description=locate64 Server
After=network.target
StartLimitIntervalSec=60
StartLimitBurst=5

[Service]
Type=simple
ExecStart={exec}

# The seed file is readable only by root: systemd copies it into the unit's
# credentials directory (%d), where the dynamic user reads it.
LoadCredential={SEED_CREDENTIAL}:{credential}

# Your own TLS certificate: the dynamic user cannot read files of yours, but
# systemd can copy them in. Uncomment, and %d is the unit's credentials
# directory (/run/credentials/locate64-server.service):
#LoadCredential=tls-cert:/etc/ssl/locate64/cert.pem
#LoadCredential=tls-key:/etc/ssl/locate64/key.pem
#Environment=LOCATE64_TLS_CERT=%d/tls-cert LOCATE64_TLS_KEY=%d/tls-key

# Stop: on SIGTERM the Server lets requests and Updates finish for
# shutdown_grace_seconds (default 10) and exits. systemd kills it after
# TimeoutStopSec=, so keep the grace below this ceiling. The Server also gives
# cloudflared its SIGTERM within that grace; KillMode=control-group (systemd's
# default, stated here so it stays) then kills whatever is left in the unit's
# cgroup, so no cloudflared outlives a stopped or killed Server.
TimeoutStopSec=30
KillMode=control-group
Restart=on-failure
RestartSec=5

# A new user for every start; state lives in StateDirectory=.
DynamicUser=yes
StateDirectory={state}
StateDirectoryMode=0700
UMask=0077
{group}
# The file system is read-only for the Server; home directories are visible so
# a Root under /home works when its file permissions allow. A dynamic user can
# read only what \"other\" may read (and what the --group group may, when given).
ProtectSystem=strict
ProtectHome=read-only

NoNewPrivileges=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
ProtectHostname=yes
ProtectProc=invisible
ProcSubset=pid
# AF_INET and AF_INET6 cover the Server's own sockets and the outbound TCP and
# UDP (QUIC) of cloudflared, which the Server starts for the Tunnel.
# AF_NETLINK lets cloudflared's Go runtime list the network interfaces; with no
# capabilities it cannot change them.
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK
RestrictNamespaces=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
LockPersonality=yes
SystemCallArchitectures=native
# No capabilities. To listen on a port below 1024 instead of using a proxy,
# replace both lines with CAP_NET_BIND_SERVICE:
CapabilityBoundingSet=
AmbientCapabilities=
#CapabilityBoundingSet=CAP_NET_BIND_SERVICE
#AmbientCapabilities=CAP_NET_BIND_SERVICE

[Install]
WantedBy=multi-user.target
"
    )
}

/// The words of an `ExecStart=` value, undoing `exec_word`.
fn split_exec_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                started = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => word.extend(chars.next()),
                        q => word.push(q),
                    }
                }
            }
            c if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                started = true;
                word.push(c);
            }
        }
    }
    if started {
        words.push(word);
    }
    words
        .into_iter()
        .map(|w| w.replace("%%", "%").replace("$$", "$"))
        .collect()
}

/// What a unit file written by `render_unit` says about the Service.
#[derive(Debug, PartialEq)]
struct UnitFacts {
    binary: Option<String>,
    seed: Option<PathBuf>,
    data_dir: Option<PathBuf>,
}

fn parse_unit(unit: &str) -> UnitFacts {
    let words = unit
        .lines()
        .find_map(|l| l.strip_prefix("ExecStart="))
        .map(split_exec_words)
        .unwrap_or_default();
    let data_dir = words
        .iter()
        .position(|w| w == "--data-dir")
        .and_then(|i| words.get(i + 1))
        .map(PathBuf::from);
    // `--config` names the credential; the seed file is the credential's source
    let credential_prefix = format!("LoadCredential={SEED_CREDENTIAL}:");
    let seed = unit
        .lines()
        .find_map(|l| l.strip_prefix(credential_prefix.as_str()))
        .map(|p| PathBuf::from(p.replace("%%", "%")));
    UnitFacts {
        binary: words.first().cloned(),
        seed,
        data_dir,
    }
}

/// The properties `status` and `remove` read from `systemctl show`.
#[derive(Debug, PartialEq, Default)]
struct Shown {
    running: Option<bool>,
    enabled: Option<bool>,
    /// `loaded`, or `not-found` when systemd has no such unit.
    load_state: Option<String>,
}

fn parse_show(text: &str) -> Shown {
    let mut shown = Shown::default();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("ActiveState=") {
            shown.running = Some(v.trim() == "active");
        } else if let Some(v) = line.strip_prefix("UnitFileState=") {
            shown.enabled = Some(matches!(v.trim(), "enabled" | "enabled-runtime"));
        } else if let Some(v) = line.strip_prefix("LoadState=") {
            shown.load_state = Some(v.trim().to_string());
        }
    }
    shown
}

/// Writes a file only the owner may read.
fn write_private(path: &Path, text: &str) -> Result<(), Failure> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())?;
    Ok(())
}

/// The Service's journal, read with `journalctl` found on `PATH`.
struct Journal {
    unit: String,
}

impl Journal {
    fn run(&self, extra: &[&str]) -> Result<String, String> {
        let out = Command::new("journalctl")
            .args(["-u", &self.unit, "--no-pager", "-o", "cat"])
            .args(extra)
            .output()
            .map_err(|e| format!("cannot run journalctl: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

impl ServiceLog for Journal {
    fn since(&self, started: std::time::SystemTime) -> Result<String, String> {
        let secs = started
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.run(&["--since", &format!("@{secs}")])
    }

    fn tail(&self, lines: usize) -> Result<String, String> {
        self.run(&["-n", &lines.to_string()])
    }

    fn show_hint(&self) -> String {
        format!("journalctl -u {}", self.unit)
    }
}

impl ServiceManager for Systemd {
    fn default_seed_path(&self) -> PathBuf {
        PathBuf::from(DEFAULT_SEED)
    }

    fn default_data_dir(&self) -> PathBuf {
        PathBuf::from(DEFAULT_DATA_DIR)
    }

    fn check_data_dir(&self, data_dir: &Path) -> Result<(), Failure> {
        match state_directory(data_dir) {
            Some(_) => Ok(()),
            None => Err(Failure(format!(
                "the systemd Service keeps its data under {STATE_ROOT} (systemd owns that \
                 directory for the Service's dynamic user), so --data-dir {} is refused; \
                 use a directory below {STATE_ROOT} whose names have only letters, digits, `.`, `_` and `-`, e.g. {DEFAULT_DATA_DIR}",
                data_dir.display()
            ))),
        }
    }

    fn on_disk(&self, service_path: &Path) -> PathBuf {
        below(self.root.as_deref(), service_path)
    }

    #[cfg(unix)]
    fn is_elevated(&self) -> bool {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() == 0 }
    }

    #[cfg(not(unix))]
    fn is_elevated(&self) -> bool {
        false
    }

    fn elevation_hint(&self, action: &str) -> String {
        format!("the Service can only be changed by root: run `sudo locate64 service {action}`")
    }

    fn restart_hint(&self) -> String {
        format!("systemctl restart {}", self.unit_name())
    }

    fn seed_reader(&self) -> &'static str {
        "root"
    }

    fn supports_group(&self) -> bool {
        true
    }

    fn check_binary(&self, binary: &Path, group: Option<&str>) -> Result<(), Failure> {
        crate::service_binary_access::check(binary, group)
    }

    fn installed_definition(&self) -> Result<Option<String>, Failure> {
        self.read_unit()
    }

    fn definition_text(&self, plan: &InstallPlan) -> Option<String> {
        Some(render_unit(plan))
    }

    fn render(&self, plan: &InstallPlan) -> Vec<Rendered> {
        let file = |path: PathBuf, text: String, private: bool| Rendered {
            header: path.display().to_string(),
            path: Some(path),
            text,
            private,
        };
        let mut items = vec![file(self.unit_path(), render_unit(plan), false)];
        if let Some(seed) = &plan.starter_seed {
            items.push(file(self.on_disk(&plan.seed), seed.clone(), true));
        }
        items
    }

    fn install(&self, plan: &InstallPlan) -> Result<(), Failure> {
        let installed = self.unit_path().exists();
        let unit_name = self.unit_name();
        for item in self.render(plan) {
            let Some(path) = item.path else { continue };
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            if item.private {
                write_private(&path, &item.text)?;
            } else {
                std::fs::write(&path, item.text)?;
            }
        }
        self.systemctl_checked(&["daemon-reload"])?;
        self.systemctl_checked(&["enable", "--now", &unit_name])?;
        if installed {
            // `enable --now` leaves a running Service as it is
            self.systemctl_checked(&["restart", &unit_name])?;
        }
        Ok(())
    }

    fn service_log(&self, _plan: &InstallPlan) -> Option<Box<dyn ServiceLog + '_>> {
        Some(Box::new(Journal {
            unit: self.unit_name(),
        }))
    }

    fn remove(&self) -> Result<Option<Kept>, Failure> {
        let Some(unit) = self.read_unit()? else {
            return Ok(None);
        };
        let facts = parse_unit(&unit);
        let unit_name = self.unit_name();
        let out = self.systemctl(&["disable", "--now", &unit_name])?;
        if !out.status.success() {
            // fine when systemd does not know the unit (never loaded); anything
            // else may leave the Service running without its unit file
            let not_loaded = self
                .systemctl(&["show", &unit_name, "--property=LoadState"])
                .map(|o| parse_show(&String::from_utf8_lossy(&o.stdout)))
                .is_ok_and(|s| s.load_state.as_deref() == Some("not-found"));
            if !not_loaded {
                return Err(Failure(format!(
                    "systemctl disable --now {unit_name} failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
        }
        match std::fs::remove_file(self.unit_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        self.systemctl_checked(&["daemon-reload"])?;
        Ok(Some(Kept {
            seed: self.on_disk(&facts.seed.unwrap_or_else(|| self.default_seed_path())),
            data_dir: self.on_disk(&facts.data_dir.unwrap_or_else(|| self.default_data_dir())),
        }))
    }

    fn status(&self) -> Result<Option<ServiceStatus>, Failure> {
        let Some(unit) = self.read_unit()? else {
            return Ok(None);
        };
        let facts = parse_unit(&unit);
        // without a usable systemctl the live fields stay unknown
        let shown = self
            .systemctl(&[
                "show",
                &self.unit_name(),
                "--property=ActiveState,UnitFileState",
            ])
            .map(|o| parse_show(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default();
        Ok(Some(ServiceStatus {
            running: shown.running,
            transition: None,
            enabled: shown.enabled,
            binary: facts.binary,
            seed: facts.seed.unwrap_or_else(|| self.default_seed_path()),
            data_dir: facts.data_dir.unwrap_or_else(|| self.default_data_dir()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_lines_lists_removed_then_added_lines_and_nothing_when_equal() {
        let before = "a=1\nkeep\nb=2\n";
        let after = "a=1\nkeep\nb=3\nc=4\n";
        assert_eq!(changed_lines(before, after), ["-b=2", "+b=3", "+c=4"]);
        assert!(changed_lines(before, before).is_empty());
    }
    #[test]
    fn exec_start_quotes_a_path_with_a_space_and_the_unit_is_read_back() {
        let plan = InstallPlan {
            exe: "/opt/my apps/locate64".into(),
            seed: "/etc/locate64/seed.toml".into(),
            data_dir: "/var/lib/locate64".into(),
            starter_seed: None,
            group: None,
        };
        assert_eq!(
            parse_unit(&render_unit(&plan)),
            UnitFacts {
                binary: Some("/opt/my apps/locate64".into()),
                seed: Some("/etc/locate64/seed.toml".into()),
                data_dir: Some("/var/lib/locate64".into()),
            }
        );
    }

    #[test]
    fn exec_words_undo_quoting_and_percent_and_dollar_escapes() {
        assert_eq!(
            split_exec_words(r#"/a/b serve "x y" "q\"r" 100%% $$HOME %d/seed.toml"#),
            [
                "/a/b",
                "serve",
                "x y",
                "q\"r",
                "100%",
                "$HOME",
                "%d/seed.toml"
            ]
        );
    }

    #[test]
    fn show_output_tells_running_enabled_and_loaded() {
        assert_eq!(
            parse_show("ActiveState=active\nUnitFileState=enabled\n"),
            Shown {
                running: Some(true),
                enabled: Some(true),
                load_state: None
            }
        );
        assert_eq!(
            parse_show("ActiveState=inactive\nUnitFileState=disabled\nLoadState=not-found\n"),
            Shown {
                running: Some(false),
                enabled: Some(false),
                load_state: Some("not-found".into())
            }
        );
        assert_eq!(parse_show(""), Shown::default());
    }

    #[test]
    fn a_bind_that_is_not_a_socket_address_is_refused() {
        assert!(check_bind("localhost").is_err());
        assert!(check_bind("127.0.0.1:26464").is_ok());
    }

    #[test]
    fn state_directory_is_the_data_dir_below_var_lib() {
        let state = |p: &str| state_directory(Path::new(p));
        assert_eq!(state("/var/lib/locate64").as_deref(), Some("locate64"));
        assert_eq!(state("/var/lib/a/b").as_deref(), Some("a/b"));
        assert_eq!(state("/var/lib"), None);
        assert_eq!(state("/srv/locate64"), None);
        assert_eq!(state("/var/lib/../etc"), None);
        // systemd splits on whitespace, expands `%` and reads `:` as a symlink pair
        assert_eq!(state("/var/lib/a b"), None);
        assert_eq!(state("/var/lib/a%b"), None);
        assert_eq!(state("/var/lib/a:b"), None);
        assert_eq!(state("/var/lib/a-b_c.d/e").as_deref(), Some("a-b_c.d/e"));
    }

    #[test]
    fn install_waits_30_seconds_for_the_healthcheck_by_default() {
        use clap::Parser;
        let cli = Cli::try_parse_from(["locate64", "service", "install"]).unwrap();
        let crate::cli::Command::Service(ServiceArgs {
            action: ServiceAction::Install(install),
            ..
        }) = cli.command
        else {
            panic!("not a service install");
        };
        assert_eq!(install.wait_seconds, 30);
    }
}
