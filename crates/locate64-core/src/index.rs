//! The Index: its in-memory builder, the serialized format and its reader.

use crate::text::{case_fold_into, nfc_cow};
use crate::transform::{self, Transform};
use std::borrow::Cow;
use std::rc::Rc;

/// The type of an [`Entry`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Dir,
    Link,
}

impl EntryKind {
    fn to_byte(self) -> u8 {
        match self {
            EntryKind::File => 0,
            EntryKind::Dir => 1,
            EntryKind::Link => 2,
        }
    }

    fn from_byte(b: u8) -> Option<Self> {
        match b {
            0 => Some(EntryKind::File),
            1 => Some(EntryKind::Dir),
            2 => Some(EntryKind::Link),
            _ => None,
        }
    }
}

/// Per-Entry flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct EntryFlags {
    pub hidden: bool,
    pub system: bool,
    pub readonly: bool,
    pub symlink: bool,
}

impl EntryFlags {
    fn to_byte(self) -> u8 {
        u8::from(self.hidden)
            | u8::from(self.system) << 1
            | u8::from(self.readonly) << 2
            | u8::from(self.symlink) << 3
    }

    fn from_byte(b: u8) -> Option<Self> {
        (b & !0b1111 == 0).then_some(EntryFlags {
            hidden: b & 1 != 0,
            system: b & 2 != 0,
            readonly: b & 4 != 0,
            symlink: b & 8 != 0,
        })
    }
}

/// One indexed file, directory or symlink, identified by its Published path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub published_path: String,
    pub kind: EntryKind,
    /// Files only; 0 for directories and symlinks.
    pub size: u64,
    /// Modified time in seconds since the Unix epoch.
    pub mtime: i64,
    /// Birth time in seconds since the Unix epoch, where the OS provides it.
    pub btime: Option<i64>,
    pub flags: EntryFlags,
}

/// Collects Entries (in any order) and serializes them into an Index.
#[derive(Default)]
pub struct IndexBuilder {
    /// Opaque Index version stored in the header.
    version: u64,
    /// ID of the Transform that fills the Folded-name column; none by default.
    transform_id: Option<String>,
    /// Entries with their Published path NFC-normalized.
    entries: Vec<Pending>,
    /// Folded names come from [`IndexBuilder::add_with_folded`], not from
    /// running the Transform.
    folded_supplied: bool,
}

/// An added Entry. Its path is NFC; the rare data (the spelling it was added
/// with, a supplied Folded name) sits behind one box, so the common case
/// costs a single word per Entry (the assertion below allows the padding of
/// 32-bit targets, and holds the old two-word layout as an upper bound).
struct Pending {
    entry: Entry,
    extra: Option<Box<PendingExtra>>,
}

#[derive(Default)]
struct PendingExtra {
    /// The path as added (minus trailing slashes), kept only when it differs
    /// from the NFC path.
    raw: Option<Box<str>>,
    /// The Folded name as supplied by [`IndexBuilder::add_with_folded`], when
    /// it differs from the name; `None` means the name itself.
    folded: Option<Box<str>>,
}

impl Pending {
    /// The spelling the Entry was added with.
    fn spelling(&self) -> &str {
        self.extra
            .as_ref()
            .and_then(|e| e.raw.as_deref())
            .unwrap_or(&self.entry.published_path)
    }
}

const _: () = assert!(size_of::<Pending>() <= size_of::<Entry>() + 2 * size_of::<usize>());

/// A serialized Index and what happened while building it.
#[derive(Debug)]
pub struct BuiltIndex {
    pub bytes: Vec<u8>,
    /// Entries dropped because their path, after NFC normalization, equals
    /// that of an earlier-added Entry with a differently spelled path.
    pub dropped_collisions: usize,
}

/// Why a set of Entries cannot be built into an Index.
#[derive(Debug, PartialEq, Eq)]
pub enum BuildError {
    /// The Entry's parent directory is not in the set (but one of its
    /// ancestors is).
    MissingParent { published_path: String },
    /// The same Published path was added more than once.
    DuplicatePath { published_path: String },
    /// The Transform ID is not compiled into this build.
    UnknownTransform { id: String },
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BuildError::MissingParent { published_path } => {
                write!(f, "parent directory of `{published_path}` is missing")
            }
            BuildError::DuplicatePath { published_path } => {
                write!(f, "`{published_path}` was added more than once")
            }
            BuildError::UnknownTransform { id } => {
                write!(f, "transform `{id}` is not compiled into this build")
            }
        }
    }
}

impl std::error::Error for BuildError {}

const MAGIC: &[u8; 4] = b"L64I";
const FORMAT_VERSION: u32 = 4;
/// The bytes of an Index file up to and including its Index version.
const VERSIONED_HEADER: usize = 4 + 4 + 8;

/// The Index version of an Index file, reading only its header, for telling
/// whether something stored beside it belongs to it. `None` for what is not
/// an Index of a format this build loads.
pub fn read_index_version(mut source: impl std::io::Read) -> Option<u64> {
    let mut header = [0; VERSIONED_HEADER];
    source.read_exact(&mut header).ok()?;
    let mut r = Reader(&header);
    if r.take(4).ok()? != MAGIC || r.u32().ok()? != FORMAT_VERSION {
        return None;
    }
    r.u64().ok()
}

/// Stored in the btime column for Entries without a birth time.
const NO_BTIME: i64 = i64::MIN;
const NO_PARENT: u32 = u32::MAX;

/// Strips trailing slashes, except for the filesystem root `/` itself.
pub(crate) fn normalise(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() && path.starts_with('/') {
        "/"
    } else {
        trimmed
    }
}

/// The segments of an absolute Published path (see `published_segments`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedSegments<'a> {
    /// Whether the path is a UNC path: it starts with `//` and a host.
    pub unc: bool,
    /// The segments; for a UNC path the first is the host.
    pub segments: Vec<&'a str>,
}

/// The segments of an absolute Published path, and whether it is a UNC path.
/// The path starts with `/`, or with exactly `//` and a host (`//host/share`,
/// ADR-0006). No segment may be empty, `.` or `..` (so `///x` and `//h//x`
/// give `None`), and the root `/` has no segments, so it gives `None` too.
/// The one place that decides this, for rule paths and the Server's content
/// paths alike.
pub fn published_segments(path: &str) -> Option<PublishedSegments<'_>> {
    let rest = path.strip_prefix('/')?;
    let (unc, rest) = match rest.strip_prefix('/') {
        Some(host_and_rest) => (true, host_and_rest),
        None => (false, rest),
    };
    let segments: Vec<&str> = rest.split('/').collect();
    let plain = segments
        .iter()
        .all(|s| !s.is_empty() && *s != "." && *s != "..");
    plain.then_some(PublishedSegments { unc, segments })
}

/// The canonical form of a Published path (ADR-0006 addendum): a Windows
/// path `C:\Users\x` or `c:/Users/x` becomes `/C:/Users/x` (forward slashes,
/// a leading `/` before an upper-case drive letter, like a file URI), and a
/// UNC path `\\host\share\d` becomes `//host/share/d`. Any other path is
/// returned unchanged. The drive letter of an already slash-led `/c:/x` is
/// upper-cased only on Windows: elsewhere it is a POSIX directory name.
pub fn canonical_published_path(path: &str) -> String {
    // a verbatim Scan path (`\\?\C:\x`, `\\?\UNC\h\s\x`) names the same file
    let unverbatim;
    let path = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        unverbatim = format!(r"\\{rest}");
        unverbatim.as_str()
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest
    } else {
        path
    };
    let b = path.as_bytes();
    let drive_at = |i: usize| {
        b.len() >= i + 2
            && b[i].is_ascii_alphabetic()
            && b[i + 1] == b':'
            && b.get(i + 2).is_none_or(|c| *c == b'/' || *c == b'\\')
    };
    let slashed = |s: &str| s.replace('\\', "/");
    if drive_at(0) {
        let rest = slashed(&path[2..]);
        format!("/{}:{rest}", b[0].to_ascii_uppercase() as char)
    } else if b.first() == Some(&b'/') && drive_at(1) {
        // a POSIX path may hold a backslash: only on Windows is it a separator
        let (drive, rest) = if cfg!(windows) {
            (b[1].to_ascii_uppercase(), slashed(&path[3..]))
        } else {
            (b[1], path[3..].to_string())
        };
        format!("/{}:{rest}", drive as char)
    } else if path.starts_with(r"\\") {
        slashed(path)
    } else {
        path.to_string()
    }
}

