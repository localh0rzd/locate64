//! The locate64 Server: hosts Databases over the `/api/v1` JSON API.

mod access;
mod admin_credentials;
mod api;
mod audit;
mod auth;
mod browse_api;
mod cf_access;
mod clock;
mod cloudflared;
mod content;
mod databases_api;
mod definitions;
mod error;
mod events;
mod export_retention;
mod exports;
mod guest_limits;
mod jwt;
mod keys;
mod oidc;
mod outbound;
mod ratelimit;
mod results;
mod saved_searches;
mod schedule;
mod seed;
mod serve;
mod store;
mod stream;
mod subprocess;
mod summary;
mod svg;
pub mod svg_render;
mod task;
#[cfg(test)]
mod test_log;
mod thumbnails;
mod tls;
mod trust;
mod tunnel;
mod updates;
mod video;
mod web_app;
mod web_links_api;
pub use web_app::WebApp;

pub use access::{Effect, Permission};
pub use audit::{Actor, ActorKind, AuditRecord, AuditSink, Outcome};
pub use cf_access::CloudflareAccessSettings;
pub use clock::{Clock, ManualClock, SystemClock};
pub use cloudflared::{CloudflaredSettings, TunnelState};
pub use events::EventSettings;
pub use exports::ExportHook;
pub use oidc::OidcSettings;
pub use seed::DEFAULT_BIND;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub use stream::SearchHook;
pub use trust::{HeaderAuth, TrustedProxies, TrustedProxy};
pub use tunnel::{DEFAULT_TUNNEL_BIND, TunnelSettings};

/// What precedes the one-time Admin setup token on its log line.
pub const SETUP_TOKEN_PREFIX: &str = "Admin setup token (one-time): ";
/// Logged at start when the Admin already has a password, so that a reader of
/// the log (`locate64 service install`) knows no setup token is coming.
pub const ADMIN_ALREADY_SET: &str = "Admin password is already set; no setup step needed";

/// How to start a Server.
pub struct ServerOptions {
    /// Holds the SQLite state and the Databases' Index files.
    pub data_dir: PathBuf,
    pub bind: SocketAddr,
    pub seed: Seed,
    /// The seed's Admin password came from an environment variable rather
    /// than the seed file (reported as `managed_by: env`).
    pub admin_password_from_env: bool,
    /// Where audit records (sign-ins, User and Access-rule changes, tokens,
    /// Updates) go; `None` writes one JSON line per record to stderr.
    pub audit: Option<AuditSink>,
    pub search: SearchSettings,
    pub content: ContentSettings,
    pub updates: UpdateSettings,
    pub events: EventSettings,
    /// Forward-auth through a trusted header; off unless a header is named.
    pub header_auth: HeaderAuth,
    /// Peers trusted to send the header and `X-Forwarded-For`; empty
    /// trusts nobody.
    pub trusted_proxies: TrustedProxies,
    /// OIDC sign-in; off unless set.
    pub oidc: Option<OidcSettings>,
    /// The Server's name in `GET /api/v1/server-info`; `None` answers with
    /// the host the request came in on.
    pub server_name: Option<String>,
    pub tls: Tls,
    /// The Tunnel (ADR 0018): with a token, a second plain-HTTP listener.
    pub tunnel: TunnelSettings,
    /// The `cloudflared` program the Tunnel runs.
    pub cloudflared: CloudflaredSettings,
    /// Cloudflare Access in front of the tunnel port, and a way to sign in
    /// through it; off unless set. Needs the Tunnel.
    pub cloudflare_access: Option<CloudflareAccessSettings>,
    /// Every route, `/healthz` included, lives under this prefix (`/locate64`);
    /// empty serves at the root.
    pub base_path: BasePath,
    /// The web app served under the base path; `None` serves the API only
    /// (`/` then answers a plain-text hint). `ServerOptions::new` leaves it
    /// unset, so tests run the same with or without a built bundle; the
    /// options a deployment resolves use [`WebApp::embedded`].
    pub web_app: Option<WebApp>,
    /// How long a shutdown lets requests and Updates finish before it drops
    /// the requests still open.
    pub shutdown_grace: std::time::Duration,
    /// The log level or `tracing` filter directive of `LOCATE64_LOG` or the
    /// seed file's `log_level` (the variable wins); `None` leaves the default
    /// to the caller. The Server only emits events: the program that runs it
    /// installs the subscriber and applies this.
    pub log_level: Option<String>,
    /// Where the settings the startup summary names came from.
    pub sources: SettingSources,
}

