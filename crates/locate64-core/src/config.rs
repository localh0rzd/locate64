//! Config: parses and validates the TOML Database definitions.
//!
//! Pure parsing, no filesystem access, so it is also available on WASM.
//! Published paths are `/`-style absolute paths (e.g. `/mnt/tank/media`).
//! Whether a Root's Scan path actually exists is only known at Update time.

use crate::Fingerprint;
use crate::exclude::{ExclusionMatcher, compile_exclusions};
use crate::index::{canonical_published_path, normalise, same_published_path};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The Transform a Database applies to names at Update time (ADR-0008).
/// The transliteration preset is reserved: it is not shipped yet, and a
/// config naming it is rejected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Deserialize, serde::Serialize))]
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

    /// The preset a `transform` config value names; any other value is a
    /// custom ID ([`TransformPreset::Custom`]).
    pub fn from_config_value(value: &str) -> TransformPreset {
        match value {
            "none" => Self::None,
            "accent-folding" => Self::AccentFolding,
            _ => Self::Custom,
        }
    }

    /// The `transform` config value of a preset; for
    /// [`TransformPreset::Custom`] it is `custom_id`.
    pub fn config_value(self, custom_id: &str) -> &str {
        match self {
            Self::None => "none",
            Self::AccentFolding => "accent-folding",
            Self::Custom => custom_id,
        }
    }
}

/// Resolves the config's `transform` value to a Transform ID (`None` for no
/// Transform).
fn resolve_transform(name: &str) -> Result<Option<String>, String> {
    match TransformPreset::from_config_value(name) {
        TransformPreset::None => Ok(None),
        TransformPreset::AccentFolding => {
            Ok(TransformPreset::AccentFolding.id().map(str::to_string))
        }
        TransformPreset::Custom if name == "transliteration" => {
            Err("transform `transliteration` is not available in this build".into())
        }
        TransformPreset::Custom => match crate::transform::transform_for_id(name) {
            Some(_) => Ok(Some(name.to_string())),
            None => Err(format!(
                "unknown transform `{name}` (not a preset, and not compiled into this build)"
            )),
        },
    }
}

/// What kind of problem a [`ConfigError::Invalid`] is, so that a UI can show
/// it next to the right field without parsing the English `problem` text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigProblem {
    /// The Database's name is not a valid name.
    DatabaseName,
    /// The Database's `transform` is unknown or not available.
    Transform,
    /// The Database has no Roots.
    NoRoots,
    /// A Root's `scan_path` is empty.
    EmptyScanPath,
    /// A Root's `scan_path` is not absolute.
    RelativeScanPath,
    /// A Root's `published_path` is empty.
    EmptyPublishedPath,
    /// A Root's `published_path` is not absolute.
    RelativePublishedPath,
    /// An exclusion pattern does not compile.
    InvalidExclusion {
        /// The pattern as written.
        pattern: String,
    },
    /// Two Roots of the Database share a Published path.
    DuplicatePublishedPath {
        /// The index of the offending (later) Root.
        root: usize,
    },
    /// Two Roots of the Database have equal or nested Scan paths.
    OverlappingRoots {
        /// The index of the offending (later) Root.
        root: usize,
        /// The index of the earlier Root it overlaps.
        other: usize,
    },
}

/// What is wrong with a Remap rule of a Server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemapProblem {
    /// `from` is empty.
    FromEmpty,
    /// `from` is not an absolute path.
    FromNotAbsolute,
    /// `to` is empty.
    ToEmpty,
    /// `to` is not an absolute path, `X:\...` or `\\host\share`.
    ToMalformed,
}

/// A Remap rule as written in the config (`from` prefix, `to` target), not
/// yet checked.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Deserialize, serde::Serialize))]
pub struct RemapRuleText {
    /// The Published-path prefix (absolute, `/`-separated).
    pub from: String,
    /// The target on this machine: an absolute path, `X:\...` or
    /// `\\host\share`.
    pub to: String,
}

impl RemapRuleText {
    /// A rule from two texts, not yet checked.
    pub fn new(from: impl Into<String>, to: impl Into<String>) -> RemapRuleText {
        RemapRuleText {
            from: from.into(),
            to: to.into(),
        }
    }