/// `path` without `prefix`, comparing ASCII case-insensitively on Windows
/// (paths there ignore case, ADR-0011) and exactly elsewhere.
pub(crate) fn strip_prefix_fold<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if cfg!(windows) {
        let head = path.get(..prefix.len())?;
        head.eq_ignore_ascii_case(prefix)
            .then(|| &path[prefix.len()..])
    } else {
        path.strip_prefix(prefix)
    }
}

/// The path's bytes as compared: ASCII-lowercased on Windows.
pub(crate) fn fold_bytes(path: &str) -> impl Iterator<Item = u8> + '_ {
    path.bytes().map(|b| {
        if cfg!(windows) {
            b.to_ascii_lowercase()
        } else {
            b
        }
    })
}

/// Orders paths segment by segment, so a directory is followed by everything
/// under it before its next sibling (`a`, `a/b`, `a-b`), which plain byte order
/// would not do (`-` sorts before `/`).
///
/// Equal to comparing `a.split('/')` with `b.split('/')`, but done on bytes: past
/// the common prefix, `/` (a segment end) sorts below every other byte, and a
/// path that is a prefix of the other sorts first.
pub(crate) fn path_order(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    // `/` is lowest; every other byte of valid UTF-8 is at most 0xF4, so +1 fits.
    let key = |c: u8| if c == b'/' { 0 } else { c + 1 };
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(i) => key(a[i]).cmp(&key(b[i])),
        None => a.len().cmp(&b.len()),
    }
}

/// The path of the directory that directly contains `path`, if it has one.
pub(crate) fn parent_path(path: &str) -> Option<&str> {
    let (head, _) = path.rsplit_once('/')?;
    Some(if head.is_empty() { "/" } else { head })
}

/// Whether Published paths `a` and `b` are the same path: ignoring ASCII case
/// on Windows, exactly elsewhere.
pub fn same_published_path(a: &str, b: &str) -> bool {
    fold_bytes(a).eq(fold_bytes(b))
}

/// Whether the subtree at the normalised Published path `root` holds `path`:
/// `path` is `root` or lies beneath it (case-insensitively on Windows).
pub fn published_subtree_holds(root: &str, path: &str) -> bool {
    root == "/" || same_published_path(root, path) || is_ancestor(root, path)
}

pub(crate) fn is_ancestor(ancestor: &str, path: &str) -> bool {
    path.len() > ancestor.len()
        && strip_prefix_fold(path, ancestor).is_some()
        && (ancestor.ends_with('/') || path.as_bytes()[ancestor.len()] == b'/')
}

pub(crate) fn last_segment(path: &str) -> &str {
    if path == "/" {
        path
    } else {
        path.rsplit('/').next().unwrap_or(path)
    }
}

