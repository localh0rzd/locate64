//! Config: parses and validates the TOML Database definitions.
//!
//! Pure parsing, no filesystem access, so it is also available on WASM.
//! Published paths are `/`-style absolute paths (e.g. `/mnt/tank/media`).
//! Whether a Root's Scan path actually exists is only known at Update time.

use crate::index::normalise;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The Transform a Database applies to names at Update time (ADR-0008).
/// The transliteration preset is reserved: it is not shipped yet, and a
/// config naming it is rejected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransformPreset {
    #[default]
    None,
    AccentFolding,
    /// A Transform ID compiled into this build; see [`DatabaseDef::transform_id`].
    Custom,
}

impl TransformPreset {
    /// The Transform ID of a preset (`None` for no Transform and for
    /// [`TransformPreset::Custom`], whose ID is the config's own).
    pub fn id(self) -> Option<&'static str> {
        match self {
            Self::AccentFolding => Some("und-t-und-latn-d0-ascii"),
            Self::None | Self::Custom => Option::None,
        }
    }
}

/// Resolves the config's `transform` value to a Transform ID (`None` for no
/// Transform).
fn resolve_transform(name: &str) -> Result<Option<String>, String> {
    match name {
        "none" => Ok(None),
        "accent-folding" => Ok(TransformPreset::AccentFolding.id().map(str::to_string)),
        "transliteration" => {
            Err("transform `transliteration` is not available in this build".into())
        }
        custom => match crate::transform::transform_for_id(custom) {
            Some(_) => Ok(Some(custom.to_string())),
            None => Err(format!(
                "unknown transform `{custom}` (not a preset, and not compiled into this build)"
            )),
        },
    }
}

/// Why a config was rejected.
#[derive(Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// Not valid TOML, or not the expected shape.
    Syntax(String),
    /// A well-formed config with an invalid Database or Root.
    Invalid {
        database: String,
        /// The Root's Scan path, when the problem is in a Root.
        root: Option<String>,
        problem: String,
    },
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Syntax(msg) => write!(f, "invalid config: {msg}"),
            ConfigError::Invalid {
                database,
                root: None,
                problem,
            } => write!(f, "database `{database}`: {problem}"),
            ConfigError::Invalid {
                database,
                root: Some(root),
                problem,
            } => write!(f, "database `{database}`, root `{root}`: {problem}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Unknown top-level keys are allowed: other sections belong to other specs
/// and hand-added keys must survive Settings.
#[derive(Deserialize)]
struct RawConfig {
    #[serde(default)]
    databases: BTreeMap<String, RawDatabase>,
    #[serde(default)]
    servers: BTreeMap<String, RawServer>,
}

#[derive(Deserialize)]
struct RawServersOnly {
    #[serde(default)]
    servers: BTreeMap<String, RawServer>,
}

/// Unknown keys are tolerated, unlike in Databases: later client versions
/// add Server keys (certificate pins, sync options) and a newer client's
/// config must not break an older one.
#[derive(Deserialize)]
struct RawServer {
    username: String,
    token_id: Option<i64>,
    #[serde(default)]
    token_storage: TokenStorage,
}

/// Where a Server's API token is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenStorage {
    /// The OS keychain.
    #[default]
    Keychain,
    /// A `0600` file in the config directory.
    File,
}

impl TokenStorage {
    /// The value written to the config file.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keychain => "keychain",
            Self::File => "file",
        }
    }
}

