//! The locate64 Server: hosts Databases over the `/api/v1` JSON API.

mod access;
mod api;
mod auth;
mod clock;
mod databases_api;
mod definitions;
mod error;
mod ratelimit;
mod results;
mod schedule;
mod seed;
mod store;
mod stream;
mod updates;

pub use access::{Effect, Permission};
pub use clock::{Clock, ManualClock, SystemClock};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
pub use stream::SearchHook;

/// Where the Server writes operational messages (the setup token, ...).
/// One call per line.
pub type LogSink = Arc<dyn Fn(&str) + Send + Sync>;

/// How to start a Server.
pub struct ServerOptions {
    /// Holds the SQLite state and the Databases' Index files.
    pub data_dir: PathBuf,
    pub bind: SocketAddr,
    pub seed: Seed,
    /// `None` logs to stderr.
    pub log: Option<LogSink>,
    pub search: SearchSettings,
    pub updates: UpdateSettings,
}

/// Called on an Update's worker thread, with the Database's name, once the
/// Update has a slot and is about to scan.
pub type UpdateHook = Arc<dyn Fn(&str) + Send + Sync>;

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
}

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings {
            max_concurrent: 2,
            scheduler_tick: std::time::Duration::from_secs(1),
            before_scan: None,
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
    /// `too_many_searches`.
    pub max_concurrent_searches_per_user: usize,
    /// For tests only: runs on the thread of a paged evaluation just before
    /// it scans, with its cancellation token. `None` in production.
    #[doc(hidden)]
    pub before_paged_scan: Option<SearchHook>,
    /// For tests only: like `before_paged_scan`, for a stream's evaluation.
    #[doc(hidden)]
    pub before_stream_scan: Option<SearchHook>,
}

impl Default for SearchSettings {
    fn default() -> Self {
        SearchSettings {
            max_hits: 1_000_000,
            result_ttl: std::time::Duration::from_secs(300),
            max_stored_hits: 2_000_000,
            stream_threshold: std::time::Duration::from_secs(1),
            max_concurrent_searches_per_user: 4,
            before_paged_scan: None,
            before_stream_scan: None,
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
            log: Some(Arc::new(|_: &str| {})),
            search: SearchSettings::default(),
            updates: UpdateSettings::default(),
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
        seed::resolve(seed_toml, env, None)
    }

    /// Like [`ServerOptions::resolve`], with a data directory that wins over
    /// the variable, the seed file and the default (`<data dir>/locate64/server`).
    pub fn resolve_with_data_dir(
        seed_toml: Option<&str>,
        env: &dyn Fn(&str) -> Option<String>,
        data_dir: Option<PathBuf>,
    ) -> Result<ServerOptions, StartError> {
        seed::resolve(seed_toml, env, data_dir)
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
    task: tokio::task::JoinHandle<()>,
    scheduler: tokio::task::JoinHandle<()>,
}

impl RunningServer {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.task.abort();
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
        let store = store::Store::open(&options.data_dir.join("state.sqlite3"))
            .map_err(|e| StartError::Store(e.0))?;
        seed::install_indexes(&options.seed, &options.data_dir)?;
        let log: LogSink = options
            .log
            .unwrap_or_else(|| Arc::new(|line: &str| eprintln!("{line}")));
        databases_api::sweep_tombstones(&options.data_dir, &log);
        store.seed(&options.seed, &log)?;
        let setup_token = if store
            .admin_has_password()
            .map_err(|e| StartError::Store(e.0))?
        {
            None
        } else {
            let token = auth::random_token();
            log(&format!("Admin setup token (one-time): {token}"));
            Some(token)
        };
        let state = api::AppState::new(
            store,
            options.data_dir,
            setup_token,
            clock,
            log,
            &options.search,
            &options.updates,
        );
        let app = api::router(state.clone());
        let listener = tokio::net::TcpListener::bind(options.bind)
            .await
            .map_err(|e| {
                StartError::Io(std::io::Error::new(
                    e.kind(),
                    format!("cannot listen on {}: {e}", options.bind),
                ))
            })?;
        let addr = listener.local_addr()?;
        let scheduler = updates::spawn_scheduler(state, options.updates.scheduler_tick);
        let task = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        Ok(RunningServer {
            addr,
            task,
            scheduler,
        })
    }
}