impl IndexBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the opaque Index version stored in the header. 0 (the default)
    /// means "unversioned".
    /// Update picks a fresh one for every Index it writes.
    pub fn version(mut self, version: u64) -> Self {
        self.version = version;
        self
    }

    /// Fills the Folded-name column with the Transform of this ID (see
    /// [`crate::TransformPreset::id`]) and records the ID in the header.
    /// Building fails with [`BuildError::UnknownTransform`] if the ID is not
    /// compiled into this build.
    pub fn transform_id(mut self, id: impl Into<String>) -> Self {
        self.transform_id = Some(id.into());
        self
    }

    pub fn add(&mut self, mut entry: Entry) {
        let trimmed = normalise(&entry.published_path).len();
        entry.published_path.truncate(trimmed);
        let normalized = match nfc_cow(&entry.published_path) {
            Cow::Owned(n) => Some(n),
            Cow::Borrowed(_) => None,
        };
        let extra = normalized.map(|n| {
            Box::new(PendingExtra {
                raw: Some(std::mem::replace(&mut entry.published_path, n).into_boxed_str()),
                folded: None,
            })
        });
        self.entries.push(Pending { entry, extra });
    }

    /// Like [`IndexBuilder::add`], for an Index whose Folded names are given
    /// instead of computed (a Synced index that received them): `folded` is the
    /// Entry's Folded name as an earlier build stored it (the name's last
    /// segment, or the whole path of a Root), or `None` where it equals the
    /// name. If this is called at all, the Transform is not run and every Entry
    /// added with plain `add` counts as unchanged. Needs [`IndexBuilder::transform_id`].
    pub(crate) fn add_with_folded(&mut self, entry: Entry, folded: Option<String>) {
        debug_assert!(
            self.transform_id.is_some(),
            "Folded names need a Transform ID"
        );
        self.folded_supplied = true;
        self.add(entry);
        if let Some(folded) = folded
            && let Some(last) = self.entries.last_mut()
        {
            last.extra.get_or_insert_with(Default::default).folded = Some(folded.into_boxed_str());
        }
    }

    /// Sorts into stable path order (depth-first, by name) and serializes.
    ///
    /// Every Entry that has an ancestor in the set must also have its direct
    /// parent in the set; Entries without any ancestor are Roots.
    ///
    /// Paths that are equal only after NFC normalization (NFC and NFD
    /// spellings side by side) keep the first Entry added and drop the rest;
    /// see [`IndexBuilder::build_report`]. Exactly identical paths are an error.
    pub fn build(self) -> Result<Vec<u8>, BuildError> {
        self.build_report().map(|b| b.bytes)
    }

    /// Like [`IndexBuilder::build`], also reporting dropped NFC collisions.
    pub fn build_report(mut self) -> Result<BuiltIndex, BuildError> {
        if let Some(id) = &self.transform_id
            && transform::transform_for_id(id).is_none()
        {
            return Err(BuildError::UnknownTransform { id: id.clone() });
        }
        let mut entries = std::mem::take(&mut self.entries);
        // Stable sort: among equal paths, the first-added Entry comes first.
        let by_path =
            |a: &Pending, b: &Pending| path_order(&a.entry.published_path, &b.entry.published_path);
        #[cfg(feature = "native")]
        {
            use rayon::slice::ParallelSliceMut;
            entries.par_sort_by(by_path);
        }
        #[cfg(not(feature = "native"))]
        entries.sort_by(by_path);

        // Drop later spellings of an NFC-equal path, compacting in place.
        let mut dropped_collisions = 0;
        let mut kept = 0;
        // Spellings dropped from the current group of NFC-equal paths.
        let mut group_dropped: Vec<String> = Vec::new();
        for i in 0..entries.len() {
            if kept > 0 && entries[kept - 1].entry.published_path == entries[i].entry.published_path
            {
                let spelling = entries[i].spelling();
                if spelling == entries[kept - 1].spelling()
                    || group_dropped.iter().any(|s| s == spelling)
                {
                    return Err(BuildError::DuplicatePath {
                        published_path: spelling.to_string(),
                    });
                }
                group_dropped.push(spelling.to_string());
                dropped_collisions += 1;
                continue;
            }
            group_dropped.clear();
            entries.swap(kept, i);
            kept += 1;
        }
        entries.truncate(kept);
        let n = entries.len();

        // Parents and name offsets; the names themselves are written straight
        // into the output below.
        let mut parents = Vec::with_capacity(n);
        let mut offsets: Vec<u32> = Vec::with_capacity(n + 1);
        let mut names_len = 0usize;
        // Stack of (position, path) of the current chain of ancestors.
        let mut stack: Vec<(u32, &str)> = Vec::new();
        for (pos, p) in entries.iter().enumerate() {
            let path = p.entry.published_path.as_str();
            while stack.last().is_some_and(|&(_, p)| !is_ancestor(p, path)) {
                stack.pop();
            }
            offsets.push(names_len as u32);
            match stack.last() {
                Some(&(ppos, p)) => {
                    if parent_path(path) != Some(p) {
                        return Err(BuildError::MissingParent {
                            published_path: path.to_string(),
                        });
                    }
                    parents.push(ppos);
                    names_len += last_segment(path).len();
                }
                None => {
                    parents.push(NO_PARENT);
                    // Roots store their full Published path.
                    names_len += path.len();
                }
            }
            if p.entry.kind == EntryKind::Dir {
                stack.push((pos as u32, path));
            }
        }
        offsets.push(names_len as u32);

        let id = self.transform_id.as_deref().unwrap_or("").as_bytes();
        let mut out = Vec::with_capacity(
            4 + 4 + 8 + 2 + id.len() + 4 // header
                + n * (4 + 1 + 8 + 8 + 8 + 1) // columns
                + (n + 1) * 4 + names_len // name offsets and names
                // Folded names are about as long as the names.
                + if self.transform_id.is_some() { (n + 1) * 4 + names_len } else { 0 },
        );
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&(id.len() as u16).to_le_bytes());
        out.extend_from_slice(id);
        out.extend_from_slice(&(n as u32).to_le_bytes());
        for p in &parents {
            out.extend_from_slice(&p.to_le_bytes());
        }
        out.extend(entries.iter().map(|p| p.entry.kind.to_byte()));
        for p in &entries {
            out.extend_from_slice(&p.entry.size.to_le_bytes());
        }
        for p in &entries {
            out.extend_from_slice(&p.entry.mtime.to_le_bytes());
        }
        for p in &entries {
            out.extend_from_slice(&p.entry.btime.unwrap_or(NO_BTIME).to_le_bytes());
        }
        out.extend(entries.iter().map(|p| p.entry.flags.to_byte()));
        for o in &offsets {
            out.extend_from_slice(&o.to_le_bytes());
        }
        let names_start = out.len();
        for (p, &parent) in entries.iter().zip(&parents) {
            let path = p.entry.published_path.as_str();
            let name = if parent == NO_PARENT {
                path
            } else {
                last_segment(path)
            };
            out.extend_from_slice(name.as_bytes());
        }
        let supplied: Option<Vec<Option<Box<str>>>> = self.folded_supplied.then(|| {
            entries
                .iter_mut()
                .map(|p| p.extra.as_mut().and_then(|e| e.folded.take()))
                .collect()
        });
        // The paths are no longer needed.
        drop(entries);
        drop(parents);
        if let Some(id) = &self.transform_id {
            // Folded names mirror the name column (a Root's is its whole path),
            // with their own offsets: the Transform can change lengths. They are
            // written straight into `out`, after the names they are read from.
            let names_end = out.len();
            if let Some(supplied) = supplied {
                let mut folded_offsets = Vec::with_capacity(n + 1);
                let mut blob = String::new();
                let all_names = utf8(&out[names_start..names_end]);
                for (i, folded) in supplied.iter().enumerate() {
                    folded_offsets.push(blob.len() as u32);
                    let name = &all_names[offsets[i] as usize..offsets[i + 1] as usize];
                    blob.push_str(folded.as_deref().unwrap_or(name));
                }
                folded_offsets.push(blob.len() as u32);
                for o in &folded_offsets {
                    out.extend_from_slice(&o.to_le_bytes());
                }
                out.extend_from_slice(blob.as_bytes());
                return Ok(BuiltIndex {
                    bytes: out,
                    dropped_collisions,
                });
            }
            let plan = NamePlan::new(
                utf8(&out[names_start..names_end]),
                &offsets,
                || transform::transform_for_id(id).expect("transform is known"),
                |t, name, side| match transform::folded(&**t, name) {
                    // Unchanged, whether or not the Transform could be skipped.
                    Cow::Borrowed(_) => false,
                    Cow::Owned(folded) if folded == name => false,
                    Cow::Owned(folded) => {
                        side.push_str(&folded);
                        true
                    }
                },
            );
            for o in &plan.offsets {
                out.extend_from_slice(&o.to_le_bytes());
            }
            let folded_start = out.len();
            out.reserve_exact(plan.total());
            out.resize(folded_start + plan.total(), 0);
            let (head, tail) = out.split_at_mut(folded_start);
            plan.write(utf8(&head[names_start..names_end]), &offsets, |_| {}, tail);
        }
        Ok(BuiltIndex {
            bytes: out,
            dropped_collisions,
        })
    }
}

fn utf8(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("names are built from str")
}

/// The bytes are not a valid Index.
#[derive(Debug, PartialEq, Eq)]
pub struct LoadError(&'static str);

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid index: {}", self.0)
    }
}

impl std::error::Error for LoadError {}

/// Where an Index's Folder size totals came from when it was loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TotalsSource {
    Cached,
    Derived,
}

/// The result of loading an Index.
struct Loaded {
    index: Index,
    /// Only the native totals cache reads it.
    #[cfg_attr(not(feature = "native"), expect(dead_code))]
    totals: TotalsSource,
}

/// A loaded Index. Entries are held in stable path order.
pub struct Index {
    version: u64,
    parents: Vec<u32>,
    kinds: Vec<EntryKind>,
    sizes: Vec<u64>,
    mtimes: Vec<i64>,
    btimes: Vec<i64>,
    flags: Vec<EntryFlags>,
    offsets: Vec<u32>,
    names: String,
    /// Derived at load, never serialized: `names` after NFC + Unicode case
    /// folding, with its own offsets (folding can change byte lengths).
    case_folded_names: String,
    case_folded_offsets: Vec<u32>,
    /// Derived at load, never serialized: for each directory, the sum of file
    /// sizes beneath it and the number of Entries beneath it. Non-directories
    /// have none.
    folder_totals: FolderTotalsByDir,
    /// The Transform the Index was built with (from its header, not the
    /// config), and its Folded names. Both are `None` without a Transform.
    transform_id: Option<String>,
    folded: Option<FoldedColumn>,
    /// The name of the Database this Index belongs to, reported on its Hits.
    /// Not part of the stored format: the caller that opens the Index knows it.
    database: Option<String>,
    /// The Source this Index came from when it is not a local Database (a
    /// Synced index); `None` for local ones, which `source:local` selects.
    source: Option<crate::search_window::SourceId>,
}

/// The Folded-name column in both comparison forms: as stored, and (derived
/// at load, like the case-folded names) NFC + case folded, each with its own
/// offsets.
struct FoldedColumn {
    names: String,
    offsets: Vec<u32>,
    case_folded_names: String,
    case_folded_offsets: Vec<u32>,
    /// Per Entry: whether the Folded name differs from the name.
    differs: Vec<bool>,
}

/// Whether `offsets` are non-decreasing, end at `names.len()` and all fall on
/// char boundaries of `names`.
fn valid_offsets(offsets: &[u32], names: &str) -> bool {
    offsets.windows(2).all(|w| w[0] <= w[1])
        && offsets.last().is_some_and(|&l| l as usize == names.len())
        && offsets.iter().all(|&o| names.is_char_boundary(o as usize))
}

/// The output of one Folder size pass; opaque, for the benchmarks only.
#[doc(hidden)]
pub struct FolderSizePass(#[allow(dead_code)] FolderTotalsByDir);

/// Derived totals for one directory: its Folder size and Entry count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderTotals {
    /// Apparent size of every Entry beneath the directory.
    pub size: u64,
    /// Entries beneath the directory at any depth, not counting itself.
    pub entry_count: u64,
}