    /// The rule the search-window model applies.
    pub fn to_rule(&self) -> crate::RemapRule {
        crate::RemapRule::new(self.from.as_str(), self.to.as_str())
    }

    /// The rule trimmed, or what is wrong with it: the prefix must be an
    /// absolute path, the target an absolute path, `X:` / `X:\...` or
    /// `\\host\share...` (`/` is accepted as a separator in a Windows target).
    pub fn checked(&self) -> Result<RemapRuleText, RemapProblem> {
        let from = self.from.trim();
        if from.is_empty() {
            return Err(RemapProblem::FromEmpty);
        }
        if !from.starts_with('/') {
            return Err(RemapProblem::FromNotAbsolute);
        }
        let to = self.to.trim();
        if to.is_empty() {
            return Err(RemapProblem::ToEmpty);
        }
        let ok = if crate::remap::is_windows_target(to) {
            well_formed_windows(&to.replace('/', "\\"))
        } else {
            to.starts_with('/')
        };
        if !ok {
            return Err(RemapProblem::ToMalformed);
        }
        Ok(RemapRuleText::new(from, to))
    }
}

/// `X:` or `X:\...`, or `\\host\share...` with both parts present.
fn well_formed_windows(to: &str) -> bool {
    if let Some(unc) = to.strip_prefix("\\\\") {
        let mut parts = unc.split('\\');
        return parts.next().is_some_and(|h| !h.is_empty())
            && parts.next().is_some_and(|s| !s.is_empty());
    }
    let rest = &to[2..];
    rest.is_empty() || rest.starts_with('\\')
}

/// Why a config was rejected.
#[derive(Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// A Remap rule of a Server is malformed.
    InvalidRemap {
        /// The Server's base URL.
        server: String,
        /// The rule's position in the Server's list.
        index: usize,
        /// What is wrong.
        code: RemapProblem,
    },
    /// A pattern of the top-level (global) exclusion list does not compile.
    InvalidGlobalExclusion {
        /// The pattern as written.
        pattern: String,
        /// Why it was rejected.
        message: String,
    },
    /// Not valid TOML, or not the expected shape.
    Syntax(String),
    /// A well-formed config with an invalid Database or Root.
    Invalid {
        database: String,
        /// The Root's Scan path, when the problem is in a Root.
        root: Option<String>,
        /// The Root's index in the Database's list, when the problem is in a
        /// Root (two Roots may share a Scan path).
        root_index: Option<usize>,
        /// What kind of problem it is.
        code: ConfigProblem,
        problem: String,
    },
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Syntax(msg) => write!(f, "invalid config: {msg}"),
            ConfigError::InvalidRemap {
                server,
                index,
                code,
            } => write!(f, "server `{server}`, remap rule {}: {code:?}", index + 1),
            ConfigError::InvalidGlobalExclusion { pattern, message } => write!(
                f,
                "invalid exclusion `{pattern}` in the global exclusion list: {message}"
            ),
            ConfigError::Invalid {
                database,
                root: None,
                problem,
                ..
            } => write!(f, "database `{database}`: {problem}"),
            ConfigError::Invalid {
                database,
                root: Some(root),
                problem,
                ..
            } => write!(f, "database `{database}`, root `{root}`: {problem}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Unknown top-level keys are allowed: other sections belong to other specs
/// and hand-added keys must survive Settings.
#[derive(Deserialize)]
struct RawConfig {
    /// The Global exclusion list (ADR-0011).
    #[serde(default)]
    exclude: Vec<String>,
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
    /// Absent only for a guest Server.
    username: Option<String>,
    token_id: Option<i64>,
    #[serde(default)]
    token_storage: TokenStorage,
    tls_fingerprint: Option<String>,
    #[serde(default)]
    remap: Vec<RawRemap>,
    /// `[servers."<url>".synced.<database>]`: the Databases kept as Synced
    /// indexes.
    #[serde(default)]
    synced: BTreeMap<String, RawSynced>,
    /// The Server is used as the Guest: no username, no token.
    #[serde(default)]
    guest: bool,
}

/// Unknown keys are tolerated, as in [`RawServer`].
#[derive(Deserialize)]
struct RawSynced {
    #[serde(default = "default_true")]
    folded_names: bool,
    #[serde(default)]
    automatic: bool,
}

/// A missing key reads as empty, so that the rule is reported as malformed
/// rather than failing the whole file.
#[derive(Deserialize)]
struct RawRemap {
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
}

/// Where a Server's API token is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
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
    /// The SHA-256 fingerprint of the self-signed certificate
    /// the client pinned on first use; `None` trusts the system roots.
    pub tls_fingerprint: Option<Fingerprint>,
    /// The Server's Remap rules in the order they are tried (ADR-0006),
    /// trimmed. A malformed rule is a config error and is not in this list.
    pub remap: Vec<RemapRuleText>,
    /// The Server's Databases marked for syncing, in Database name order
    /// (`[servers."<url>".synced.<database>]`). [`Config::with_server`] does
    /// not write them.
    pub synced: Vec<SyncedDatabaseDef>,
    /// The Server is used as the Guest (`guest = true`): it has no username
    /// and no token, and Settings offers to sign in. A Server stored without
    /// the key is not a guest Server.
    pub guest: bool,
}

