//! Command-line surface.
use crate::output::Format;
use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use locate64_core::Fingerprint;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "locate64", version = env!("LOCATE64_LONG_VERSION"), about = "Fast file-name search")]
pub struct Cli {
    /// Config file (default: <config dir>/locate64/config.toml); for `serve`,
    /// the optional seed file, with no default
    #[arg(long, global = true, value_name = "FILE")]
    pub config: Option<PathBuf>,
    /// Directory holding the Index files (default: <data dir>/locate64); for
    /// `serve`, the directory holding the Server's state and Indexes
    /// (default: <data dir>/locate64/server)
    #[arg(long, global = true, value_name = "DIR")]
    pub data_dir: Option<PathBuf>,
    /// Show debug events (twice: trace, with the dependencies' own)
    #[arg(short = 'v', long, global = true, action = clap::ArgAction::Count, conflicts_with = "quiet")]
    pub verbose: u8,
    /// Show only warnings and errors
    #[arg(short = 'q', long, global = true)]
    pub quiet: bool,
    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    pub fn verbosity(&self) -> crate::logging::Verbosity {
        crate::logging::Verbosity {
            verbose: self.verbose,
            quiet: self.quiet,
        }
    }
}

#[derive(Subcommand)]
pub enum Command {
    /// Rescan Databases and write new Index versions
    Update(UpdateArgs),
    /// Search the Databases with a Query
    #[command(
        after_help = "A Query that starts with `-` goes after `--`, e.g. `locate64 search -- -tmp`."
    )]
    Search(SearchArgs),
    /// Print the paths the last Update of a Database could not read
    ///
    /// One `path: message` line each; nothing if that Update had no errors.
    Errors(ErrorsArgs),
    /// Run a Server hosting Databases over HTTP
    ///
    /// `--config` names an optional seed file (TOML); every setting can also
    /// come from a `LOCATE64_*` environment variable, which wins over the
    /// file. `--data-dir` wins over both. Without any of them the Server keeps
    /// its state in `<data dir>/locate64/server`, apart from the Index files
    /// of `locate64 update`.
    Serve(ServeArgs),
    /// Exit 0 if a running Server answers `/healthz`, 1 if not
    ///
    /// Without `--url` the address, scheme (TLS setting) and base path come
    /// from the same `LOCATE64_*` variables as `serve`. A self-signed
    /// certificate is accepted.
    Healthcheck(HealthcheckArgs),
    /// Install, remove or show the OS timer that runs `locate64 update`
    ///
    /// The timer runs as your user, at low CPU and I/O priority, and writes
    /// its output to `update.log` in the data directory. Linux uses a systemd
    /// user timer, macOS a launchd agent and FreeBSD a crontab line.
    Schedule(ScheduleArgs),
    /// Install, remove or show the Server as a system Service
    ///
    /// Linux: a hardened systemd system unit; Windows: a Windows service run as
    /// `NT SERVICE\locate64-server`. Installing and removing need root or Administrator rights.
    /// `--config` names the seed file (default /etc/locate64/seed.toml, or
    /// %ProgramData%\locate64\seed.toml on Windows) and `--data-dir` the data
    /// directory (default /var/lib/locate64, or %ProgramData%\locate64).
    Service(ServiceArgs),
    /// Sign in to a Server and search it from the command line
    ///
    /// Exit codes of `remote search` are those of `search` (0 Hits, 1 none,
    /// 2 error), plus 3 when you must sign in again.
    Remote(RemoteArgs),
}

#[derive(Args)]
pub struct ErrorsArgs {
    #[arg(value_name = "DATABASE")]
    pub database: String,
}

#[derive(Args)]
pub struct RemoteArgs {
    #[command(subcommand)]
    pub action: RemoteAction,
}

#[derive(Subcommand)]
pub enum RemoteAction {
    /// Sign in to a Server and store an API token for it
    ///
    /// Asks for the username and password (the password is not shown), signs
    /// in, creates an API token and keeps it in a `0600` file next to the
    /// config; the config records the Server, the User and the token's id.
    /// A Server with a self-signed certificate is pinned by the certificate's
    /// SHA-256 fingerprint on first use, after you confirm it; later commands
    /// refuse a certificate that changed.
    Login(LoginArgs),
    /// Search a Server with a Query (flags and output as in `search`)
    #[command(
        after_help = "A Query that starts with `-` goes after `--`, e.g. `locate64 remote search -- -tmp`."
    )]
    Search(RemoteSearchArgs),
    /// List the stored Servers (no network request)
    ///
    /// Prints one row per Server in the config's `[servers]` table: the
    /// Server `remote search` uses without `--server` is marked `*`, then its
    /// URL, the User (`-` for a Guest), whether you are signed in, whether its
    /// certificate is pinned and the Databases marked for syncing.
    List,
    /// Keep Synced indexes of a Server's Databases, searchable offline
    ///
    /// Fetches only the Chunks of the Index that are not in the local Chunk
    /// store and prints, per Database, how many Chunks and bytes it fetched
    /// and reused. Without names it syncs every Database marked in the
    /// config under `[servers."<url>".synced.<database>]` (keys
    /// `folded_names`, default true, and `automatic`, default false). `search`
    /// includes the Synced indexes as Sources, also when the Server is
    /// unreachable. Exits 0 when every Database synced, 2 when any failed and
    /// 3 when you must sign in again.
    Sync(SyncArgs),
}