/// Totals for the directories only, in path order, with a rank index from an
/// Entry position to its directory's slot. About 1 Entry in 40 is a directory
/// and a file's totals are always zero, so this is a few MB where a
/// per-Entry vector is 16 bytes per Entry (160 MB at 10M Entries, which
/// costs more to allocate and fault in than the pass itself; see
/// docs/benchmarks.md).
pub(crate) struct FolderTotalsByDir {
    totals: Vec<FolderTotals>,
    /// One bit per Entry: whether it is a directory.
    bits: Vec<u64>,
    /// Per 64 Entries: the number of directories before them.
    before: Vec<u32>,
}

impl FolderTotalsByDir {
    /// The rank index for `kinds`, with every directory's totals zero.
    fn new(kinds: &[EntryKind]) -> FolderTotalsByDir {
        let mut bits = vec![0u64; kinds.len().div_ceil(64)];
        let mut before = Vec::with_capacity(bits.len());
        let mut dirs = 0u32;
        for (w, chunk) in kinds.chunks(64).enumerate() {
            before.push(dirs);
            // Whole 8-Entry groups: a byte per Entry, gathered into one byte.
            let mut word = 0u64;
            for (g, eight) in chunk.chunks(8).enumerate() {
                let mut byte = 0u8;
                for (b, &k) in eight.iter().enumerate() {
                    byte |= u8::from(k == EntryKind::Dir) << b;
                }
                word |= u64::from(byte) << (g * 8);
            }
            bits[w] = word;
            dirs += word.count_ones();
        }
        FolderTotalsByDir {
            totals: vec![FolderTotals::default(); dirs as usize],
            bits,
            before,
        }
    }

    /// The same index over `totals` already derived or cached, one row per
    /// directory; `None` if the row count does not match `kinds`.
    fn with_totals(kinds: &[EntryKind], totals: Vec<FolderTotals>) -> Option<FolderTotalsByDir> {
        let mut d = FolderTotalsByDir::new(kinds);
        (d.totals.len() == totals.len()).then(|| {
            d.totals = totals;
            d
        })
    }

    /// The slot of the directory at Entry position `i`; `i` must be a directory.
    fn slot(&self, i: usize) -> usize {
        let below = self.bits[i / 64] & ((1u64 << (i % 64)) - 1);
        self.before[i / 64] as usize + below.count_ones() as usize
    }

    /// Adds `size` and `count` to the totals of the directory at position `p`.
    fn add_to(
        &mut self,
        p: u32,
        size: u64,
        count: u64,
        overflow: impl Fn() -> LoadError,
    ) -> Result<(), LoadError> {
        let slot = self.slot(p as usize);
        let t = &mut self.totals[slot];
        t.size = t.size.checked_add(size).ok_or_else(&overflow)?;
        t.entry_count = t.entry_count.checked_add(count).ok_or_else(&overflow)?;
        Ok(())
    }

    /// The totals of the directory at Entry position `i`; `i` must be a directory.
    pub(crate) fn of_dir(&self, i: usize) -> FolderTotals {
        self.totals[self.slot(i)]
    }

    fn len(&self) -> usize {
        self.totals.len()
    }

    /// Heap bytes held: the totals and the rank index.
    fn heap_bytes(&self) -> usize {
        self.totals.len() * size_of::<FolderTotals>()
            + self.bits.len() * size_of::<u64>()
            + self.before.len() * size_of::<u32>()
    }

    /// The per-directory rows, in path order.
    #[cfg(feature = "native")]
    fn rows(&self) -> &[FolderTotals] {
        &self.totals
    }
}