/// A Server Database kept as a Synced index, with its options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncedDatabaseDef {
    /// The Database's name on the Server.
    pub database: String,
    /// `folded_names` (default true): also sync the Folded-name stream.
    pub folded_names: bool,
    /// `automatic` (default false): sync without being asked (the GUI).
    pub automatic: bool,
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
    /// Whether the Global exclusion list applies to this Root.
    #[serde(default = "default_true")]
    global_exclude: bool,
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
    global_exclude: bool,
    /// The effective Exclusions compiled: the global list (unless opted
    /// out) and `exclude` (ADR-0011).
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    exclude_matcher: ExclusionMatcher,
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

    /// Exclusion patterns, matched against `/`-separated paths relative to the Root.
    pub fn exclude(&self) -> &[String] {
        &self.exclude
    }

    /// Whether the Global exclusion list applies to this Root (default true).
    pub fn global_exclude(&self) -> bool {
        self.global_exclude
    }

    /// Whether the scan skips the Root-relative `/`-separated path `relative`
    /// (a name as found on disk): the scan tests each entry it meets this
    /// way, so callers walking down a path test each prefix in turn.
    /// `is_dir` says whether that path is a directory.
    #[cfg(feature = "native")]
    pub fn excludes(&self, relative: &str, is_dir: bool) -> bool {
        self.exclude_matcher.is_excluded(relative, is_dir)
    }

    /// The compiled exclusions, for matching Root-relative paths.
    #[cfg(feature = "native")]
    pub(crate) fn exclude_matcher(&self) -> &ExclusionMatcher {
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
    exclude: Vec<String>,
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
    // boxed: `ConfigError` is large and this is returned in a `Result`
    cause: Box<LoadCause>,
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
        match &*self.cause {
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

/// The platform cache directory for the GUI's locally generated thumbnails:
/// `<cache dir>/locate64/thumbnails`.
#[cfg(feature = "native")]
pub fn default_thumbnail_cache_dir() -> Option<std::path::PathBuf> {
    dirs::cache_dir().map(|d| d.join("locate64").join("thumbnails"))
}

/// Where Synced indexes live by default: `<cache dir>/locate64/sync`, or the
/// directory named by `LOCATE64_SYNC_DIR`. The variable is how tests keep
/// the platform cache dir (which on Windows ignores `XDG_CACHE_HOME`) untouched.
#[cfg(feature = "native")]
pub fn default_sync_dir() -> Option<std::path::PathBuf> {
    if let Some(dir) = std::env::var_os("LOCATE64_SYNC_DIR").filter(|d| !d.is_empty()) {
        return Some(dir.into());
    }
    dirs::cache_dir().map(|d| d.join("locate64").join("sync"))
}

impl Config {
    /// Reads and parses the config file at `path`.
    #[cfg(feature = "native")]
    pub fn load(path: &std::path::Path) -> Result<Config, ConfigLoadError> {
        let fail = |cause| ConfigLoadError {
            path: path.to_path_buf(),
            cause: Box::new(cause),
        };
        let text = std::fs::read_to_string(path).map_err(|e| fail(LoadCause::Read(e)))?;
        Config::parse(&text).map_err(|e| fail(LoadCause::Parse(e)))
    }

    pub fn parse(toml_text: &str) -> Result<Config, ConfigError> {
        let raw: RawConfig =
            toml::from_str(toml_text).map_err(|e| ConfigError::Syntax(e.to_string()))?;
        // compiled up front only so its errors are attributed to the global list
        compile_exclusions(&raw.exclude).map_err(|e| ConfigError::InvalidGlobalExclusion {
            message: e.message,
            pattern: e.pattern,
        })?;
        let global = raw.exclude;
        let databases = raw
            .databases
            .into_iter()
            .map(|(name, db)| validate_database(name, db, &global))
            .collect::<Result<_, _>>()?;
        let servers = server_defs(raw.servers)?;
        Ok(Config {
            exclude: global,
            databases,
            servers,
        })
    }

    /// The Servers of `toml_text` alone, in URL order, whether or not the
    /// Databases are valid.
    pub fn parse_servers(toml_text: &str) -> Result<Vec<ServerDef>, ConfigError> {
        let raw: RawServersOnly =
            toml::from_str(toml_text).map_err(|e| ConfigError::Syntax(e.to_string()))?;
        server_defs(raw.servers)
    }

    /// Like [`Config::parse_servers`], but a malformed Remap rule does not
    /// hide the Servers: the Servers come back without it and with the
    /// errors it would have been refused with.
    pub fn parse_servers_lenient(
        toml_text: &str,
    ) -> Result<(Vec<ServerDef>, Vec<ConfigError>), ConfigError> {
        let raw: RawServersOnly =
            toml::from_str(toml_text).map_err(|e| ConfigError::Syntax(e.to_string()))?;
        server_defs_lenient(raw.servers)
    }

    /// `toml_text` with `server` added to its `[servers]` table, or updated
    /// there in place; the rest of the text, comments and unknown keys
    /// included, is kept. A `tls_fingerprint` of `None` leaves a stored pin
    /// alone.
    pub fn with_server(toml_text: &str, server: &ServerDef) -> Result<String, ConfigError> {
        let mut doc: toml_edit::DocumentMut = toml_text
            .parse()
            .map_err(|e: toml_edit::TomlError| ConfigError::Syntax(e.to_string()))?;
        set_server(
            &mut doc,
            &server.url,
            &server.username,
            server.token_id,
            server.token_storage,
            server.guest,
        );
        if let Some(pin) = &server.tls_fingerprint {
            set_pin(&mut doc, &server.url, pin);
        }
        Ok(doc.to_string())
    }

    /// `toml_text` without the mark `[servers."<url>".synced.<database>]`;
    /// the rest of the text is kept. The text is returned unchanged when
    /// there is no such mark.
    pub fn without_synced(
        toml_text: &str,
        url: &str,
        database: &str,
    ) -> Result<String, ConfigError> {
        let mut doc: toml_edit::DocumentMut = toml_text
            .parse()
            .map_err(|e: toml_edit::TomlError| ConfigError::Syntax(e.to_string()))?;
        remove_synced(&mut doc, url, database);
        Ok(doc.to_string())
    }

    /// The Servers, in URL order.
    pub fn servers(&self) -> &[ServerDef] {
        &self.servers
    }

    /// The Global exclusion list: patterns every Root uses unless it opts out.
    pub fn exclude(&self) -> &[String] {
        &self.exclude
    }

    pub fn databases(&self) -> &[DatabaseDef] {
        &self.databases
    }

    pub fn database(&self, name: &str) -> Option<&DatabaseDef> {
        self.databases.iter().find(|d| d.name == name)
    }
}

fn server_defs(raw: BTreeMap<String, RawServer>) -> Result<Vec<ServerDef>, ConfigError> {
    let (servers, mut problems) = server_defs_lenient(raw)?;
    if problems.is_empty() {
        Ok(servers)
    } else {
        Err(problems.remove(0))
    }
}

fn server_defs_lenient(
    raw: BTreeMap<String, RawServer>,
) -> Result<(Vec<ServerDef>, Vec<ConfigError>), ConfigError> {
    let mut problems = Vec::new();
    let servers = raw
        .into_iter()
        .map(|(url, s)| {
            // a token wins over a hand-edited `guest = true`; a guest Server
            // has no User, whatever `username` says
            let guest = s.guest && s.token_id.is_none();
            let username = match s.username {
                _ if guest => String::new(),
                Some(name) => name,
                None if s.guest => String::new(),
                None => {
                    return Err(ConfigError::Syntax(format!(
                        "servers.\"{url}\": missing field `username`"
                    )));
                }
            };
            let tls_fingerprint = s
                .tls_fingerprint
                .as_deref()
                .map(Fingerprint::parse)
                .transpose()
                .map_err(|e| {
                    ConfigError::Syntax(format!("servers.\"{url}\".tls_fingerprint: {e}"))
                })?;
            let mut remap = Vec::new();
            for (index, r) in s.remap.into_iter().enumerate() {
                match RemapRuleText::new(r.from, r.to).checked() {
                    Ok(rule) => remap.push(rule),
                    Err(code) => problems.push(ConfigError::InvalidRemap {
                        server: url.clone(),
                        index,
                        code,
                    }),
                }
            }
            let synced = s
                .synced
                .into_iter()
                .map(|(database, o)| {
                    if !valid_database_name(&database) {
                        return Err(ConfigError::Syntax(format!(
                            "servers.\"{url}\".synced.\"{database}\": not a valid Database name"
                        )));
                    }
                    Ok(SyncedDatabaseDef {
                        database,
                        folded_names: o.folded_names,
                        automatic: o.automatic,
                    })
                })
                .collect::<Result<Vec<_>, ConfigError>>()?;
            Ok(ServerDef {
                url,
                username,
                token_id: s.token_id,
                token_storage: s.token_storage,
                tls_fingerprint,
                remap,
                synced,
                guest,
            })
        })
        .collect::<Result<Vec<_>, ConfigError>>()?;
    Ok((servers, problems))
}

/// Removes the mark `[servers."<url>".synced.<database>]`, if there is one;
/// the rest of the document is kept (an emptied `synced` table stays).
pub(crate) fn remove_synced(doc: &mut toml_edit::DocumentMut, url: &str, database: &str) {
    if let Some(synced) = doc
        .get_mut("servers")
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|t| t.get_mut(url))
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|t| t.get_mut("synced"))
        .and_then(toml_edit::Item::as_table_like_mut)
    {
        synced.remove(database);
    }
}

