//! Gitignore-style Exclusion patterns (ADR-0011).
//!
//! One compile function defines the syntax, the case rules and the errors for
//! every caller: Root exclusions today, the global list and validation in the
//! Server and Settings window later.

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// A pattern that does not compile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExclusionProblem {
    /// The pattern as written.
    pub pattern: String,
    /// Why it was rejected.
    pub message: String,
}

impl std::fmt::Display for ExclusionProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid exclusion `{}`: {}", self.pattern, self.message)
    }
}

impl std::error::Error for ExclusionProblem {}

/// Compiled Exclusions, matched against Root-relative `/`-separated paths.
#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "native"), allow(dead_code))]
pub struct ExclusionMatcher {
    /// Patterns that match files and directories.
    any: GlobSet,
    /// Patterns with a trailing `/`: directories only.
    dirs_only: GlobSet,
}

impl ExclusionMatcher {
    /// Whether the Root-relative path `relative` (a directory when `is_dir`)
    /// is excluded.
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    pub fn is_excluded(&self, relative: &str, is_dir: bool) -> bool {
        self.any.is_match(relative) || (is_dir && self.dirs_only.is_match(relative))
    }
}

/// Compiles Exclusion patterns into one matcher.
///
/// A pattern without `/` (ignoring a trailing one) matches at any depth, a
/// leading `/` anchors it to the Root, a trailing `/` restricts it to
/// directories, and `*` does not cross `/`. Case is ignored on Windows and
/// macOS and respected elsewhere.
pub fn compile_exclusions<S: AsRef<str>>(
    patterns: &[S],
) -> Result<ExclusionMatcher, ExclusionProblem> {
    let mut any = GlobSetBuilder::new();
    let mut dirs_only = GlobSetBuilder::new();
    for p in patterns {
        let p = p.as_ref();
        let problem = |message: String| ExclusionProblem {
            pattern: p.to_string(),
            message,
        };
        let (body, directory) = match p.strip_suffix('/') {
            Some(b) => (b, true),
            None => (p, false),
        };
        let (body, anchored) = match body.strip_prefix('/') {
            Some(b) => (b, true),
            None => (body, false),
        };
        if body.is_empty() {
            return Err(problem("the pattern is empty".into()));
        }
        let glob = if anchored || body.contains('/') {
            body.to_string()
        } else {
            format!("**/{body}")
        };
        let glob = GlobBuilder::new(&glob)
            .literal_separator(true)
            .case_insensitive(cfg!(any(windows, target_os = "macos")))
            .build()
            .map_err(|e| problem(e.kind().to_string()))?;
        if directory { &mut dirs_only } else { &mut any }.add(glob);
    }
    let joined = patterns
        .iter()
        .map(|p| p.as_ref())
        .collect::<Vec<_>>()
        .join(", ");
    let build = |b: GlobSetBuilder| {
        b.build().map_err(|e| ExclusionProblem {
            pattern: joined.clone(),
            message: e.to_string(),
        })
    };
    Ok(ExclusionMatcher {
        any: build(any)?,
        dirs_only: build(dirs_only)?,
    })
}
