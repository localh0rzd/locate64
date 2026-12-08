//! Rule sets: the effective Access rules for one User on one Database
//! (ADR-0007), and the filtered Export they produce.

use crate::index::{
    BuildError, Entry, Index, IndexBuilder, LoadError, canonical_published_path, fold_bytes,
    is_ancestor, normalise, published_segments, published_subtree_holds,
};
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
#[derive(Debug, Clone)]
pub struct RulePath(String);

// Equality, order and hash compare the path as the Index does: ignoring ASCII
// case on Windows, so `/C:/A` and `/C:/a` are one rule there.
impl PartialEq for RulePath {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for RulePath {}
impl PartialOrd for RulePath {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for RulePath {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        fold_bytes(&self.0).cmp(fold_bytes(&other.0))
    }
}
impl std::hash::Hash for RulePath {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        fold_bytes(&self.0).for_each(|b| b.hash(state));
    }
}

impl RulePath {
    /// Normalises an absolute Published path (as a rule path or an Index
    /// path); `//` and `/` are the root, `/r/pub/` is `/r/pub`. Empty, `.` and
    /// `..` segments (`/r//x`, `/r/../x`) are refused. A Windows root is named
    /// as `/C:/x`: on Windows the drive letter of `/c:/x` is upper-cased, and
    /// a bare drive path (`C:/x`) is refused like any path not starting with
    /// `/`. A UNC Root is named as `//host/share/x` (`\\host\share\x` is
    /// turned into it): a path may start with exactly `//` followed by a
    /// non-empty host, on every platform; `///x` is refused. The error keeps
    /// the path as given.
    pub fn new(input: &str) -> Result<Self, InvalidRulePath> {
        let path = if input.starts_with('/') {
            canonical_published_path(input)
        } else if let Some(host) = input.strip_prefix(r"\\") {
            // a UNC path, but not a verbatim or device form (`\\?\`, `\\.\`)
            if host.starts_with(['?', '.']) {
                return Err(InvalidRulePath(input.to_string()));
            }
            canonical_published_path(input)
        } else {
            input.to_string()
        };
        let trimmed = normalise(&path);
        // an empty, `.` or `..` segment would never match an Index path, so
        // a deny containing one would silently hide nothing
        if trimmed != "/" && published_segments(trimmed).is_none() {
            return Err(InvalidRulePath(input.to_string()));
        }
        Ok(RulePath(nfc_cow(trimmed).into_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `path` is the rule's path or lies beneath it.
    pub fn covers(&self, path: &str) -> bool {
        published_subtree_holds(&self.0, path)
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

    /// A stable name for these rules: 64 lowercase hex digits (BLAKE3) of
    /// the sorted allow and deny paths. Equal Rule sets (whatever the order
    /// their rules were added in) have the same identity and different ones
    /// differ, so Users with identical rules can share one Export. Rule sets
    /// that merely show the same Entries but are written differently (a
    /// redundant allow under another, say) have different identities: a
    /// missed share, never a leak.
    pub fn identity(&self) -> String {
        let mut text = String::new();
        for (tag, rules) in [('A', &self.allow), ('D', &self.deny)] {
            for rule in rules {
                // a path may hold any character but is never empty, so a
                // newline ends a rule unambiguously only with its length
                // on Windows `/C:/A` and `/C:/a` are one rule
                let path: Vec<u8> = fold_bytes(rule.as_str()).collect();
                let path = String::from_utf8_lossy(&path);
                text.push_str(&format!("{tag}{}:{path}\n", path.len()));
            }
        }
        blake3::hash(text.as_bytes()).to_hex().to_string()
    }

    /// Whether the Entry at `path` (NFC) is visible under these rules.
    pub fn permits(&self, path: &str) -> bool {
        self.allow.iter().any(|r| r.covers(path)) && !self.deny.iter().any(|r| r.covers(path))
    }

    /// Whether a prefix `path` (NFC) concerns what these rules show: it lies
    /// inside an allowed subtree, or is an ancestor of one (so a rule about
    /// the share's top reaches whoever sees part of it), and no deny covers
    /// it. Unlike [`RuleSet::permits`] this admits ancestors, so it is for
    /// matching path prefixes (suggested Remap rules), not Entries.
    pub fn concerns_prefix(&self, path: &str) -> bool {
        let denied = |p: &str| self.deny.iter().any(|r| r.covers(p));
        !denied(path)
            && self
                .allow
                .iter()
                .filter(|a| !denied(&a.0))
                .any(|a| a.covers(path) || is_ancestor(path, &a.0))
    }
}

impl Index {
    /// The Entries this Rule set may see, in stable path order.
    pub fn visible_entries<'a>(&'a self, rules: &'a RuleSet) -> impl Iterator<Item = Entry> + 'a {
        self.visible_positions(rules).map(|(_, e)| e)
    }

    /// The Entries this Rule set may see with their position in this Index, in
    /// stable path order. The one place that decides what a Rule set sees, for
    /// the filtered view and the Export alike.
    pub(crate) fn visible_positions<'a>(
        &'a self,
        rules: &'a RuleSet,
    ) -> impl Iterator<Item = (usize, Entry)> + 'a {
        (0..self.len())
            .map(|i| (i, self.entry(i)))
            .filter(move |(_, e)| rules.permits(&e.published_path))
    }

    /// The Index file bytes (local Index format) holding only the Entries this
    /// Rule set may see, with the same Index version and Transform. Folder
    /// size is not stored; it is derived on load, so it only sums what is
    /// there. Not the sync Export (see [`Index::export`]).
    pub fn filtered_index_bytes(&self, rules: &RuleSet) -> Result<Vec<u8>, BuildError> {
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
    /// The Index this Rule set sees: the same as loading [`Index::filtered_index_bytes`],
    /// tagged with this Index's Database and Source. Folder sizes and counts in it only
    /// sum visible Entries.
    pub fn filtered(&self, rules: &RuleSet) -> Result<Index, FilterError> {
        let bytes = self
            .filtered_index_bytes(rules)
            .map_err(FilterError::Build)?;
        let view = Index::load(bytes).map_err(FilterError::Load)?;
        let view = match self.database() {
            Some(name) => view.with_database(name),
            None => view,
        };
        Ok(match self.source() {
            Some(id) => view.with_source(id.clone()),
            None => view,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_concerns_a_rule_set_inside_or_above_an_allow_unless_denied() {
        let rules = RuleSet::new()
            .allow("/r/pub")
            .unwrap()
            .deny("/r/pub/secret")
            .unwrap();
        for (path, expected) in [
            ("/r/pub", true),
            ("/r/pub/a", true),
            ("/r", true),
            ("/", true),
            ("/r/top", false),
            ("/other", false),
            ("/r/pub/secret", false),
            ("/r/pub/secret/x", false),
        ] {
            assert_eq!(rules.concerns_prefix(path), expected, "{path}");
        }
        let denied_top = RuleSet::new().allow("/r/pub").unwrap().deny("/r").unwrap();
        assert!(!denied_top.concerns_prefix("/r"));
        assert!(!denied_top.concerns_prefix("/r/pub"));
        // an allow that a deny wipes out shows nothing, ancestors included
        assert!(!denied_top.concerns_prefix("/"));
        let wiped = RuleSet::new().allow("/a/b").unwrap().deny("/a/b").unwrap();
        assert!(!wiped.concerns_prefix("/a"));
        assert!(!wiped.concerns_prefix("/a/b"));
        // a sibling that merely shares leading characters is not related
        let pub_only = RuleSet::new().allow("/r/pub").unwrap();
        assert!(!pub_only.concerns_prefix("/r/pubx"));
        assert!(!pub_only.concerns_prefix("/r/pu"));
        let whole = RuleSet::new().allow("/").unwrap();
        assert!(whole.concerns_prefix("/"));
        assert!(whole.concerns_prefix("/anything/at/all"));
    }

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