/// Records the pinned certificate of the Server at `url`, if it has an entry.
pub(crate) fn set_pin(doc: &mut toml_edit::DocumentMut, url: &str, pin: &Fingerprint) {
    if let Some(entry) = doc
        .get_mut("servers")
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|t| t.get_mut(url))
        .and_then(toml_edit::Item::as_table_like_mut)
    {
        entry.insert("tls_fingerprint", toml_edit::value(pin.to_string()));
    }
}

/// Adds or updates a Server entry in place.
pub(crate) fn set_server(
    doc: &mut toml_edit::DocumentMut,
    url: &str,
    username: &str,
    token_id: Option<i64>,
    storage: TokenStorage,
    guest: bool,
) {
    let root = doc.as_table_mut();
    if root.get("servers").is_none() {
        let mut t = toml_edit::Table::new();
        t.set_implicit(true);
        root.insert("servers", toml_edit::Item::Table(t));
    }
    let Some(servers) = root
        .get_mut("servers")
        .and_then(toml_edit::Item::as_table_like_mut)
    else {
        return;
    };
    if servers.get(url).is_none() {
        servers.insert(url, toml_edit::Item::Table(toml_edit::Table::new()));
    }
    let Some(entry) = servers
        .get_mut(url)
        .and_then(toml_edit::Item::as_table_like_mut)
    else {
        return;
    };
    if guest {
        // a guest Server has no User and no token; `username` stays as an
        // empty string because older clients require the key
        entry.insert("username", toml_edit::value(""));
        entry.remove("token_id");
        entry.remove("token_storage");
        entry.insert("guest", toml_edit::value(true));
        return;
    }
    entry.remove("guest");
    entry.insert("username", toml_edit::value(username));
    match token_id {
        Some(id) => {
            entry.insert("token_id", toml_edit::value(id));
        }
        None => {
            entry.remove("token_id");
        }
    }
    entry.insert("token_storage", toml_edit::value(storage.as_str()));
}