/// Where a setting's value came from (ADR-0015): the startup summary names it
/// next to the value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SettingSource {
    /// The built-in default.
    #[default]
    Default,
    SeedFile,
    /// The named `LOCATE64_...` variable.
    Env(String),
    /// The named flag, such as `--data-dir`.
    Flag(String),
}

impl SettingSource {
    /// ` (default)` or ` (from <where>)`, to follow a value.
    pub fn suffix(&self) -> String {
        match self {
            SettingSource::Default => " (default)".to_string(),
            SettingSource::SeedFile => " (from seed file)".to_string(),
            SettingSource::Env(name) | SettingSource::Flag(name) => format!(" (from {name})"),
        }
    }
}

/// The sources of the settings the startup summary reports; all default for
/// options built in code.
#[derive(Clone, Debug, Default)]
pub struct SettingSources {
    /// The seed file read, if any (the program that resolved the options
    /// knows it; the text alone does not say).
    pub seed_file: Option<PathBuf>,
    pub data_dir: SettingSource,
    pub bind: SettingSource,
    pub base_path: SettingSource,
    /// The `tls` setting (`off`).
    pub tls: SettingSource,
    pub tls_cert: SettingSource,
    pub tls_key: SettingSource,
    pub tunnel_token: SettingSource,
    pub tunnel_bind: SettingSource,
    /// How each setting was resolved, layer by layer, for the debug level
    /// (one line each when displayed). Secrets show as `set` or `unset`.
    pub layers: Vec<SettingLayers>,
}

impl SettingSources {
    /// Adds a flag's layer to the line of `key`: it came after the others
    /// and gave `result`. `flag` is the flag with its value, if it has one.
    pub fn add_flag_layer(&mut self, key: &str, flag: &str, result: &str) {
        if let Some(setting) = self.layers.iter_mut().find(|l| l.key == key) {
            setting.layers.push(SettingLayer::flag(flag));
            setting.value = result.to_string();
        }
    }
}

/// One layer of a setting: where a value could come from and what it held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingLayer {
    /// `default`, `seed file`, a variable's name or a flag.
    pub source: String,
    /// What the source held (`unset` when nothing); `None` for a flag, which
    /// is named with its value in `source`.
    pub held: Option<String>,
}

impl SettingLayer {
    fn given(source: &str, held: impl Into<String>) -> Self {
        SettingLayer {
            source: source.to_string(),
            held: Some(held.into()),
        }
    }

    fn flag(flag: &str) -> Self {
        SettingLayer {
            source: flag.to_string(),
            held: None,
        }
    }
}

/// How one setting was resolved: what each layer gave, in order, and the
/// value in force. Displays as the debug line of the startup summary,
/// `key: default 1, seed file unset, VAR unset → 1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingLayers {
    pub key: String,
    pub layers: Vec<SettingLayer>,
    /// The value in force, as the Server uses it.
    pub value: String,
}

impl std::fmt::Display for SettingLayers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: ", self.key)?;
        for (i, layer) in self.layers.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            match &layer.held {
                Some(held) => write!(f, "{} {held}", layer.source)?,
                None => f.write_str(&layer.source)?,
            }
        }
        write!(f, " → {}", self.value)
    }
}

/// A validated base path: empty (the root) or `/a/b`, with a leading slash,
/// no trailing one, and segments of unreserved URL characters only, so that
/// they cannot be mistaken for route syntax.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BasePath(String);

impl BasePath {
    /// `locate64/`, `/locate64` and `/locate64/` are all `/locate64`; an
    /// empty text or `/` is the root. The error says what is wrong.
    pub fn parse(text: &str) -> Result<BasePath, String> {
        let trimmed = text.trim().trim_matches('/');
        for segment in trimmed.split('/').filter(|_| !trimmed.is_empty()) {
            let ok = !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'));
            if !ok {
                return Err(format!(
                    "`{text}` is not a base path like /locate64 (letters, digits, `-`, `.`, `_`, `~` between slashes)"
                ));
            }
        }
        Ok(BasePath(if trimmed.is_empty() {
            String::new()
        } else {
            format!("/{trimmed}")
        }))
    }