/// One backwards pass in path order: every parent precedes its children, so
/// by the time an Entry is visited its own totals are final and can be added
/// to its parent. Symlinks and directories contribute no size of their own.
/// Every parent is a directory (checked on load).
fn derive_folder_totals(
    parents: &[u32],
    kinds: &[EntryKind],
    sizes: &[u64],
) -> Result<FolderTotalsByDir, LoadError> {
    let overflow = || LoadError("folder size overflow");
    let mut out = FolderTotalsByDir::new(kinds);
    // Slot of the next directory to be visited, counting down.
    let mut next_slot = out.len();
    // Siblings are adjacent in path order, so consecutive Entries mostly
    // share a parent: their contributions are summed in registers and added
    // to the parent's totals once per run (the sums only grow, so an overflow
    // of a partial sum is an overflow of the total).
    let mut run_parent = NO_PARENT;
    let mut run_size = 0u64;
    let mut run_count = 0u64;
    for i in (0..kinds.len()).rev() {
        let (own, child_count) = match kinds[i] {
            EntryKind::File => (sizes[i], 0),
            EntryKind::Dir => {
                if run_parent == i as u32 {
                    out.add_to(run_parent, run_size, run_count, overflow)?;
                    (run_parent, run_size, run_count) = (NO_PARENT, 0, 0);
                }
                next_slot -= 1;
                let t = out.totals[next_slot];
                (t.size, t.entry_count)
            }
            EntryKind::Link => (0, 0),
        };
        let p = parents[i];
        if p == NO_PARENT {
            continue;
        }
        if p != run_parent {
            if run_parent != NO_PARENT {
                out.add_to(run_parent, run_size, run_count, overflow)?;
            }
            (run_parent, run_size, run_count) = (p, 0, 0);
        }
        run_size = run_size.checked_add(own).ok_or_else(overflow)?;
        run_count = run_count
            .checked_add(1)
            .and_then(|c| c.checked_add(child_count))
            .ok_or_else(overflow)?;
    }
    if run_parent != NO_PARENT {
        out.add_to(run_parent, run_size, run_count, overflow)?;
    }
    Ok(out)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], LoadError> {
        if self.0.len() < n {
            return Err(LoadError("truncated"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }

    fn u16(&mut self) -> Result<u16, LoadError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, LoadError> {
        Ok(self.u32_column(1)?[0])
    }

    fn u64(&mut self) -> Result<u64, LoadError> {
        Ok(self.u64_column(1)?[0])
    }

    fn column<const W: usize, T>(
        &mut self,
        n: usize,
        f: impl Fn([u8; W]) -> T,
    ) -> Result<Vec<T>, LoadError> {
        let len = n.checked_mul(W).ok_or(LoadError("too large"))?;
        let (chunks, rest) = self.take(len)?.as_chunks::<W>();
        debug_assert!(rest.is_empty());
        Ok(chunks.iter().map(|&b| f(b)).collect())
    }

    fn u32_column(&mut self, n: usize) -> Result<Vec<u32>, LoadError> {
        self.column(n, u32::from_le_bytes)
    }

    fn u64_column(&mut self, n: usize) -> Result<Vec<u64>, LoadError> {
        self.column(n, u64::from_le_bytes)
    }

    fn i64_column(&mut self, n: usize) -> Result<Vec<i64>, LoadError> {
        self.column(n, i64::from_le_bytes)
    }

    fn flags_column(&mut self, n: usize) -> Result<Vec<EntryFlags>, LoadError> {
        self.take(n)?
            .iter()
            .map(|&b| EntryFlags::from_byte(b))
            .collect::<Option<Vec<_>>>()
            .ok_or(LoadError("bad entry flags"))
    }

    fn kind_column(&mut self, n: usize) -> Result<Vec<EntryKind>, LoadError> {
        self.take(n)?
            .iter()
            .map(|&b| EntryKind::from_byte(b))
            .collect::<Option<Vec<_>>>()
            .ok_or(LoadError("bad entry type"))
    }
}

/// How many names one task maps at a time.
const NAME_CHUNK: usize = 8192;

/// Maps `f` over `items`, on all threads on native, keeping the order.
fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    #[cfg(feature = "native")]
    {
        use rayon::prelude::*;
        items.par_iter().map(f).collect()
    }
    #[cfg(not(feature = "native"))]
    items.iter().map(f).collect()
}

/// Runs `f` on every item, on all threads on native.
fn par_for_each<T: Send>(items: Vec<T>, f: impl Fn(T) + Sync + Send) {
    #[cfg(feature = "native")]
    {
        use rayon::prelude::*;
        items.into_par_iter().for_each(f);
    }
    #[cfg(not(feature = "native"))]
    items.into_iter().for_each(f);
}

/// One chunk of names mapped by [`NamePlan`]: the output of the names that are not
/// plainly copied, and where they are.
struct ChunkPlan {
    /// The names `first..first + len` of the column.
    first: usize,
    len: usize,
    /// Their outputs, back to back, for the names listed in `special`.
    side: String,
    /// Per special name: its index within the chunk and the end of its output in `side`.
    special: Vec<(u32, u32)>,
}

/// A column of names mapped one by one into another column (case folding,
/// a Transform), planned first and written after, so that the result is built
/// in one buffer sized once: a name whose output has the length of the name
/// (ASCII, the usual) is copied straight into place, and only the other names
/// go through a side string. Chunks run on all threads on native.
struct NamePlan {
    chunks: Vec<ChunkPlan>,
    /// Offsets of the mapped column: one per name, then the total length.
    offsets: Vec<u32>,
}

impl NamePlan {
    /// `map` is called per name with a state made by `init` once per chunk (a
    /// Transform is not `Send`, so each thread makes its own). It returns `false`
    /// when the output is the plain copy of the name (`copy` then adjusts it in
    /// [`NamePlan::write`]), or `true` after appending the output to the string it is given.
    fn new<S>(
        names: &str,
        offsets: &[u32],
        init: impl Fn() -> S + Sync + Send,
        map: impl Fn(&mut S, &str, &mut String) -> bool + Sync + Send,
    ) -> NamePlan {
        let count = offsets.len().saturating_sub(1);
        let starts: Vec<usize> = (0..count).step_by(NAME_CHUNK).collect();
        let parts = par_map(&starts, |&first| {
            let len = NAME_CHUNK.min(count - first);
            let mut state = init();
            let mut side = String::new();
            let mut special = Vec::new();
            let mut lens = Vec::with_capacity(len);
            for k in 0..len {
                let name = &names[offsets[first + k] as usize..offsets[first + k + 1] as usize];
                let before = side.len();
                if map(&mut state, name, &mut side) {
                    special.push((k as u32, side.len() as u32));
                    lens.push((side.len() - before) as u32);
                } else {
                    lens.push(name.len() as u32);
                }
            }
            (
                ChunkPlan {
                    first,
                    len,
                    side,
                    special,
                },
                lens,
            )
        });
        let mut out_offsets = Vec::with_capacity(count + 1);
        let mut total = 0u32;
        let mut chunks = Vec::with_capacity(parts.len());
        for (chunk, lens) in parts {
            for l in lens {
                out_offsets.push(total);
                total = total
                    .checked_add(l)
                    .expect("a column of names is limited to 4 GiB");
            }
            chunks.push(chunk);
        }
        out_offsets.push(total);
        NamePlan {
            chunks,
            offsets: out_offsets,
        }
    }

    /// Length of the mapped column.
    fn total(&self) -> usize {
        self.offsets.last().copied().unwrap_or(0) as usize
    }

    /// Writes the mapped column into `dest` (`total()` bytes). `names` and
    /// `offsets` are those given to [`NamePlan::new`]; `copy` is applied to every
    /// name that `map` left as a plain copy.
    fn write(
        &self,
        names: &str,
        offsets: &[u32],
        copy: impl Fn(&mut [u8]) + Sync + Send,
        dest: &mut [u8],
    ) {
        debug_assert_eq!(offsets.len(), self.offsets.len());
        debug_assert_eq!(dest.len(), self.total());
        let mut rest = dest;
        let mut jobs = Vec::with_capacity(self.chunks.len());
        for chunk in &self.chunks {
            let bytes =
                (self.offsets[chunk.first + chunk.len] - self.offsets[chunk.first]) as usize;
            let (head, tail) = rest.split_at_mut(bytes);
            jobs.push((chunk, head));
            rest = tail;
        }
        par_for_each(jobs, |(chunk, mut dest)| {
            let mut specials = chunk.special.iter().peekable();
            let mut side_start = 0;
            for k in 0..chunk.len {
                let i = chunk.first + k;
                let len = (self.offsets[i + 1] - self.offsets[i]) as usize;
                let (out, tail) = std::mem::take(&mut dest).split_at_mut(len);
                dest = tail;
                if let Some(&(_, end)) = specials.next_if(|&&(at, _)| at as usize == k) {
                    out.copy_from_slice(&chunk.side.as_bytes()[side_start..end as usize]);
                    side_start = end as usize;
                } else {
                    out.copy_from_slice(
                        &names.as_bytes()[offsets[i] as usize..offsets[i + 1] as usize],
                    );
                    copy(out);
                }
            }
        });
    }
}

/// Case-folds every name of a column (see [`case_fold`]): the folded names as one
/// blob, and their offsets (folding can change byte lengths). `offsets` must be valid
/// for `names`.
fn case_fold_column(names: &str, offsets: &[u32]) -> (String, Vec<u32>) {
    let plan = NamePlan::new(
        names,
        offsets,
        || (),
        |_, name, side| {
            // ASCII is the plain copy, lowercased by `write`.
            !name.is_ascii() && {
                case_fold_into(side, name);
                true
            }
        },
    );
    let mut out = vec![0; plan.total()];
    plan.write(names, offsets, <[u8]>::make_ascii_lowercase, &mut out);
    let folded = String::from_utf8(out).expect("folded names are built from str");
    (folded, plan.offsets)
}

impl FoldedColumn {
    fn new(
        names: String,
        offsets: Vec<u32>,
        original: &str,
        original_offsets: &[u32],
    ) -> FoldedColumn {
        let (case_folded_names, case_folded_offsets) = case_fold_column(&names, &offsets);
        let differs = (0..offsets.len() - 1)
            .map(|i| {
                let range = |o: &[u32]| o[i] as usize..o[i + 1] as usize;
                names[range(&offsets)] != original[range(original_offsets)]
            })
            .collect();
        FoldedColumn {
            differs,
            names,
            offsets,
            case_folded_names,
            case_folded_offsets,
        }
    }
}

impl Index {
    pub fn load(bytes: impl AsRef<[u8]>) -> Result<Index, LoadError> {
        Index::load_with(bytes.as_ref(), |_, _| None).map(|l| l.index)
    }

    /// Loads an Index, using `cached_totals(version, kinds)` instead of the
    /// derivation pass when it returns the totals for exactly that Index.
    /// Reports where the totals came from.
    fn load_with(
        bytes: &[u8],
        cached_totals: impl FnOnce(u64, &[EntryKind]) -> Option<Vec<FolderTotals>>,
    ) -> Result<Loaded, LoadError> {
        let mut r = Reader(bytes);
        if r.take(4)? != MAGIC {
            return Err(LoadError("bad magic"));
        }
        if r.u32()? != FORMAT_VERSION {
            return Err(LoadError("unsupported format version"));
        }
        let version = r.u64()?;
        let id_len = r.u16()? as usize;
        let transform_id = std::str::from_utf8(r.take(id_len)?)
            .map_err(|_| LoadError("transform id not utf-8"))?
            .to_string();
        // The ID may be one this build does not have (a Synced Index from
        // another build): the Index still loads, and the Transform is only
        // built, lazily, when a search needs it.
        let transform_id = Some(transform_id).filter(|id| !id.is_empty());
        let n = r.u32()? as usize;
        let parents = r.u32_column(n)?;
        let kinds = r.kind_column(n)?;
        let sizes = r.u64_column(n)?;
        let mtimes = r.i64_column(n)?;
        let btimes = r.i64_column(n)?;
        let flags = r.flags_column(n)?;
        let offsets = r.u32_column(n + 1)?;
        let names_len = offsets.last().copied().unwrap_or(0) as usize;
        let names = String::from_utf8(r.take(names_len)?.to_vec())
            .map_err(|_| LoadError("names not utf-8"))?;
        let folded = if transform_id.is_some() {
            let folded_offsets = r.u32_column(n + 1)?;
            let folded_names =
                String::from_utf8(r.0.to_vec()).map_err(|_| LoadError("folded names not utf-8"))?;
            if !valid_offsets(&folded_offsets, &folded_names) {
                return Err(LoadError("inconsistent columns"));
            }
            Some(FoldedColumn::new(
                folded_names,
                folded_offsets,
                &names,
                &offsets,
            ))
        } else if !r.0.is_empty() {
            return Err(LoadError("trailing bytes"));
        } else {
            None
        };
        let offsets_ok = valid_offsets(&offsets, &names);
        let valid_parents = parents.iter().enumerate().all(|(i, &p)| {
            p == NO_PARENT || ((p as usize) < i && kinds[p as usize] == EntryKind::Dir)
        });
        if !offsets_ok || !valid_parents {
            return Err(LoadError("inconsistent columns"));
        }
        let cached =
            cached_totals(version, &kinds).and_then(|t| FolderTotalsByDir::with_totals(&kinds, t));
        let (folder_totals, totals) = match cached {
            Some(t) => (t, TotalsSource::Cached),
            None => (
                derive_folder_totals(&parents, &kinds, &sizes)?,
                TotalsSource::Derived,
            ),
        };
        let (case_folded_names, case_folded_offsets) = case_fold_column(&names, &offsets);
        let index = Index {
            version,
            parents,
            kinds,
            sizes,
            mtimes,
            btimes,
            flags,
            offsets,
            names,
            case_folded_names,
            case_folded_offsets,
            folder_totals,
            transform_id,
            folded,
            database: None,
            source: None,
        };
        Ok(Loaded { index, totals })
    }

    /// Tags this Index with its Database's name, which its Hits then carry.
    pub fn with_database(mut self, name: impl Into<String>) -> Index {
        self.database = Some(name.into());
        self
    }

    /// Tags this Index as a remote Source (a Synced index), which `source:`
    /// selects by id.
    pub fn with_source(mut self, id: crate::search_window::SourceId) -> Index {
        self.source = Some(id);
        self
    }

    /// The Source id set by [`Index::with_source`]; `None` for a local Database.
    pub fn source(&self) -> Option<&crate::search_window::SourceId> {
        self.source.as_ref()
    }

    /// The Database name set by [`Index::with_database`].
    pub fn database(&self) -> Option<&str> {
        self.database.as_deref()
    }

    /// The ID of the Transform the Index was built with, which Query terms are
    /// transformed by (whatever the config says now). `None` without one.
    pub fn transform_id(&self) -> Option<&str> {
        self.transform_id.as_deref()
    }

    /// The Index's Transform (cached per thread, see [`transform::transform_for_id`]).
    pub(crate) fn transform(&self) -> Option<Rc<dyn Transform>> {
        self.transform_id
            .as_deref()
            .and_then(transform::transform_for_id)
    }

    /// The Folded name (last segment) of Entry `i`, as stored.
    pub(crate) fn folded_name(&self, i: usize) -> Option<&str> {
        let f = self.folded.as_ref()?;
        Some(last_segment(
            &f.names[f.offsets[i] as usize..f.offsets[i + 1] as usize],
        ))
    }

    /// The Folded name of Entry `i` as stored (the whole path of a Root), when it
    /// differs from the name.
    pub(crate) fn folded_stored_if_differs(&self, i: usize) -> Option<&str> {
        let f = self.folded.as_ref()?;
        f.differs[i].then(|| &f.names[f.offsets[i] as usize..f.offsets[i + 1] as usize])
    }

    /// Whether Entry `i` has a Folded name that differs from its name.
    pub(crate) fn folded_differs(&self, i: usize) -> bool {
        self.folded.as_ref().is_some_and(|f| f.differs[i])
    }

    /// The Folded name, NFC and case-folded.
    pub(crate) fn case_folded_folded_name(&self, i: usize) -> Option<&str> {
        let f = self.folded.as_ref()?;
        Some(last_segment(
            &f.case_folded_names
                [f.case_folded_offsets[i] as usize..f.case_folded_offsets[i + 1] as usize],
        ))
    }

    /// The name column as one blob (exact, or NFC + case-folded) with its
    /// offsets. A Root's slot holds its whole Published path.
    pub(crate) fn name_blob(&self, sensitive: bool) -> (&str, &[u32]) {
        if sensitive {
            (&self.names, &self.offsets)
        } else {
            (&self.case_folded_names, &self.case_folded_offsets)
        }
    }

    /// [`Index::name_blob`] for the Folded-name column; `None` without a Transform.
    pub(crate) fn folded_blob(&self, sensitive: bool) -> Option<(&str, &[u32])> {
        let f = self.folded.as_ref()?;
        Some(if sensitive {
            (&f.names, &f.offsets)
        } else {
            (&f.case_folded_names, &f.case_folded_offsets)
        })
    }

    /// Whether the Index has a Folded-name column (it was built with a
    /// Transform and its Folded names).
    pub fn has_folded_names(&self) -> bool {
        self.folded.is_some()
    }

    /// The opaque Index version written by the Update that produced this Index.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn len(&self) -> usize {
        self.kinds.len()
    }

    /// Approximate bytes of heap this Index holds (its columns and derived
    /// name forms), for sizing caches of Indexes. Not exact: allocator
    /// overhead and unused capacity are left out.
    pub fn heap_size(&self) -> usize {
        use std::mem::size_of;
        let folded = self.folded.as_ref().map_or(0, |f| {
            f.names.len()
                + f.case_folded_names.len()
                + (f.offsets.len() + f.case_folded_offsets.len()) * size_of::<u32>()
                + f.differs.len()
        });
        self.parents.len() * size_of::<u32>()
            + self.kinds.len() * size_of::<EntryKind>()
            + self.sizes.len() * size_of::<u64>()
            + (self.mtimes.len() + self.btimes.len()) * size_of::<i64>()
            + self.flags.len() * size_of::<EntryFlags>()
            + (self.offsets.len() + self.case_folded_offsets.len()) * size_of::<u32>()
            + self.names.len()
            + self.case_folded_names.len()
            + self.folder_totals.heap_bytes()
            + folded
    }

    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    pub(crate) fn kind(&self, i: usize) -> EntryKind {
        self.kinds[i]
    }

    /// The name column value: a child's last segment, but a Root's full
    /// Published path.
    fn stored_name_or_root_path(&self, i: usize) -> &str {
        &self.names[self.offsets[i] as usize..self.offsets[i + 1] as usize]
    }

    /// The last path segment (`/` for the filesystem root).
    pub(crate) fn name(&self, i: usize) -> &str {
        let stored = self.stored_name_or_root_path(i);
        // Only a Root stores a path; every other stored name is one segment.
        if self.parents[i] == NO_PARENT {
            last_segment(stored)
        } else {
            stored
        }
    }

    fn stored_case_folded(&self, i: usize) -> &str {
        &self.case_folded_names
            [self.case_folded_offsets[i] as usize..self.case_folded_offsets[i + 1] as usize]
    }

    /// The case-folded name (see [`crate::text::case_fold`]).
    pub(crate) fn case_folded_name(&self, i: usize) -> &str {
        let stored = self.stored_case_folded(i);
        if self.parents[i] == NO_PARENT {
            last_segment(stored)
        } else {
            stored
        }
    }

    /// The path of Entry `i` built from `stored` segments, Root first, joined
    /// by `/` (none is added when the path so far already ends with one, as
    /// with a Root of `/`). The ancestors are collected once, then the
    /// result is written into one pre-sized `String`.
    fn join_path<'a>(&'a self, i: usize, stored: fn(&'a Index, usize) -> &'a str) -> String {
        let mut chain = Vec::with_capacity(16);
        let mut total = 0;
        let mut node = i;
        loop {
            chain.push(node);
            total += stored(self, node).len() + 1;
            match self.parents[node] {
                NO_PARENT => break,
                p => node = p as usize,
            }
        }
        let mut out = String::with_capacity(total);
        for (depth, &node) in chain.iter().rev().enumerate() {
            if depth > 0 && !out.ends_with('/') {
                out.push('/');
            }
            out.push_str(stored(self, node));
        }
        out
    }

    pub(crate) fn published_path(&self, i: usize) -> String {
        self.join_path(i, Index::stored_name_or_root_path)
    }

    /// The Published path, case-folded.
    pub(crate) fn case_folded_path(&self, i: usize) -> String {
        self.join_path(i, Index::stored_case_folded)
    }

    fn parent(&self, i: usize) -> Option<usize> {
        Some(self.parents[i])
            .filter(|&p| p != NO_PARENT)
            .map(|p| p as usize)
    }

    /// Orders two Entries by case-folded Published path, segment by segment
    /// (the same shape as the Index's own path order), without building
    /// either path: ancestors are walked through the folded name column.
    pub(crate) fn compare_folded_paths(&self, a: usize, b: usize) -> std::cmp::Ordering {
        use std::cmp::Ordering::Equal;
        let depth = |mut i: usize| {
            let mut d = 0;
            while let Some(p) = self.parent(i) {
                i = p;
                d += 1;
            }
            d
        };
        let (depth_a, depth_b) = (depth(a), depth(b));
        let (mut x, mut y) = (a, b);
        for _ in depth_b..depth_a {
            x = self.parents[x] as usize;
        }
        for _ in depth_a..depth_b {
            y = self.parents[y] as usize;
        }
        // The segment pair closest to the root that differs decides.
        let mut decided = Equal;
        while x != y {
            let (sx, sy) = (self.stored_case_folded(x), self.stored_case_folded(y));
            // A Root's stored name is its whole Published path.
            let order = if self.parent(x).is_none() && self.parent(y).is_none() {
                path_order(sx, sy)
            } else {
                sx.cmp(sy)
            };
            if order != Equal {
                decided = order;
            }
            match (self.parent(x), self.parent(y)) {
                (Some(px), Some(py)) => (x, y) = (px, py),
                _ => break,
            }
        }
        // Equal so far: an ancestor precedes its descendants.
        decided.then(depth_a.cmp(&depth_b))
    }

    pub(crate) fn mtime(&self, i: usize) -> i64 {
        self.mtimes[i]
    }

    /// Birth time, where the OS provided one.
    pub(crate) fn btime(&self, i: usize) -> Option<i64> {
        Some(self.btimes[i]).filter(|&b| b != NO_BTIME)
    }

    pub(crate) fn size(&self, i: usize) -> u64 {
        self.sizes[i]
    }

    /// Re-runs the Folder size pass over this Index's columns, exactly the
    /// work a load does, and returns its totals untouched. Only for the
    /// benchmarks (`docs/benchmarks.md`), which time the pass alone, natively
    /// and under wasm32; they drop the result outside the timed region.
    #[doc(hidden)]
    pub fn folder_size_pass_for_bench(&self) -> Result<FolderSizePass, LoadError> {
        derive_folder_totals(&self.parents, &self.kinds, &self.sizes).map(FolderSizePass)
    }

    /// Derived `FolderTotals` for a directory; `None` otherwise.
    pub(crate) fn folder_totals(&self, i: usize) -> Option<FolderTotals> {
        (self.kinds[i] == EntryKind::Dir).then(|| self.folder_totals.of_dir(i))
    }

    pub(crate) fn entry(&self, i: usize) -> Entry {
        self.entry_with_path(i, self.published_path(i))
    }

    /// Entry `i` with its Published path already built by the caller.
    pub(crate) fn entry_with_path(&self, i: usize, published_path: String) -> Entry {
        Entry {
            published_path,
            kind: self.kinds[i],
            size: self.sizes[i],
            mtime: self.mtimes[i],
            btime: self.btime(i),
            flags: self.flags[i],
        }
    }

    /// The Entry at exactly `published_path` (compared in NFC, as stored),
    /// found by binary search over the path order; `None` when the Index has
    /// no such Entry.
    pub fn find(&self, published_path: &str) -> Option<Entry> {
        let (i, path) = self.position_of(published_path)?;
        Some(self.entry_with_path(i, path))
    }

    /// The Folder size and Entry count of the directory at exactly
    /// `published_path`; `None` when there is no such directory. Only the
    /// Entries this Index holds are summed, so on a filtered view it is what
    /// the viewer can see.
    pub fn folder_totals_of(&self, published_path: &str) -> Option<FolderTotals> {
        let (i, _) = self.position_of(published_path)?;
        self.folder_totals(i)
    }

    fn position_of(&self, published_path: &str) -> Option<(usize, String)> {
        let target = nfc_cow(published_path);
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let mid = low + (high - low) / 2;
            let path = self.published_path(mid);
            match path_order(&path, &target) {
                std::cmp::Ordering::Less => low = mid + 1,
                std::cmp::Ordering::Greater => high = mid,
                std::cmp::Ordering::Equal => return Some((mid, path)),
            }
        }
        None
    }

    /// All Entries, in stable path order.
    pub fn entries(&self) -> Vec<Entry> {
        (0..self.len()).map(|i| self.entry(i)).collect()
    }
}