#[derive(Args)]
pub struct SyncArgs {
    /// The Databases to sync or forget (default: all marked in the config)
    #[arg(value_name = "DATABASE")]
    pub databases: Vec<String>,
    /// The Server's URL (default: the only Server signed in to)
    #[arg(long, value_name = "URL")]
    pub server: Option<String>,
    /// Delete the Synced indexes of the named Databases, the Chunks nothing
    /// else uses and their marks in the config, instead of syncing
    #[arg(long, requires = "databases")]
    pub forget: bool,
}

#[derive(Args)]
pub struct LoginArgs {
    /// The Server's URL, e.g. `https://nas.example:8443` or `http://host:26464/locate64`
    #[arg(value_name = "URL")]
    pub url: String,
    /// The username (default: ask)
    #[arg(long, value_name = "NAME", conflicts_with = "guest")]
    pub username: Option<String>,
    /// Read the password from the first line of standard input instead of
    /// asking for it, for scripts (it is never taken from an argument)
    #[arg(long, requires = "username", conflicts_with = "guest")]
    pub password_stdin: bool,
    /// Use the Server as the Guest, without an account: records it with no
    /// token, if it has guest access on. `remote search` then searches what
    /// the Guest may see
    #[arg(long)]
    pub guest: bool,
    /// Pin the Server's self-signed certificate if its SHA-256 fingerprint is
    /// this one, instead of asking
    #[arg(long = "fingerprint", alias = "accept-fingerprint", value_name = "HEX", value_parser = Fingerprint::parse)]
    pub fingerprint: Option<Fingerprint>,
}

#[derive(Args)]
pub struct RemoteSearchArgs {
    /// The Server's URL. Default: the only stored Server; with several, the
    /// only one signed in to as a User. A Server that is not stored is
    /// searched as the Guest
    #[arg(long, visible_alias = "url", value_name = "URL")]
    pub server: Option<String>,
    #[command(flatten)]
    pub search: SearchArgs,
}

