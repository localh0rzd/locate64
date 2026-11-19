//! The locate64 Server: hosts Databases over the `/api/v1` JSON API.

mod api;
mod error;
mod seed;
mod store;

use std::net::SocketAddr;
use std::path::PathBuf;

/// How to start a Server.
pub struct ServerOptions {
    /// Holds the SQLite state and the Databases' Index files.
    pub data_dir: PathBuf,
    pub bind: SocketAddr,
    pub seed: Seed,
}

/// Declarative state the Server reconciles into its store on start.
pub struct Seed {
    /// The Admin's password (user name `admin`).
    pub admin_password: String,
    pub databases: Vec<SeedDatabase>,
}

/// A Database to register.
pub struct SeedDatabase {
    /// A valid core Database name (letters, digits, `_`, `-`, `.`; not
    /// starting with `.`).
    pub name: String,
    /// An Index file to install as the Database's Index when it has none yet.
    /// `None` registers the Database as never updated.
    pub index_source: Option<PathBuf>,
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
        std::fs::create_dir_all(&options.data_dir)?;
        seed::validate(&options.seed)?;
        let store = store::Store::open(&options.data_dir.join("state.sqlite3"))
            .map_err(|e| StartError::Store(e.0))?;
        seed::install_indexes(&options.seed, &options.data_dir)?;
        store.seed(&options.seed)?;
        let app = api::router(api::AppState::new(store, options.data_dir));
        let listener = tokio::net::TcpListener::bind(options.bind).await?;
        let addr = listener.local_addr()?;
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(RunningServer { addr, task })
    }
}
