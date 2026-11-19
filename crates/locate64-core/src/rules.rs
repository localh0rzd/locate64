//! Rule sets: the effective Access rules for one User on one Database
//! (ADR-0007), and the filtered Export they produce.

use crate::index::{BuildError, Entry, Index, IndexBuilder, LoadError, is_ancestor, normalise};
use crate::text::nfc_cow;

/// A rule path that is not an absolute Published path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidRulePath(pub String);

impl std::fmt::Display for InvalidRulePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "rule path `{}` is not an absolute path", self.0)
    }
}

impl std::error::Error for InvalidRulePath {}

/// A subtree named by an Access rule: an absolute Published path, normalised
/// once (trailing slashes trimmed, NFC like the paths in an Index).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RulePath(String);

impl RulePath {
    /// Normalises an absolute Published path (as a rule path or an Index
    /// path); `//` and `/` are the root, `/r/pub/` is `/r/pub`. Empty, `.` and
    /// `..` segments (`/r//x`, `/r/../x`) are refused.
    pub fn new(path: &str) -> Result<Self, InvalidRulePath> {
        let trimmed = normalise(path);
        // a `//`, `.` or `..` segment would never match an Index path, so a
        // deny containing one would silently hide nothing
        let bad_segment = trimmed
            .split('/')
            .skip(1)
            .any(|seg| seg.is_empty() || seg == "." || seg == "..");
        if !path.starts_with('/') || (trimmed != "/" && bad_segment) {
            return Err(InvalidRulePath(path.to_string()));
        }
        Ok(RulePath(nfc_cow(normalise(path)).into_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `path` is the rule's path or lies beneath it.
    fn covers(&self, path: &str) -> bool {
        path == self.0 || is_ancestor(&self.0, path)
    }
}

/// Allow and deny rules for subtrees. An Entry is visible when an allow rule
/// covers it (the rule's path or an ancestor of it) and no deny rule does:
/// deny wins. Ancestors above an allowed subtree are not visible.
///
/// The rules are kept sorted and deduplicated, so two Rule sets built from the
/// same rules in any order are equal and hash alike: that is the Rule set's
/// identity, which keys the cache of filtered views (ADR-0007).
///
/// The Permission level (`metadata` vs `content`) is not modelled here: it
/// does not change which Entries are visible. The Server keeps it with its
/// Access rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct RuleSet {
    allow: Vec<RulePath>,
    deny: Vec<RulePath>,
}

fn insert_sorted(rules: &mut Vec<RulePath>, rule: RulePath) {
    if let Err(at) = rules.binary_search(&rule) {
        rules.insert(at, rule);
    }
}

impl RuleSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Allows the subtree at `path`, which must be an absolute Published path.
    pub fn allow(mut self, path: impl AsRef<str>) -> Result<Self, InvalidRulePath> {
        insert_sorted(&mut self.allow, RulePath::new(path.as_ref())?);
        Ok(self)
    }

    /// Denies the subtree at `path` (absolute); wins over every allow.
    pub fn deny(mut self, path: impl AsRef<str>) -> Result<Self, InvalidRulePath> {
        insert_sorted(&mut self.deny, RulePath::new(path.as_ref())?);
        Ok(self)
    }

    /// Whether the Entry at `path` (NFC) is visible under these rules.
    pub fn permits(&self, path: &str) -> bool {
        self.allow.iter().any(|r| r.covers(path)) && !self.deny.iter().any(|r| r.covers(path))
    }
}

impl Index {
    /// The Entries this Rule set may see, in stable path order.
    pub fn visible_entries<'a>(&'a self, rules: &'a RuleSet) -> impl Iterator<Item = Entry> + 'a {
        self.entries()
            .into_iter()
            .filter(move |e| rules.permits(&e.published_path))
    }

    /// The serialized Export this Rule set may see: only visible Entries,
    /// with the same Index version and Transform. Folder size is not stored;
    /// it is derived when the Export is loaded, so it only sums what is in it.
    pub fn export_for(&self, rules: &RuleSet) -> Result<Vec<u8>, BuildError> {
        let mut builder = IndexBuilder::new().version(self.version());
        if let Some(id) = self.transform_id() {
            builder = builder.transform_id(id);
        }
        for entry in self.visible_entries(rules) {
            builder.add(entry);
        }
        builder.build()
    }
}

/// Why a filtered view could not be made.
#[derive(Debug)]
pub enum FilterError {
    Build(BuildError),
    Load(LoadError),
}

impl std::fmt::Display for FilterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FilterError::Build(e) => write!(f, "cannot build the filtered view: {e:?}"),
            FilterError::Load(e) => write!(f, "cannot load the filtered view: {e:?}"),
        }
    }
}

impl std::error::Error for FilterError {}

impl Index {
    /// The Index this Rule set sees: the same as loading [`Index::export_for`],
    /// tagged with this Index's Database. Folder sizes and counts in it only
    /// sum visible Entries.
    pub fn filtered(&self, rules: &RuleSet) -> Result<Index, FilterError> {
        let bytes = self.export_for(rules).map_err(FilterError::Build)?;
        let view = Index::load(bytes).map_err(FilterError::Load)?;
        Ok(match self.database() {
            Some(name) => view.with_database(name),
            None => view,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_paths_with_empty_dot_or_dotdot_segments_are_refused() {
        for bad in [
            "/r//x",
            "/r/./x",
            "/r/y/../x",
            "/..",
            "/r/.",
            "relative",
            "",
        ] {
            assert!(RulePath::new(bad).is_err(), "{bad}");
        }
        for (good, norm) in [
            ("/", "/"),
            ("//", "/"),
            ("/r/pub/", "/r/pub"),
            ("/r/.x", "/r/.x"),
        ] {
            assert_eq!(RulePath::new(good).unwrap().as_str(), norm, "{good}");
        }
    }
}