/// Why a stored Index could not be opened.
#[cfg(feature = "native")]
#[derive(Debug)]
pub enum OpenError {
    /// The file does not exist: the Database has never been updated.
    NoIndex,
    Io(std::io::Error),
    Invalid(LoadError),
}

#[cfg(feature = "native")]
impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::NoIndex => write!(f, "no index: the database has never been updated"),
            OpenError::Io(e) => write!(f, "cannot read index: {e}"),
            OpenError::Invalid(e) => e.fmt(f),
        }
    }
}

#[cfg(feature = "native")]
impl std::error::Error for OpenError {}

#[cfg(feature = "native")]
impl Index {
    /// Opens the stored Index of a local Database through a memory map. Never
    /// takes the Update lock. To skip the Folder size pass on later opens it
    /// keeps the derived totals in a sidecar file next to `path`, written on a
    /// best-effort basis (see the cache notes below); a stale or damaged
    /// sidecar is ignored and recomputed.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Index, OpenError> {
        let path = path.as_ref();
        let file = std::fs::File::open(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => OpenError::NoIndex,
            _ => OpenError::Io(e),
        })?;
        // TODO: once readers go zero-copy, renaming a new Index over a mapped
        // file fails on Windows; Update will need another swap strategy there.
        // SAFETY: Index files are only ever replaced by renaming a new file
        // over them, never modified in place, so the mapping stays valid.
        let map = unsafe { memmap2::Mmap::map(&file) }.map_err(OpenError::Io)?;
        let cache_path = totals_cache_path(path);
        // Temporary: loading copies the columns out of the map. The mapping
        // only pays off once the reader works zero-copy.
        let Loaded { index, totals } = Index::load_with(&map[..], |version, kinds| {
            read_totals_cache(&cache_path, version, kinds)
        })
        .map_err(OpenError::Invalid)?;
        if totals == TotalsSource::Derived && index.version != 0 {
            // Best effort: a missing cache only costs a recomputation.
            write_totals_cache(
                &cache_path,
                index.version,
                index.kinds.len(),
                index.folder_totals.rows(),
            );
        }
        Ok(index)
    }
}