    /// `""` for the root, else `/a/b`.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How the Server secures its connections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tls {
    /// Plain HTTP (`--insecure-http`), for a LAN or a TLS-terminating proxy.
    Off,
    /// A certificate generated on first run and kept in the data directory;
    /// its SHA-256 fingerprint is logged on every start.
    SelfSigned,
    /// PEM files of the certificate (chain) and its private key.
    Files { cert: PathBuf, key: PathBuf },
}

/// Called on an Update's worker thread, with the Database's name, once the
/// Update has a slot and is about to scan.
pub type UpdateHook = Arc<dyn Fn(&str) + Send + Sync>;

/// Called after each look of the scheduler at the clock.
pub type TickHook = Arc<dyn Fn() + Send + Sync>;

/// How the Server runs Updates.
#[derive(Clone)]
pub struct UpdateSettings {
    /// Updates running at once across Databases (at least 1); further ones
    /// wait for a slot. A Database never has more than one.
    pub max_concurrent: usize,
    /// How often the scheduler looks at the clock for due schedules.
    pub scheduler_tick: std::time::Duration,
    /// For tests only: runs just before each Update scans, so that a test
    /// can hold Updates at that point. `None` in production.
    #[doc(hidden)]
    pub before_scan: Option<UpdateHook>,
    /// For tests only: runs once the core Update has returned (its Index is
    /// written) and before the outcome is recorded. `None` in production.
    #[doc(hidden)]
    pub after_write: Option<UpdateHook>,
    /// For tests only: runs once the Update's history entry is written and its
    /// events are published, while the Database is still reserved. `None` in
    /// production.
    #[doc(hidden)]
    pub after_record: Option<UpdateHook>,
    /// For tests only: runs on the first progress snapshot of the scan, on
    /// the scanning thread, so that a test can stop an Update mid-scan.
    /// `None` in production.
    #[doc(hidden)]
    pub during_scan: Option<UpdateHook>,
    /// For tests only: runs after each look of the scheduler at the clock,
    /// so that a test can tell the scheduler has seen a clock it moved.
    /// `None` in production.
    #[doc(hidden)]
    pub after_scheduler_tick: Option<TickHook>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings {
            max_concurrent: 2,
            scheduler_tick: std::time::Duration::from_secs(1),
            before_scan: None,
            after_write: None,
            after_record: None,
            during_scan: None,
            after_scheduler_tick: None,
        }
    }
}

/// Limits of Server search.
///
/// Worst-case memory of kept results is about `max_stored_hits` Hits (a few
/// hundred bytes each) whatever the number of searches.
#[derive(Clone, Debug)]
pub struct SearchSettings {
    /// Hits kept per search; a result with more is cut and marked capped.
    pub max_hits: usize,
    /// How long a result stays available for later pages, counted from its
    /// creation: reading a page does not extend it.
    pub result_ttl: std::time::Duration,
    /// Hits held by all kept results together. When a new result does not
    /// fit, the least recently read results are dropped first; a result
    /// bigger than the whole budget answers its first page but is not kept.
    /// Resolved settings require `max_stored_hits >= max_hits`, so that a
    /// result is only unkept when built in code with a smaller budget.
    pub max_stored_hits: usize,
    /// How long a search may evaluate before the response becomes an NDJSON
    /// stream (Streaming mode). Zero streams every search that does not opt
    /// out, which is what tests use.
    pub stream_threshold: std::time::Duration,
    /// Searches one User may have running at once (at least 1, counting
    /// streams until they end); further ones are refused with 429
    /// `too_many_searches`. The Guest has it per address, besides
    /// `guest_streams`.
    pub max_concurrent_searches_per_user: usize,
    /// New searches (not page fetches) one address may start per minute as the
    /// Guest, 0 for no limit (default 60). Signed-in Users are not limited.
    pub guest_searches_per_minute: u64,
    /// Streaming searches one address may hold open at once as the Guest, 0
    /// for no limit (default 2); such a stream also counts as a running
    /// search of `max_concurrent_searches_per_user`. Event streams are not
    /// counted: they have `EventSettings::max_streams_per_user`.
    pub guest_streams: usize,
    /// Bytes of previews, thumbnails and downloads one address may be sent
    /// per minute as the Guest, 0 for no limit (default 256 MiB). A response
    /// is served while any budget is left and refused once it is spent; one
    /// bigger than what is left may overdraw it, and is never cut.
    pub guest_content_bytes_per_minute: u64,
    /// Filtered views the Rule-set view cache keeps (at least 1); the least
    /// recently used go first. Each is a filtered copy of an Index, so with
    /// many distinct Rule sets this bounds the memory (watch
    /// `GET /api/v1/admin/metrics`).
    pub view_cache_views: usize,
    /// Stored Chunk bytes one Rule set's Exports (all its retained versions)
    /// may reference, summed over Rule sets (at least 1, default 2 GiB: see `docs/benchmarks.md`,
    /// "Export and sync").
    /// Over it the least recently used Rule set's Exports are evicted whole;
    /// never one building or used within the grace period, and one Export
    /// larger than the cap stays. A later request builds it again. Evicted
    /// Chunks are collected at once. Rule sets used within the grace period
    /// are not evicted, so the Chunk store can pass the cap for that long.
    pub export_cache_bytes: u64,
    /// Index versions per Database whose Chunk lists are kept (at least 1,
    /// default 3); after an Update the Chunks no kept list names are deleted.
    pub export_retained_versions: usize,
    /// How long a Chunk must be untouched before that deletion may remove it
    /// (default one hour); a Chunk another build wrote moments ago is safe.
    pub export_gc_grace: std::time::Duration,
    /// For tests only: runs on the thread of a paged evaluation just before
    /// it scans, with its cancellation token. `None` in production.
    #[doc(hidden)]
    pub before_paged_scan: Option<SearchHook>,
    /// For tests only: like `before_paged_scan`, for a stream's evaluation.
    #[doc(hidden)]
    pub before_stream_scan: Option<SearchHook>,
    /// For tests only: runs when a request for an Export reaches its cache,
    /// before it waits for or starts a build, with the Database's name.
    #[doc(hidden)]
    pub export_requested: Option<ExportHook>,
    /// For tests only: runs on the thread that builds an Export, just before
    /// it does, with the Database's name.
    #[doc(hidden)]
    pub before_export_build: Option<ExportHook>,
}