/// A Server the client knows, from the `[servers]` table. Its API token is
/// not in the config; see [`TokenStorage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerDef {
    /// The Server's base URL.
    pub url: String,
    /// The User signed in as.
    pub username: String,
    /// The id of the API token, `None` once signed out.
    pub token_id: Option<i64>,
    /// Where the token is kept.
    pub token_storage: TokenStorage,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDatabase {
    #[serde(default = "default_true")]
    one_filesystem: bool,
    transform: Option<String>,
    #[serde(default)]
    roots: Vec<RawRoot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoot {
    scan_path: String,
    published_path: Option<String>,
    #[serde(default)]
    exclude: Vec<String>,
}

fn default_true() -> bool {
    true
}

/// A directory tree a Database scans, with its exclusions.
#[derive(Clone, Debug)]
pub struct RootDef {
    scan_path: PathBuf,
    published_path: String,
    exclude: Vec<String>,
    /// `exclude` compiled; `*` does not cross `/`.
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    exclude_matcher: GlobSet,
}

impl RootDef {
    /// The path the Scanner reads.
    pub fn scan_path(&self) -> &std::path::Path {
        &self.scan_path
    }

    /// The path under which Entries are shown (ADR-0006).
    pub fn published_path(&self) -> &str {
        &self.published_path
    }

    /// Exclusion globs, matched against `/`-separated paths relative to the Root.
    pub fn exclude(&self) -> &[String] {
        &self.exclude
    }

    /// The compiled exclusion globs, for matching Root-relative paths.
    #[cfg(feature = "native")]
    pub(crate) fn exclude_matcher(&self) -> &GlobSet {
        &self.exclude_matcher
    }
}

/// A named, independently updated collection of Roots and options.
#[derive(Clone, Debug)]
pub struct DatabaseDef {
    name: String,
    roots: Vec<RootDef>,
    one_filesystem: bool,
    /// The single source of truth; [`DatabaseDef::transform`] derives from it.
    transform_id: Option<String>,
}

impl DatabaseDef {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn roots(&self) -> &[RootDef] {
        &self.roots
    }

    /// Whether each Root stays on its own filesystem (default true).
    ///
    /// Known limitation: this is only enforced on Unix. Elsewhere Roots are
    /// scanned across filesystem boundaries regardless of the setting.
    pub fn one_filesystem(&self) -> bool {
        self.one_filesystem
    }

    pub fn transform(&self) -> TransformPreset {
        match self.transform_id.as_deref() {
            None => TransformPreset::None,
            Some(id) if Some(id) == TransformPreset::AccentFolding.id() => {
                TransformPreset::AccentFolding
            }
            Some(_) => TransformPreset::Custom,
        }
    }

    /// The ID of the Transform an Update applies (`None` without one).
    pub fn transform_id(&self) -> Option<&str> {
        self.transform_id.as_deref()
    }
}

/// The validated config: Database definitions in name order.
#[derive(Clone, Debug)]
pub struct Config {
    databases: Vec<DatabaseDef>,
    servers: Vec<ServerDef>,
}

/// Whether `name` is a valid Database name: letters, digits, `_`, `-` and
/// `.`, not starting with `.`. Names become file names in the data directory.
pub fn valid_database_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !name.starts_with('.')
}

/// Why a config file could not be loaded.
#[cfg(feature = "native")]
#[derive(Debug)]
pub struct ConfigLoadError {
    path: std::path::PathBuf,
    cause: LoadCause,
}

#[cfg(feature = "native")]
#[derive(Debug)]
enum LoadCause {
    Read(std::io::Error),
    Parse(ConfigError),
}

#[cfg(feature = "native")]
impl std::fmt::Display for ConfigLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.cause {
            LoadCause::Read(e) => write!(f, "cannot read config {}: {e}", self.path.display()),
            LoadCause::Parse(e) => write!(f, "{}: {e}", self.path.display()),
        }
    }
}

#[cfg(feature = "native")]
impl std::error::Error for ConfigLoadError {}

/// Where the config lives by default: `<config dir>/locate64/config.toml`.
#[cfg(feature = "native")]
pub fn default_config_path() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|d| d.join("locate64").join("config.toml"))
}

impl Config {
    /// Reads and parses the config file at `path`.
    #[cfg(feature = "native")]
    pub fn load(path: &std::path::Path) -> Result<Config, ConfigLoadError> {
        let fail = |cause| ConfigLoadError {
            path: path.to_path_buf(),
            cause,
        };
        let text = std::fs::read_to_string(path).map_err(|e| fail(LoadCause::Read(e)))?;
        Config::parse(&text).map_err(|e| fail(LoadCause::Parse(e)))
    }