// The Folder size cache (native, local Databases only).
//
// The derived Folder size and Entry count of every directory are kept in a
// sidecar file next to the local Index file, so reopening skips the
// derivation pass. The sidecar is keyed to the Index version and Entry count
// and holds one row per directory in path order, followed by a checksum of
// everything before it. It is never part of the Index bytes, so Exports and
// Synced indexes cannot carry it. Anything unexpected (missing, other
// version, other length, bad checksum, damage) reads as no cache and the
// totals are derived instead. Unversioned Indexes (version 0) are not cached.
// Writes go through `atomic_write`, so concurrent writers each replace the
// whole file and a reader never sees a mixture.

#[cfg(feature = "native")]
const TOTALS_MAGIC: &[u8; 4] = b"L64F";

/// The sidecar of the Index file at `index_path`.
#[cfg(feature = "native")]
pub(crate) fn totals_cache_path(index_path: &std::path::Path) -> std::path::PathBuf {
    crate::fsutil::with_suffix(index_path, ".totals")
}

#[cfg(feature = "native")]
fn dir_count(kinds: &[EntryKind]) -> usize {
    kinds.iter().filter(|&&k| k == EntryKind::Dir).count()
}

/// FNV-1a over `bytes`; enough to catch truncation and flipped bytes.
#[cfg(feature = "native")]
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The cached totals for the Index of `version` with Entries of `kinds`, as
/// one value per directory in path order, or `None` if there is no
/// cache for exactly that Index.
#[cfg(feature = "native")]
fn read_totals_cache(
    path: &std::path::Path,
    version: u64,
    kinds: &[EntryKind],
) -> Option<Vec<FolderTotals>> {
    let bytes = std::fs::read(path).ok()?;
    let dirs = dir_count(kinds);
    let (head, tail) = bytes.split_at_checked(bytes.len().checked_sub(8)?)?;
    if checksum(head) != u64::from_le_bytes(tail.try_into().ok()?) {
        return None;
    }
    let mut r = Reader(head);
    if r.take(4).ok()? != TOTALS_MAGIC
        || r.u64().ok()? != version
        || r.u32().ok()? as usize != kinds.len()
        || r.u32().ok()? as usize != dirs
    {
        return None;
    }
    let body = r.take(dirs.checked_mul(16)?).ok()?;
    if !r.0.is_empty() {
        return None;
    }
    Some(
        body.as_chunks::<16>()
            .0
            .iter()
            .map(|c| FolderTotals {
                size: u64::from_le_bytes(c[..8].try_into().unwrap()),
                entry_count: u64::from_le_bytes(c[8..].try_into().unwrap()),
            })
            .collect(),
    )
}