#[derive(Args)]
pub struct ScheduleArgs {
    /// Treat DIR as the user's home (for tests)
    #[arg(long, global = true, hide = true, value_name = "DIR")]
    pub home: Option<PathBuf>,
    /// Use this backend instead of the platform's (for tests)
    #[arg(long, global = true, hide = true, value_enum)]
    pub backend: Option<ScheduleBackend>,
    /// Use this date (YYYY-MM-DD) as today in a rendered task (for tests)
    #[arg(long, global = true, hide = true, value_name = "DATE")]
    pub today: Option<jiff::civil::Date>,
    #[command(subcommand)]
    pub action: ScheduleAction,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum ScheduleBackend {
    Systemd,
    Launchd,
    Cron,
    Windows,
}

#[derive(Subcommand)]
pub enum ScheduleAction {
    /// Create or replace the schedule
    Install(ScheduleInstallArgs),
    /// Delete everything `install` created
    Remove,
    /// Show whether the timer is installed, its schedule, last run and last result
    Status,
}

#[derive(Args)]
#[command(group(ArgGroup::new("when").required(true).args(["daily", "every"])))]
pub struct ScheduleInstallArgs {
    /// Run every day at this local time, e.g. `03:00`
    #[arg(long, value_name = "HH:MM", value_parser = crate::schedule_cmd::parse_daily)]
    pub daily: Option<crate::schedule_cmd::ScheduleSetting>,
    /// Run every N hours, e.g. `6h`
    #[arg(long, value_name = "Nh", value_parser = crate::schedule_cmd::parse_every)]
    pub every: Option<crate::schedule_cmd::ScheduleSetting>,
    /// Print what would be created without writing anything
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct ServiceArgs {
    /// Treat DIR as the file system root of every path written or read (for tests)
    #[arg(long, global = true, hide = true, value_name = "DIR")]
    pub root: Option<PathBuf>,
    /// The unit name (without `.service`) or the Windows service name (for tests)
    #[arg(long, global = true, hide = true, default_value = "locate64-server")]
    pub name: String,
    /// Use this backend instead of the platform's (for tests)
    #[arg(long, global = true, hide = true, value_enum)]
    pub backend: Option<ServiceBackend>,
    /// Answer "is this process root (Linux) or an Administrator (Windows)" with this value (for tests)
    #[arg(long, global = true, hide = true, value_name = "BOOL")]
    pub elevated: Option<bool>,
    #[command(subcommand)]
    pub action: ServiceAction,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ServiceBackend {
    Systemd,
    #[cfg(windows)]
    Scm,
}

#[derive(Subcommand)]
pub enum ServiceAction {
    /// Create or replace the Service, start it and enable it at boot
    Install(ServiceInstallArgs),
    /// Stop and delete the Service; keeps the data directory and the seed file
    Remove,
    /// Show whether the Service is installed, running and enabled at boot
    Status,
}

#[derive(Args)]
pub struct ServiceInstallArgs {
    /// The `bind` of the starter seed file (default 127.0.0.1:26464); refused
    /// when the seed file already exists
    #[arg(long, value_name = "ADDR")]
    pub bind: Option<String>,
    /// Linux: a supplementary group for the Service (`SupplementaryGroups=`),
    /// so it can read private trees that group can read
    #[arg(long, value_name = "NAME")]
    pub group: Option<String>,
    /// Check this path for the Service's access instead of this binary's (for tests)
    #[arg(long, hide = true, value_name = "PATH")]
    pub check_binary: Option<PathBuf>,
    /// Print what would be created without writing anything
    #[arg(long)]
    pub dry_run: bool,
    /// How long to wait for the Service to answer its healthcheck; 0 skips the
    /// first-run step (for tests)
    #[arg(long, hide = true, value_name = "SECS", default_value_t = 30)]
    pub wait_seconds: u64,
}
#[derive(Args)]
pub struct HealthcheckArgs {
    /// Full URL of `/healthz` (default: derived from the Server's settings)
    #[arg(long, value_name = "URL")]
    pub url: Option<String>,
}

#[derive(Args)]
pub struct ServeArgs {
    /// Serve plain HTTP, for a LAN or a proxy that terminates TLS (same as
    /// `LOCATE64_TLS=off`)
    #[arg(long)]
    pub insecure_http: bool,
    /// Run under the Windows Service Control Manager (what `service install`
    /// registers)
    #[arg(long, hide = true)]
    pub windows_service: bool,
}

#[derive(Args)]
pub struct UpdateArgs {
    /// Databases to update (default: all)
    pub databases: Vec<String>,
    /// Wait for a running Update of the same Database instead of failing
    #[arg(long)]
    pub wait: bool,
    /// Append one result line per run to this file
    #[arg(long, value_name = "FILE")]
    pub log: Option<PathBuf>,
    /// Stop the running Update of each named Database (whoever started it)
    /// instead of starting one; waits up to 10 s for it to end
    #[arg(long, requires = "databases", conflicts_with_all = ["wait", "log", "trigger"])]
    pub stop: bool,
    /// Who started this Update: `hand`, `timer` or `gui`. Without it,
    /// `--log` means `timer` (units installed by older versions), else `hand`
    #[arg(long, value_enum, hide = true)]
    pub trigger: Option<TriggerArg>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum TriggerArg {
    Hand,
    Timer,
    Gui,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum SortArg {
    Name,
    Path,
    Size,
    Modified,
    Created,
}

#[derive(Args)]
#[command(group(ArgGroup::new("format").args(["nul", "columns", "json", "ndjson"])))]
pub struct SearchArgs {
    /// Query text (see the query language); convenience flags are ANDed to it
    #[arg(value_name = "QUERY")]
    pub query: Option<String>,
    /// Only these extensions (repeatable or comma-separated)
    #[arg(long, value_name = "EXT")]
    pub ext: Vec<String>,
    /// Only files, dirs or links
    #[arg(long = "type", value_name = "file|dir|link")]
    pub kind: Option<String>,
    /// Size filter, e.g. `>1G` or `1M..10M` (repeatable)
    #[arg(long, value_name = "SIZE")]
    pub size: Vec<String>,
    /// Modified-time filter, e.g. `>2024-01-01` or `<7d` (repeatable)
    #[arg(long, value_name = "WHEN")]
    pub modified: Vec<String>,
    /// Only these Databases (repeatable)
    #[arg(long, value_name = "NAME")]
    pub db: Vec<String>,
    /// Compare case-sensitively
    #[arg(short = 'i', long = "case")]
    pub case: bool,
    /// Sort by a column instead of Ranked order
    #[arg(long, value_enum)]
    pub sort: Option<SortArg>,
    /// Reverse the sort direction (e.g. largest or newest first)
    #[arg(long, requires = "sort")]
    pub reverse: bool,
    /// Stop after this many Hits
    #[arg(short = 'n', long, value_name = "N")]
    pub limit: Option<usize>,
    /// Print only the number of Hits
    #[arg(
        long,
        conflicts_with_all = ["limit", "sort", "reverse", "nul", "columns", "json", "ndjson"]
    )]
    pub count: bool,
    /// Separate paths with NUL instead of newline
    #[arg(short = '0', long = "null")]
    pub nul: bool,
    /// Print size, modified time and path
    #[arg(long)]
    pub columns: bool,
    /// Print one JSON array with every Hit field (`path` is the Published path)
    #[arg(long)]
    pub json: bool,
    /// Print one JSON object per line with every Hit field (`path` is the Published path)
    #[arg(long)]
    pub ndjson: bool,
}

impl SearchArgs {
    /// The chosen output format; the `format` group allows at most one flag.
    pub fn format(&self) -> Format {
        match (self.nul, self.columns, self.json, self.ndjson) {
            (true, ..) => Format::Nul,
            (_, true, ..) => Format::Columns,
            (_, _, true, _) => Format::Json,
            (_, _, _, true) => Format::Ndjson,
            _ => Format::Plain,
        }
    }
}
