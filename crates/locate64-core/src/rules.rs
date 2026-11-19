//! Rule sets: the effective Access rules for one User on one Database
//! (ADR-0007), and the filtered Export they produce.

use crate::index::{BuildError, Entry, Index, IndexBuilder, is_ancestor, normalise};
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
#[derive(Debug, Clone, PartialEq, Eq)]
struct RulePath(String);

impl RulePath {
    fn new(path: &str) -> Result<Self, InvalidRulePath> {
        if !path.starts_with('/') {
            return Err(InvalidRulePath(path.to_string()));
        }
        Ok(RulePath(nfc_cow(normalise(path)).into_owned()))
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
/// The Permission level (`metadata` vs `content`) is not modelled yet: every
/// allow rule grants `metadata`, which is all an Export needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleSet {
    allow: Vec<RulePath>,
    deny: Vec<RulePath>,
}

impl RuleSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Allows the subtree at `path`, which must be an absolute Published path.
    pub fn allow(mut self, path: impl AsRef<str>) -> Result<Self, InvalidRulePath> {
        self.allow.push(RulePath::new(path.as_ref())?);
        Ok(self)
    }

    /// Denies the subtree at `path` (absolute); wins over every allow.
    pub fn deny(mut self, path: impl AsRef<str>) -> Result<Self, InvalidRulePath> {
        self.deny.push(RulePath::new(path.as_ref())?);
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
