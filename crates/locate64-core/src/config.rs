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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransformPreset {
    #[default]
    None,
    AccentFolding,
    Transliteration,
}

impl TransformPreset {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "none" => Some(Self::None),
            "accent-folding" => Some(Self::AccentFolding),
            "transliteration" => Some(Self::Transliteration),
            // Custom Transform IDs are accepted only if compiled in; none are.
            _ => None,
        }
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    databases: BTreeMap<String, RawDatabase>,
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
    transform: TransformPreset,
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
        self.transform
    }
}

/// The validated config: Database definitions in name order.
#[derive(Clone, Debug)]
pub struct Config {
    databases: Vec<DatabaseDef>,
}

fn valid_database_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !name.starts_with('.')
}

impl Config {
    pub fn parse(toml_text: &str) -> Result<Config, ConfigError> {
        let raw: RawConfig =
            toml::from_str(toml_text).map_err(|e| ConfigError::Syntax(e.to_string()))?;
        let databases = raw
            .databases
            .into_iter()
            .map(|(name, db)| validate_database(name, db))
            .collect::<Result<_, _>>()?;
        Ok(Config { databases })
    }

    pub fn databases(&self) -> &[DatabaseDef] {
        &self.databases
    }

    pub fn database(&self, name: &str) -> Option<&DatabaseDef> {
        self.databases.iter().find(|d| d.name == name)
    }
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
    let transform = match raw.transform.as_deref() {
        None => TransformPreset::None,
        Some(t) => TransformPreset::from_name(t).ok_or_else(|| {
            invalid(
                None,
                format!(
                    "unknown transform `{t}` (expected `none`, `accent-folding` or `transliteration`)"
                ),
            )
        })?,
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
        transform,
    })
}