    pub fn parse(toml_text: &str) -> Result<Config, ConfigError> {
        let raw: RawConfig =
            toml::from_str(toml_text).map_err(|e| ConfigError::Syntax(e.to_string()))?;
        let databases = raw
            .databases
            .into_iter()
            .map(|(name, db)| validate_database(name, db))
            .collect::<Result<_, _>>()?;
        let servers = server_defs(raw.servers);
        Ok(Config { databases, servers })
    }

    /// The Servers of `toml_text` alone, in URL order, whether or not the
    /// Databases are valid.
    pub fn parse_servers(toml_text: &str) -> Result<Vec<ServerDef>, ConfigError> {
        let raw: RawServersOnly =
            toml::from_str(toml_text).map_err(|e| ConfigError::Syntax(e.to_string()))?;
        Ok(server_defs(raw.servers))
    }

    /// The Servers, in URL order.
    pub fn servers(&self) -> &[ServerDef] {
        &self.servers
    }

    pub fn databases(&self) -> &[DatabaseDef] {
        &self.databases
    }

    pub fn database(&self, name: &str) -> Option<&DatabaseDef> {
        self.databases.iter().find(|d| d.name == name)
    }
}

fn server_defs(raw: BTreeMap<String, RawServer>) -> Vec<ServerDef> {
    raw.into_iter()
        .map(|(url, s)| ServerDef {
            url,
            username: s.username,
            token_id: s.token_id,
            token_storage: s.token_storage,
        })
        .collect()
}

fn validate_database(name: String, raw: RawDatabase) -> Result<DatabaseDef, ConfigError> {
    let invalid = |root: Option<&str>, problem: String| ConfigError::Invalid {
        database: name.clone(),
        root: root.map(str::to_string),
        problem,
    };
    if !valid_database_name(&name) {
        return Err(invalid(
            None,
            "invalid database name (use letters, digits, `_`, `-` and `.`)".into(),
        ));
    }
    let transform_id = match raw.transform.as_deref() {
        None => None,
        Some(t) => resolve_transform(t).map_err(|problem| invalid(None, problem))?,
    };
    if raw.roots.is_empty() {
        return Err(invalid(None, "no roots configured".into()));
    }
    let mut roots: Vec<RootDef> = Vec::with_capacity(raw.roots.len());
    for r in raw.roots {
        if r.scan_path.is_empty() {
            return Err(invalid(None, "a root has an empty scan_path".into()));
        }
        let published_path = match r.published_path {
            Some(p) if p.is_empty() => {
                return Err(invalid(
                    Some(&r.scan_path),
                    "published_path is empty".into(),
                ));
            }
            Some(p) => p,
            None => r.scan_path.clone(),
        };
        if !PathBuf::from(&r.scan_path).is_absolute() {
            return Err(invalid(
                Some(&r.scan_path),
                "scan_path must be an absolute path".into(),
            ));
        }
        if !(published_path.starts_with('/') || PathBuf::from(&published_path).is_absolute()) {
            return Err(invalid(
                Some(&r.scan_path),
                format!("published_path `{published_path}` must be an absolute path"),
            ));
        }
        let mut matcher = GlobSetBuilder::new();
        for g in &r.exclude {
            let glob = GlobBuilder::new(g)
                .literal_separator(true)
                .build()
                .map_err(|e| {
                    invalid(
                        Some(&r.scan_path),
                        format!("invalid exclusion glob `{g}`: {}", e.kind()),
                    )
                })?;
            matcher.add(glob);
        }
        let exclude_matcher = matcher
            .build()
            .map_err(|e| invalid(Some(&r.scan_path), format!("invalid exclusion globs: {e}")))?;
        if roots
            .iter()
            .any(|o| normalise(&o.published_path) == normalise(&published_path))
        {
            return Err(invalid(
                Some(&r.scan_path),
                format!("published path `{published_path}` is used by more than one root"),
            ));
        }
        roots.push(RootDef {
            scan_path: PathBuf::from(r.scan_path),
            published_path,
            exclude: r.exclude,
            exclude_matcher,
        });
    }
    Ok(DatabaseDef {
        name,
        roots,
        one_filesystem: raw.one_filesystem,
        transform_id,
    })
}