impl Default for SearchSettings {
    fn default() -> Self {
        SearchSettings {
            max_hits: 1_000_000,
            result_ttl: std::time::Duration::from_secs(300),
            max_stored_hits: 2_000_000,
            stream_threshold: std::time::Duration::from_secs(1),
            max_concurrent_searches_per_user: 4,
            guest_searches_per_minute: 60,
            guest_streams: 2,
            guest_content_bytes_per_minute: 256 << 20,
            view_cache_views: 64,
            export_cache_bytes: 2 << 30,
            export_retained_versions: 3,
            export_gc_grace: locate64_core::DEFAULT_GC_GRACE,
            before_paged_scan: None,
            before_stream_scan: None,
            export_requested: None,
            before_export_build: None,
        }
    }
}

/// Limits of Server content access.
#[derive(Clone, Debug)]
pub struct ContentSettings {
    /// Bytes of a file a text preview decodes (default 64 KiB); a file with
    /// more is cut and marked truncated.
    pub text_preview_bytes: usize,
    /// Entries of an archive a preview lists (default 1000); the rest are
    /// only counted.
    pub archive_listing_entries: usize,
    /// Bytes the on-disk thumbnail cache may hold (default 1 GiB); the least
    /// recently used thumbnails are evicted past it.
    pub thumbnail_cache_bytes: u64,
    /// Image and SVG files larger than this get no thumbnail (default
    /// 64 MiB). This bounds the file read and the work of decoding it; memory
    /// is bounded separately, by limits on the pixels and allocation a
    /// decoder may use. Videos are not subject to it: ffmpeg streams them
    /// and only the time limit applies.
    pub thumbnail_max_source_bytes: u64,
    /// Thumbnails generated at once, across all requests (default 2).
    pub thumbnail_concurrency: usize,
    /// Time one thumbnail may take to generate (default 10 s) before the
    /// request gets "no thumbnail".
    pub thumbnail_timeout: std::time::Duration,
    /// How long a file that failed to decode is remembered as having no
    /// thumbnail (default one hour).
    pub thumbnail_negative_ttl: std::time::Duration,
    /// The ffmpeg executable that makes video thumbnails (default `ffmpeg`,
    /// found on `PATH`). Probed once at start-up; without a working one,
    /// videos have no thumbnails.
    ///
    /// ffmpeg runs with an empty environment, except that `LD_LIBRARY_PATH`
    /// is passed on when the Server has it set (a bundled ffmpeg may need
    /// it); no other variable, and so no secret, reaches it.
    pub ffmpeg_path: String,
    /// The command that rasterizes SVGs in a process the Server can kill
    /// (default empty: the Server's own executable in its hidden
    /// `__svg-render` mode, which `locate64` and the GUI carry; see
    /// `svg_render::run_if_requested`). A path is an explicit helper that
    /// takes the renderer's arguments directly (`locate64-svg-render`).
    /// Checked once at start-up; without a working one, SVG files have no
    /// thumbnails.
    pub svg_renderer_path: String,
}