/// Writes the sidecar; failure is ignored, as the cache is optional.
#[cfg(feature = "native")]
fn write_totals_cache(
    path: &std::path::Path,
    version: u64,
    entries: usize,
    totals: &[FolderTotals],
) {
    let dirs = totals.len();
    let mut out = Vec::with_capacity(20 + dirs * 16 + 8);
    out.extend_from_slice(TOTALS_MAGIC);
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&(entries as u32).to_le_bytes());
    out.extend_from_slice(&(dirs as u32).to_le_bytes());
    for t in totals {
        out.extend_from_slice(&t.size.to_le_bytes());
        out.extend_from_slice(&t.entry_count.to_le_bytes());
    }
    let sum = checksum(&out);
    out.extend_from_slice(&sum.to_le_bytes());
    let _ = crate::fsutil::atomic_write(path, &out);
}

/// Opens the stored Index of `database` in `data_dir`, tagged with its name.
/// Takes no lock. A never-updated Database yields [`OpenError::NoIndex`].
#[cfg(feature = "native")]
pub fn open_index(data_dir: &std::path::Path, database: &str) -> Result<Index, OpenError> {
    Index::open(crate::update::index_path(data_dir, database)).map(|i| i.with_database(database))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index_of(count: usize) -> Index {
        let mut b = IndexBuilder::new().version(1);
        for i in 0..count {
            b.add(Entry {
                published_path: format!("/r/file-{i}.bin"),
                kind: EntryKind::File,
                size: 1,
                mtime: 1,
                btime: None,
                flags: Default::default(),
            });
        }
        Index::load(b.build().unwrap()).unwrap()
    }

    #[test]
    fn the_index_version_is_read_from_the_header_alone() {
        let bytes = IndexBuilder::new().version(42).build().unwrap();
        assert_eq!(read_index_version(&bytes[..16]), Some(42));
        assert_eq!(read_index_version(&bytes[..15]), None);
        let mut other = bytes.clone();
        other[0] = b'X';
        assert_eq!(read_index_version(&other[..]), None);
    }

    #[test]
    fn find_returns_exactly_the_entry_at_a_path() {
        let mut b = IndexBuilder::new().version(1);
        let paths = [
            "/r",
            "/r/a",
            "/r/a/b.txt",
            "/r/a-b",
            "/r/z",
            "/r/caf\u{e9}.txt",
        ];
        for p in paths {
            b.add(Entry {
                published_path: p.into(),
                kind: if p.ends_with(".txt") {
                    EntryKind::File
                } else {
                    EntryKind::Dir
                },
                size: p.len() as u64,
                mtime: 1,
                btime: None,
                flags: Default::default(),
            });
        }
        let index = Index::load(b.build().unwrap()).unwrap();
        for p in paths {
            assert_eq!(index.find(p).map(|e| e.published_path), Some(p.to_string()));
        }
        // NFD spelling finds the NFC Entry
        assert!(index.find("/r/cafe\u{301}.txt").is_some());
        for missing in ["/", "/r/b", "/r/a/b", "/r/a/b.txt/x", "/q", "/r/a-"] {
            assert!(index.find(missing).is_none(), "{missing}");
        }
    }

    #[test]
    fn heap_size_grows_with_the_number_of_entries() {
        let small = index_of(10).heap_size();
        let big = index_of(1000).heap_size();
        assert!(small > 10 * 8, "at least a column word per entry: {small}");
        assert!(big > 50 * small, "{big} vs {small}");
    }

    /// `path_order` as it was before it compared bytes.
    fn split_order(a: &str, b: &str) -> std::cmp::Ordering {
        a.split('/').cmp(b.split('/'))
    }

    #[test]
    fn path_order_equals_segment_wise_comparison() {
        // Every string of up to 5 chars over an alphabet that has the cases that
        // matter: the separator, bytes either side of it, NUL, and multi-byte chars.
        let alphabet = ['/', '-', '.', 'a', 'b', '\0', '\u{e9}', '\u{4e2d}'];
        let mut all = vec![String::new()];
        let mut frontier = all.clone();
        for _ in 0..5 {
            frontier = frontier
                .iter()
                .flat_map(|s| alphabet.iter().map(move |c| format!("{s}{c}")))
                .collect();
            all.extend(frontier.iter().cloned());
        }
        // A sample of pairs: all pairs would be billions.
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = || {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            (state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize
        };
        for _ in 0..300_000 {
            let (a, b) = (&all[next() % all.len()], &all[next() % all.len()]);
            assert_eq!(path_order(a, b), split_order(a, b), "{a:?} vs {b:?}");
        }
        for a in all.iter().take(400) {
            for b in all.iter().take(400) {
                assert_eq!(path_order(a, b), split_order(a, b), "{a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn a_parent_that_is_a_file_is_rejected() {
        let mut b = IndexBuilder::new().version(1);
        for (path, kind) in [
            ("/r", EntryKind::Dir),
            ("/r/a", EntryKind::File),
            ("/r/b", EntryKind::File),
        ] {
            b.add(Entry {
                published_path: path.into(),
                kind,
                size: 1,
                mtime: 1,
                btime: None,
                flags: Default::default(),
            });
        }
        let mut bytes = b.build().unwrap();
        // Header: magic 4, format 4, version 8, id length 2 (no Transform id), count 4;
        // then the parents column, one u32 per Entry. Make /r/b's parent /r/a.
        let parents = 4 + 4 + 8 + 2 + 4;
        bytes[parents + 8..parents + 12].copy_from_slice(&1u32.to_le_bytes());
        let err = Index::load(bytes).err().expect("must be rejected");
        assert_eq!(err.to_string(), "invalid index: inconsistent columns");
    }
}
