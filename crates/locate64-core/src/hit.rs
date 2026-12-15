use crate::index::{Entry, EntryFlags, EntryKind, FolderTotals, last_segment};
use std::ops::Range;

/// How well a Hit's name matches the Query, the primary key of Ranked order.
/// Variants are ordered best first. Globs, regexes and Queries without a name
/// term (only path terms or modifiers) rank as `Substring`.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum RankClass {
    /// The whole name equals a term.
    Exact,
    /// The name starts with a term.
    Prefix,
    #[default]
    Substring,
}

/// What the search engine adds to an Entry to make a Hit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HitExtras {
    pub(crate) database: Option<String>,
    pub(crate) rank_class: RankClass,
    /// The Folded name, set only when the Hit matched solely through it.
    pub(crate) folded_name: Option<String>,
    pub(crate) name_ranges: Vec<Range<usize>>,
    pub(crate) path_ranges: Vec<Range<usize>>,
    /// The viewer's Web link (ADR-0016), set by the Server.
    pub(crate) web_link: Option<String>,
    /// The Web link of the Hit's folder, set by the Server.
    pub(crate) web_folder_link: Option<String>,
}

/// An Entry that matches a Query: the public view every client renders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    entry: Entry,
    name: String,
    /// Directories only.
    folder: Option<FolderTotals>,
    extras: HitExtras,
}

impl Hit {
    pub(crate) fn new(entry: Entry, folder: Option<FolderTotals>, extras: HitExtras) -> Hit {
        let name = last_segment(&entry.published_path).to_string();
        Hit {
            entry,
            name,
            folder,
            extras,
        }
    }

    /// The name of the Database the Hit comes from, when the Index was tagged
    /// with one ([`crate::Index::with_database`]).
    pub fn database(&self) -> Option<&str> {
        self.extras.database.as_deref()
    }

    /// The address that opens this Hit in a browser (a Web link), when a rule
    /// covers it. Only a Server's Hits have one.
    pub fn web_link(&self) -> Option<&str> {
        self.extras.web_link.as_deref()
    }

    /// This Hit with its Web link set (or cleared).
    pub fn with_web_link(mut self, web_link: Option<String>) -> Hit {
        self.extras.web_link = web_link;
        self
    }

    /// The Web link of the folder that holds this Hit (the Hit itself for a
    /// directory), always ending in `/`. Only a Server's Hits have one.
    pub fn web_folder_link(&self) -> Option<&str> {
        self.extras.web_folder_link.as_deref()
    }

    /// This Hit with its Web folder link set (or cleared).
    pub fn with_web_folder_link(mut self, link: Option<String>) -> Hit {
        self.extras.web_folder_link = link;
        self
    }

    /// The Hit's Ranked-order class.
    pub fn rank_class(&self) -> RankClass {
        self.extras.rank_class
    }

    /// Whether the Hit matched only through its Folded name: it would not
    /// match with `fold:off`. UIs show a ≈ marker for these.
    pub fn matched_only_via_folded_name(&self) -> bool {
        self.extras.folded_name.is_some()
    }

    /// The Folded name of a Hit that [matched only through it](Hit::matched_only_via_folded_name);
    /// `None` for every other Hit. Name match ranges then cover only what
    /// matched the original name, which may be nothing.
    pub fn folded_name(&self) -> Option<&str> {
        self.extras.folded_name.as_deref()
    }

    /// Byte ranges of the matched text in [`Hit::name`], sorted and
    /// non-overlapping. Folding can change text length, so a range covers
    /// whole original characters (a match on `ss` highlights `ß`).
    pub fn name_match_ranges(&self) -> &[Range<usize>] {
        &self.extras.name_ranges
    }

    /// Byte ranges of the matched text in [`Hit::published_path`], sorted and
    /// non-overlapping. Name matches are included, shifted to where the name
    /// sits at the end of the path.
    pub fn path_match_ranges(&self) -> &[Range<usize>] {
        &self.extras.path_ranges
    }

    /// The Published path.
    pub fn published_path(&self) -> &str {
        &self.entry.published_path
    }

    /// The last path segment (`/` for a filesystem root).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The name's extension: the text after its last `.`, unless that dot
    /// starts the name (a dotfile has none) or ends it. The rule `ext:` uses.
    pub fn ext(&self) -> Option<&str> {
        crate::search::name_extension(self.name())
    }

    pub fn kind(&self) -> EntryKind {
        self.entry.kind
    }

    /// Size in bytes for files; `None` for other types.
    pub fn size(&self) -> Option<u64> {
        (self.entry.kind == EntryKind::File).then_some(self.entry.size)
    }

    /// The size a table shows: the file size, or the folder size for directories.
    pub fn display_size(&self) -> Option<u64> {
        self.size().or(self.folder_size())
    }

    /// Folder size in bytes (apparent size of every Entry beneath the
    /// directory, at any depth); `None` for files and symlinks.
    pub fn folder_size(&self) -> Option<u64> {
        self.folder.map(|t| t.size)
    }

    /// Number of Entries beneath the directory at any depth, excluding the
    /// directory itself; `None` for files and symlinks.
    pub fn entry_count(&self) -> Option<u64> {
        self.folder.map(|t| t.entry_count)
    }

    /// Modified time in seconds since the Unix epoch.
    pub fn mtime(&self) -> i64 {
        self.entry.mtime
    }

    /// Birth time in seconds since the Unix epoch; `None` where the OS did not provide one.
    pub fn btime(&self) -> Option<i64> {
        self.entry.btime
    }

    pub fn flags(&self) -> EntryFlags {
        self.entry.flags
    }
}