impl Default for ContentSettings {
    fn default() -> Self {
        ContentSettings {
            text_preview_bytes: 64 * 1024,
            archive_listing_entries: 1_000,
            thumbnail_cache_bytes: 1 << 30,
            thumbnail_max_source_bytes: 64 << 20,
            thumbnail_concurrency: 2,
            thumbnail_timeout: std::time::Duration::from_secs(10),
            thumbnail_negative_ttl: std::time::Duration::from_secs(3600),
            ffmpeg_path: "ffmpeg".to_string(),
            svg_renderer_path: String::new(),
        }
    }
}

impl ServerOptions {
    /// Options for `data_dir` and `seed` that listen on an ephemeral
    /// loopback port with default settings and no log output; meant for
    /// tests, which override the fields they care about.
    pub fn new(data_dir: PathBuf, seed: Seed) -> ServerOptions {
        ServerOptions {
            data_dir,
            bind: SocketAddr::from(([127, 0, 0, 1], 0)),
            seed,
            admin_password_from_env: false,
            audit: Some(Arc::new(|_: &AuditRecord| {})),
            search: SearchSettings::default(),
            content: ContentSettings::default(),
            updates: UpdateSettings::default(),
            events: EventSettings::default(),
            header_auth: HeaderAuth::default(),
            trusted_proxies: TrustedProxies::default(),
            oidc: None,
            server_name: None,
            tls: Tls::Off,
            tunnel: TunnelSettings {
                token: None,
                bind: SocketAddr::from(([127, 0, 0, 1], 0)),
            },
            cloudflared: CloudflaredSettings::default(),
            cloudflare_access: None,
            base_path: BasePath::default(),
            web_app: None,
            shutdown_grace: std::time::Duration::from_secs(10),
            log_level: None,
            sources: SettingSources::default(),
        }
    }

    /// Builds the options from an optional seed file's text and environment
    /// variables (`env` looks one up; pass `|k| std::env::var(k).ok()`).
    /// Each setting is taken from its `LOCATE64_*` variable when set, else
    /// from the seed file. See `seed::resolve` for the variable names.
    pub fn resolve(
        seed_toml: Option<&str>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<ServerOptions, StartError> {
        seed::resolve(seed_toml, env, None, None)
    }

    /// Like [`ServerOptions::resolve`], for a seed file read from `seed_file`
    /// (path and text) and a data directory that wins over the variable, the
    /// seed file and the default, with the `source` the startup summary names
    /// for it (for example a flag). Fills in every [`SettingSources`] entry.
    pub fn resolve_from(
        seed_file: Option<(&Path, &str)>,
        env: &dyn Fn(&str) -> Option<String>,
        data_dir: Option<(PathBuf, SettingSource)>,
    ) -> Result<ServerOptions, StartError> {
        seed::resolve(
            seed_file.map(|(_, text)| text),
            env,
            data_dir,
            seed_file.map(|(path, _)| path.to_path_buf()),
        )
    }
}

/// Declarative state the Server reconciles into its store on start.
///
/// A seed built in code is only checked for Database names and index
/// sources; the core Database validation (absolute paths, Transform, globs)
/// runs for seeds that come through [`ServerOptions::resolve`].
#[derive(Default)]
pub struct Seed {
    /// The Admin's password (user name `admin`). Without one, a one-time
    /// setup token is printed when the Admin has no password yet.
    pub admin_password: Option<String>,
    pub databases: Vec<SeedDatabase>,
    /// Users with their Access rules. What a seeded User states (password,
    /// `disabled`, `rules`) is made to match the seed on every start; what it
    /// leaves out is left alone.
    pub users: Vec<SeedUser>,
    /// The Global exclusion list, applied to every Root of every Database.
    /// `None` leaves the stored list alone and editable; a stated list (even
    /// an empty one) is made the stored one on every start and is read-only
    /// in the Admin API. If the seed or variable is later removed, the last
    /// stored list stays and becomes editable.
    pub exclude: Option<Vec<String>>,
    /// `exclude` came from `LOCATE64_EXCLUDE` (reported as `managed_by: env`).
    pub exclude_from_env: bool,
    /// Guest access: `None` leaves the stored switch alone; a stated value
    /// is made the stored one on every start.
    pub guest_access: Option<bool>,
    /// The Public URL (ADR 0017), a complete address. `None` leaves the
    /// stored one alone and editable; a stated one is made the stored one on
    /// every start and locks the Admin's field. Checked when applied.
    pub public_url: Option<String>,
    /// The Admin's Web links (ADR-0016). `None` leaves the stored list
    /// alone. A stated list (even an empty one) is stored when it differs
    /// from the one last applied, so an Admin's later edit survives a restart
    /// with the seed unchanged.
    pub web_links: Option<Vec<SeedWebLink>>,
}

/// A Web link of the seed: a Published path prefix and the URL it is served at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeedWebLink {
    pub prefix: String,
    pub url: String,
}

