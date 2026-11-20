//! Command-line surface.
use crate::output::Format;
use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "locate64", version, about = "Fast file-name search")]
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
    #[command(subcommand)]
    pub command: Command,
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
    /// user timer.
    Schedule(ScheduleArgs),
}

#[derive(Args)]
pub struct ScheduleArgs {
    /// Treat DIR as the user's home (for tests)
    #[arg(long, global = true, hide = true, value_name = "DIR")]
    pub home: Option<PathBuf>,
    #[command(subcommand)]
    pub action: ScheduleAction,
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
    pub daily: Option<crate::schedule_cmd::Schedule>,
    /// Run every N hours, e.g. `6h`
    #[arg(long, value_name = "Nh", value_parser = crate::schedule_cmd::parse_every)]
    pub every: Option<crate::schedule_cmd::Schedule>,
    /// Print what would be created without writing anything
    #[arg(long)]
    pub dry_run: bool,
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