fn validate_database(
    name: String,
    raw: RawDatabase,
    global: &[String],
) -> Result<DatabaseDef, ConfigError> {
    let invalid = |root: Option<&str>, code: ConfigProblem, problem: String| ConfigError::Invalid {
        database: name.clone(),
        root: root.map(str::to_string),
        root_index: None,
        code,
        problem,
    };
    if !valid_database_name(&name) {
        return Err(invalid(
            None,
            ConfigProblem::DatabaseName,
            "invalid database name (use letters, digits, `_`, `-` and `.`)".into(),
        ));
    }
    let transform_id = match raw.transform.as_deref() {
        None => None,
        Some(t) => resolve_transform(t)
            .map_err(|problem| invalid(None, ConfigProblem::Transform, problem))?,
    };
    if raw.roots.is_empty() {
        return Err(invalid(
            None,
            ConfigProblem::NoRoots,
            "no roots configured".into(),
        ));
    }
    let mut roots: Vec<RootDef> = Vec::with_capacity(raw.roots.len());
    for (index, r) in raw.roots.into_iter().enumerate() {
        // the problems of this Root say which one it is
        let invalid = |root: Option<&str>, code: ConfigProblem, problem: String| match invalid(
            root, code, problem,
        ) {
            ConfigError::Invalid {
                database,
                root,
                code,
                problem,
                ..
            } => ConfigError::Invalid {
                database,
                root,
                root_index: Some(index),
                code,
                problem,
            },
            other => other,
        };
        if r.scan_path.is_empty() {
            return Err(invalid(
                None,
                ConfigProblem::EmptyScanPath,
                "a root has an empty scan_path".into(),
            ));
        }
        let published_path = match r.published_path {
            Some(p) if p.is_empty() => {
                return Err(invalid(
                    Some(&r.scan_path),
                    ConfigProblem::EmptyPublishedPath,
                    "published_path is empty".into(),
                ));
            }
            Some(p) => canonical_published_path(&p),
            None => canonical_published_path(&r.scan_path),
        };
        if !PathBuf::from(&r.scan_path).is_absolute() {
            return Err(invalid(
                Some(&r.scan_path),
                ConfigProblem::RelativeScanPath,
                "scan_path must be an absolute path".into(),
            ));
        }
        if !(published_path.starts_with('/') || PathBuf::from(&published_path).is_absolute()) {
            return Err(invalid(
                Some(&r.scan_path),
                ConfigProblem::RelativePublishedPath,
                format!("published_path `{published_path}` must be an absolute path"),
            ));
        }
        let effective: Vec<&String> = if r.global_exclude {
            global.iter().chain(&r.exclude).collect()
        } else {
            r.exclude.iter().collect()
        };
        let exclude_matcher = compile_exclusions(&effective).map_err(|e| {
            invalid(
                Some(&r.scan_path),
                ConfigProblem::InvalidExclusion {
                    pattern: e.pattern.clone(),
                },
                e.to_string(),
            )
        })?;
        // overlap first: the same folder twice is an overlap, not merely a
        // shared Published path
        if let Some((other, o)) = roots.iter().enumerate().find(|(_, o)| {
            o.scan_path.starts_with(&r.scan_path)
                || PathBuf::from(&r.scan_path).starts_with(&o.scan_path)
        }) {
            return Err(invalid(
                Some(&r.scan_path),
                ConfigProblem::OverlappingRoots {
                    root: roots.len(),
                    other,
                },
                format!(
                    "scan path `{}` overlaps the root `{}`",
                    r.scan_path,
                    o.scan_path.display()
                ),
            ));
        }
        if roots
            .iter()
            .any(|o| same_published_path(normalise(&o.published_path), normalise(&published_path)))
        {
            return Err(invalid(
                Some(&r.scan_path),
                ConfigProblem::DuplicatePublishedPath { root: roots.len() },
                format!("published path `{published_path}` is used by more than one root"),
            ));
        }
        roots.push(RootDef {
            scan_path: PathBuf::from(r.scan_path),
            published_path,
            exclude: r.exclude,
            global_exclude: r.global_exclude,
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