/// A User to register.
#[derive(Clone, Debug)]
pub struct SeedUser {
    pub name: String,
    /// Without one the User cannot sign in (until an Admin sets one).
    pub password: Option<String>,
    /// `None` leaves the stored flag alone; a stated value wins on every
    /// start, even over a change made through the API.
    pub disabled: Option<bool>,
    /// `None` leaves the stored rules alone; a stated list (even an empty
    /// one) replaces them on every start.
    pub rules: Option<Vec<SeedRule>>,
}

/// An Access rule of a seeded User.
#[derive(Clone, Debug)]
pub struct SeedRule {
    pub database: String,
    /// A Published path, or `None` for the whole Database.
    pub path: Option<String>,
    pub effect: Effect,
    pub permission: Permission,
}

/// A Root of a seeded Database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeedRoot {
    pub scan_path: PathBuf,
    pub published_path: String,
    pub exclude: Vec<String>,
    /// Whether the Server's Global exclusion list also applies to the Root.
    pub global_exclude: bool,
}

/// A Database to register.
pub struct SeedDatabase {
    /// A valid core Database name (letters, digits, `_`, `-`, `.`; not
    /// starting with `.`).
    pub name: String,
    /// An Index file to install as the Database's Index when it has none yet.
    /// `None` registers the Database as never updated.
    pub index_source: Option<PathBuf>,
    pub roots: Vec<SeedRoot>,
    /// A resolved Transform ID, `None` for no Transform.
    pub transform: Option<String>,
    pub one_filesystem: bool,
    /// The Update schedule (`every <n>m|h|d` or a five-field UTC cron
    /// expression). `None` leaves the stored schedule alone; a stated one
    /// wins on every start, even over a change made through the API.
    pub schedule: Option<String>,
    /// An environment variable sets the Database's definition or defines it
    /// (reported as `managed_by: env`); otherwise a seeded Database is `managed_by: seed`.
    pub from_env: bool,
    /// The schedule came from an environment variable (reported as
    /// `schedule_managed_by: env`).
    pub schedule_from_env: bool,
}

impl Default for SeedDatabase {
    fn default() -> Self {
        SeedDatabase {
            name: String::new(),
            index_source: None,
            roots: Vec::new(),
            transform: None,
            one_filesystem: true,
            schedule: None,
            from_env: false,
            schedule_from_env: false,
        }
    }
}

/// Why the Server could not start.
#[derive(Debug)]
pub enum StartError {
    Io(std::io::Error),
    Store(String),
    /// The seed defines something invalid.
    Seed {
        entity: String,
        problem: String,
    },
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Io(e) => write!(f, "I/O error: {e}"),
            StartError::Store(e) => write!(f, "state store error: {e}"),
            StartError::Seed { entity, problem } => {
                write!(f, "invalid seed for {entity}: {problem}")
            }
        }
    }
}

impl std::error::Error for StartError {}

impl From<std::io::Error> for StartError {
    fn from(e: std::io::Error) -> Self {
        StartError::Io(e)
    }
}

pub struct Server;

