//! The locate64 Server: hosts Databases over the `/api/v1` JSON API.

mod api;
mod auth;
mod clock;
mod error;
mod ratelimit;
mod seed;
mod store;

pub use clock::{Clock, ManualClock, SystemClock};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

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
}

impl ServerOptions {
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
}

impl Default for SeedDatabase {
    fn default() -> Self {
        SeedDatabase {
            name: String::new(),
            index_source: None,
            roots: Vec::new(),
            transform: None,
            one_filesystem: true,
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
}

impl RunningServer {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.task.abort();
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
        store.seed(&options.seed)?;
        let log: LogSink = options
            .log
            .unwrap_or_else(|| Arc::new(|line: &str| eprintln!("{line}")));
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
        let app = api::router(api::AppState::new(
            store,
            options.data_dir,
            setup_token,
            clock,
        ));
        let listener = tokio::net::TcpListener::bind(options.bind)
            .await
            .map_err(|e| {
                StartError::Io(std::io::Error::new(
                    e.kind(),
                    format!("cannot listen on {}: {e}", options.bind),
                ))
            })?;
        let addr = listener.local_addr()?;
        let task = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        Ok(RunningServer { addr, task })
    }
}