/// A Server serving in this process. Dropping it stops serving.
pub struct RunningServer {
    addr: SocketAddr,
    tunnel_port: Arc<cloudflared::TunnelPort>,
    task: tokio::task::JoinHandle<()>,
    cloudflared_task: Option<tokio::task::JoinHandle<()>>,
    scheduler: tokio::task::JoinHandle<()>,
    state: Arc<api::AppState>,
    stop: tokio::sync::watch::Sender<bool>,
    grace: std::time::Duration,
}

impl RunningServer {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    fn tunnel_abort(&self) {
        self.tunnel_port.abort();
    }

    /// What the Tunnel is doing now.
    #[doc(hidden)]
    pub fn tunnel_state(&self) -> TunnelState {
        self.state.tunnel_status.get()
    }

    /// The tunnel port, when the Tunnel is on and the port could be taken.
    pub fn tunnel_addr(&self) -> Option<SocketAddr> {
        self.tunnel_port.addr()
    }

    /// Stops accepting connections, cancels in-flight searches and lets
    /// running Updates finish, each for at most the configured grace period.
    /// An Update still scanning after that is left behind: Indexes are
    /// replaced atomically, so the previous Index version stays intact. Updates
    /// that have not started their scan by now never do.
    pub async fn shutdown(mut self) {
        let deadline = tokio::time::Instant::now() + self.grace;
        self.state.begin_shutdown();
        self.scheduler.abort();
        let _ = self.stop.send(true);
        let tunnel_port = self.tunnel_port.clone();
        let both = async {
            let _ = (&mut self.task).await;
            tunnel_port.finished().await;
        };
        if tokio::time::timeout_at(deadline, both).await.is_err() {
            // the grace ran out: drop the connections still open
            self.task.abort();
            self.tunnel_abort();
        }
        // cloudflared is stopped within the grace by its own timer and then
        // killed; this only bounds a supervisor that does not finish
        if let Some(task) = &mut self.cloudflared_task {
            let by = deadline + std::time::Duration::from_secs(2);
            if tokio::time::timeout_at(by, &mut *task).await.is_err() {
                // dropping the child kills it
                task.abort();
            }
        }
        while !self.state.updates_idle() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.task.abort();
        self.tunnel_abort();
        // the supervisor's child dies with it (see `cloudflared`)
        if let Some(task) = &self.cloudflared_task {
            task.abort();
        }
        self.scheduler.abort();
    }
}

impl Server {
    pub async fn start(options: ServerOptions) -> Result<RunningServer, StartError> {
        Server::start_with_clock(options, Arc::new(SystemClock)).await
    }

    /// Starts a Server whose sessions and rate limits read `clock`.
    pub async fn start_with_clock(
        options: ServerOptions,
        clock: Arc<dyn Clock>,
    ) -> Result<RunningServer, StartError> {
        std::fs::create_dir_all(&options.data_dir).map_err(|e| {
            StartError::Io(std::io::Error::new(
                e.kind(),
                format!(
                    "cannot create data directory {}: {e}",
                    options.data_dir.display()
                ),
            ))
        })?;
        seed::validate(&options.seed)?;
        options.tunnel.validate()?;
        let cloudflare_access = options
            .cloudflare_access
            .clone()
            .map(cf_access::CloudflareAccess::new)
            .transpose()
            .map_err(|problem| StartError::Seed {
                entity: "cloudflare_access".into(),
                problem,
            })?;
        if cloudflare_access.is_some() && !options.tunnel.enabled() {
            tracing::warn!(
                "warning: Cloudflare Access is configured but the Tunnel is off (no tunnel token), so it does nothing",
            );
        }
        summary::log_settings(&options);
        let store = store::Store::open(&options.data_dir.join("state.sqlite3"))
            .map_err(|e| StartError::Store(e.0))?;
        seed::install_indexes(&options.seed, &options.data_dir)?;
        let audit: AuditSink = options.audit.unwrap_or_else(audit::stderr_sink);
        if options.header_auth.header_name().is_some() && options.trusted_proxies.is_empty() {
            tracing::warn!(
                "warning: a trusted auth header is configured but no trusted proxies are, so header authentication is inert",
            );
        }
        databases_api::sweep_tombstones(&options.data_dir);
        store.seed(&options.seed)?;
        summary::log_stored(
            &options.oidc,
            &options.cloudflare_access,
            &options.header_auth,
            &options.trusted_proxies,
            options.tunnel.enabled(),
            &store,
        )?;
        let setup_token = if store
            .admin_has_password()
            .map_err(|e| StartError::Store(e.0))?
        {
            // at warn: a Server run with `-q` or `log_level = "warn"` must still say how to set up the Admin
            tracing::warn!("{ADMIN_ALREADY_SET}");
            None
        } else {
            let token = auth::random_token();
            tracing::warn!("{SETUP_TOKEN_PREFIX}{token}");
            Some(token)
        };
        let base_path = options.base_path;
        let acceptor = tls::acceptor(&options.tls, &options.data_dir)?;
        let oidc = options
            .oidc
            .clone()
            .map(|settings| oidc::Oidc::new(settings, &base_path))
            .transpose()
            .map_err(|problem| StartError::Seed {
                entity: "oidc".into(),
                problem,
            })?;
        // a few seconds at most, and only once
        let (ffmpeg, svg_renderer) = {
            let (ffmpeg, svg) = (
                options.content.ffmpeg_path.clone(),
                options.content.svg_renderer_path.clone(),
            );
            crate::task::spawn_blocking(move || (video::probe(&ffmpeg), svg::probe(&svg)))
                .await
                .map_err(|e| StartError::Io(std::io::Error::other(e.to_string())))?
        };
        let state = api::AppState::new(
            store,
            setup_token,
            clock,
            audit,
            &options.search,
            &options.updates,
            api::Deployment {
                data_dir: options.data_dir.clone(),
                secure_cookies: acceptor.is_some(),
                base_path: base_path.clone(),
                web_app: options
                    .web_app
                    .filter(WebApp::is_usable)
                    .map(|w| w.with_base(base_path.as_str())),
                events: options.events.clone(),
                content: options.content.clone(),
                header_auth: options.header_auth.clone(),
                trusted_proxies: options.trusted_proxies.clone(),
                oidc,
                cloudflare_access,
                server_name: options.server_name.clone(),
                ffmpeg,
                svg_renderer,
                managed: api::Managed::of(&options.seed, options.admin_password_from_env),
            },
        );
        state.exports.start().await;
        let app = if base_path.as_str().is_empty() {
            api::router(state.clone())
        } else {
            axum::Router::new()
                .nest(base_path.as_str(), api::router(state.clone()))
                .route(
                    &format!("{}/", base_path.as_str()),
                    axum::routing::get(api::web_root)
                        .fallback(|| async { error::ApiError::not_found() })
                        .with_state(state.clone()),
                )
                .fallback(|| async { error::ApiError::not_found() })
        };
        let listener = tokio::net::TcpListener::bind(options.bind)
            .await
            .map_err(|e| {
                StartError::Io(std::io::Error::new(
                    e.kind(),
                    format!("cannot listen on {}: {e}", options.bind),
                ))
            })?;
        let addr = listener.local_addr()?;
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let tunnel_port = Arc::new(cloudflared::TunnelPort::default());
        let cloudflared_task = if let (true, Some(token)) =
            (options.tunnel.enabled(), options.tunnel.token.as_deref())
        {
            let tunnel_app = app.clone().layer(axum::middleware::from_fn_with_state(
                state.clone(),
                tunnel::mark,
            ));
            let supervisor = cloudflared::Supervisor {
                app: state.clone(),
                token: token.trim().to_string(),
                settings: options.cloudflared.clone(),
                grace: options.shutdown_grace,
                stopped: stopped.clone(),
                port: tunnel_port.clone(),
                bind: options.tunnel.bind,
                tunnel_app,
            };
            // the first try is now, so that `tunnel_addr` is known at once;
            // a taken port is tried again with the delays of cloudflared's
            // (a failure is logged and tried again by the supervisor)
            let _ = supervisor.listen().await;
            let waiting = !state.store.admin_has_password().unwrap_or(false);
            // no event: nobody is connected before the Server has started
            state.tunnel_status.set(if waiting {
                TunnelState::WaitingForAdminPassword
            } else {
                TunnelState::Connecting
            });
            Some(crate::task::spawn(supervisor.run()))
        } else {
            None
        };
        let scheduler = updates::spawn_scheduler(state.clone(), options.updates.scheduler_tick);
        let grace = options.shutdown_grace;
        let task = crate::task::spawn(serve::run(listener, acceptor, app, stopped));
        Ok(RunningServer {
            addr,
            tunnel_port,
            task,
            cloudflared_task,
            scheduler,
            state,
            stop,
            grace,
        })
    }
}
