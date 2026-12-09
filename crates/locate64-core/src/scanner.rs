//! Scanner: walks a Database's Roots in parallel and yields Entries.
//!
//! Reads through each Root's Scan path and emits Published paths (ADR-0006).
//! Native only: it needs a filesystem.

use crate::config::{DatabaseDef, RootDef};
use crate::exclude::ExclusionMatcher;
use crate::index::{Entry, EntryFlags, EntryKind, last_segment, normalise, parent_path};
use crate::text::nfc;
use crate::update_progress::{RootProgress, Tracker};
use rayon::prelude::*;
use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// One path that could not be scanned, with the reason.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PathError {
    pub path: String,
    pub message: String,
}

/// Per-path problems met during a scan; never fatal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ErrorReport {
    paths: Vec<PathError>,
}

impl ErrorReport {
    pub fn count(&self) -> usize {
        self.paths.len()
    }

    /// Each failed Scan path with the error message, sorted by path.
    pub fn paths(&self) -> &[PathError] {
        &self.paths
    }
}

/// The scan could not start for a Root.
#[derive(Debug)]
pub struct ScanError {
    root: PathBuf,
    source: std::io::Error,
}

impl ScanError {
    /// The Root's Scan path.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn io_error(&self) -> &std::io::Error {
        &self.source
    }
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "cannot scan root `{}`: {}",
            self.root.display(),
            self.source
        )
    }
}

impl std::error::Error for ScanError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// Entries (in no particular order) and the per-path errors.
#[derive(Debug)]
pub struct ScanResult {
    pub entries: Vec<Entry>,
    pub errors: ErrorReport,
    /// Directories skipped by an Exclusion (their contents are not counted).
    pub excluded_dirs: usize,
}

/// Children handled between cancel checks inside one directory.
const CANCEL_CHECK_EVERY: usize = 10_000;

/// Why a controlled scan stopped.
pub(crate) enum ScanStop {
    Failed(ScanError),
    Cancelled,
}

struct Ctx<'a> {
    track: &'a Tracker<'a>,
    exclude: &'a ExclusionMatcher,
    one_filesystem: bool,
    root_device: Option<u64>,
    entries: Mutex<Vec<Entry>>,
    errors: Mutex<Vec<PathError>>,
    excluded_dirs: AtomicUsize,
}

impl Ctx<'_> {
    fn error(&self, path: &Path, message: impl ToString) {
        self.track.count_error();
        self.errors.lock().unwrap().push(PathError {
            path: path.display().to_string(),
            message: message.to_string(),
        });
    }
}

struct RootScan {
    published: String,
    entries: Vec<Entry>,
    errors: Vec<PathError>,
    excluded_dirs: usize,
}

/// Scans every Root of `db`, in parallel. A missing or unreadable Root fails
/// the scan.
///
/// Scan paths of one Database never overlap (Config rejects that), but
/// Published paths may nest. Directories between a Root with a nested
/// Published path and the Entries above it (left out by an exclusion or a
/// filesystem boundary, or because the Published layout differs from the
/// Scan layout) are added as synthetic directories with no timestamps. Where
/// such a Root's
/// directory has the same Published path as a file or symlink of another Root,
/// the directory wins.
pub fn scan(db: &DatabaseDef) -> Result<ScanResult, ScanError> {
    match scan_tracked(db, &Tracker::new(None, None, None, None)) {
        Ok(r) => Ok(r),
        Err(ScanStop::Failed(e)) => Err(e),
        Err(ScanStop::Cancelled) => unreachable!("no cancel flag"),
    }
}

/// [`scan`] counting into `track` and stopping when its flag is set.
pub(crate) fn scan_tracked(db: &DatabaseDef, track: &Tracker) -> Result<ScanResult, ScanStop> {
    let one_fs = db.one_filesystem();
    let scans = db
        .roots()
        .par_iter()
        .map(|root| scan_root(root, one_fs, track))
        .collect::<Result<Vec<_>, _>>();
    if track.cancelled() {
        return Err(ScanStop::Cancelled);
    }
    let mut scans = scans.map_err(ScanStop::Failed)?;

    let mut errors: Vec<PathError> = Vec::new();
    let excluded_dirs = scans.iter().map(|r| r.excluded_dirs).sum();
    for r in &mut scans {
        errors.append(&mut r.errors);
    }
    // NFC path -> is a directory (the Index builder merges paths by NFC)
    let mut have: HashMap<String, bool> = HashMap::new();
    for e in scans.iter().flat_map(|r| &r.entries) {
        let is_dir = e.kind == EntryKind::Dir;
        *have.entry(nfc(&e.published_path)).or_default() |= is_dir;
    }
    // Shallow Roots first, so an ancestor added for one can serve the next.
    let published: Vec<&str> = scans.iter().map(|r| r.published.as_str()).collect();
    let order = root_precedence(&published);
    let mut slots: Vec<Option<RootScan>> = scans.into_iter().map(Some).collect();
    let scans: Vec<RootScan> = order.into_iter().filter_map(|i| slots[i].take()).collect();
    let mut entries: Vec<Entry> = Vec::new();
    for r in &scans {
        for e in missing_ancestors(&r.published, &have) {
            have.insert(nfc(&e.published_path), true);
            entries.push(e);
        }
    }
    entries.extend(scans.into_iter().flat_map(|r| r.entries));
    // Roots with nested Published paths can produce the same Published path
    // twice; a directory beats a file or symlink so they keep a parent.
    // Paths are compared by NFC. Two differently spelled real Entries are left
    // for the builder to merge and report.
    entries.sort_by_cached_key(|e| (nfc(&e.published_path), e.kind != EntryKind::Dir));
    entries.dedup_by(|a, b| {
        nfc(&a.published_path) == nfc(&b.published_path)
            && (a.published_path == b.published_path
                || (a.kind == EntryKind::Dir) != (b.kind == EntryKind::Dir))
    });
    errors.sort();
    errors.dedup();
    Ok(ScanResult {
        entries,
        errors: ErrorReport { paths: errors },
        excluded_dirs,
    })
}

/// The order in which Roots win a Published path they share: indices into
/// `published` (Published paths as configured), shallowest normalised path
/// first, ties in the order given. [`scan`] orders its Roots with this, and
/// keeps the Entry of the first Root that has one.
pub fn root_precedence(published: &[&str]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..published.len()).collect();
    order.sort_by_key(|&i| crate::index::normalise(published[i]).len());
    order
}

/// The Roots whose Published path covers `path` (an NFC Published path), with
/// `path` relative to each (`/`-separated), in [`root_precedence`] order. A
/// caller resolving a Published path back to a file tries them in this order.
pub fn roots_covering(published_paths: &[&str], path: &str) -> Vec<(usize, String)> {
    root_precedence(published_paths)
        .into_iter()
        .filter_map(|i| {
            let published = nfc(crate::index::normalise(published_paths[i]));
            let rest = if published == "/" {
                path.strip_prefix('/')?
            } else {
                crate::index::strip_prefix_fold(path, published.as_str())?.strip_prefix('/')?
            };
            Some((i, rest.to_string()))
        })
        .collect()
}

/// Synthetic directory Entries between the nearest directory above a Root
/// and the Root itself. Non-directories on the way (a symlink or file of a
/// covering Root) are shadowed by a directory too.
fn missing_ancestors(published: &str, have: &HashMap<String, bool>) -> Vec<Entry> {
    let mut levels = Vec::new(); // nearest first
    let mut cur = published;
    loop {
        match parent_path(cur) {
            Some(p) if p != cur => {
                if have.get(&nfc(p)) == Some(&true) {
                    break;
                }
                levels.push(p);
                cur = p;
            }
            // A top-level Root: nothing above it is indexed.
            _ => return Vec::new(),
        }
    }
    levels
        .into_iter()
        .map(|p| Entry {
            published_path: p.to_string(),
            kind: EntryKind::Dir,
            size: 0,
            mtime: 0,
            btime: None,
            flags: EntryFlags::default(),
        })
        .collect()
}

fn scan_root(root: &RootDef, one_filesystem: bool, track: &Tracker) -> Result<RootScan, ScanError> {
    let began = track.now_ms();
    track.root_progress(RootProgress::Started {
        published_path: root.published_path(),
    });
    let fail = |source| ScanError {
        root: root.scan_path().to_path_buf(),
        source,
    };
    let meta = fs::metadata(root.scan_path()).map_err(fail)?;
    if !meta.is_dir() {
        return Err(fail(std::io::Error::other("not a directory")));
    }
    // Probe the Root itself so an unreadable Root aborts instead of
    // producing an empty tree.
    fs::read_dir(root.scan_path()).map_err(fail)?;

    let ctx = Ctx {
        track,
        exclude: root.exclude_matcher(),
        one_filesystem,
        root_device: device(&meta),
        entries: Mutex::new(vec![]),
        errors: Mutex::new(Vec::new()),
        excluded_dirs: AtomicUsize::new(0),
    };
    let published = normalise(root.published_path());
    let root_entry = dir_entry(published.to_string(), &meta);
    track.count(&root_entry);
    ctx.entries.lock().unwrap().push(root_entry);
    // Directories are scheduled as separate tasks, so tree depth does not
    // translate into stack depth.
    rayon::scope(|s| {
        walk(
            s,
            &ctx,
            root.scan_path().to_path_buf(),
            published.to_string(),
            String::new(),
        )
    });
    // the walk's last counts, before the work that follows it (throttled)
    track.tick();
    let entries = ctx.entries.into_inner().unwrap();
    track.root_progress(RootProgress::Finished {
        published_path: root.published_path(),
        entries: entries.len(),
        elapsed: std::time::Duration::from_millis(track.now_ms().saturating_sub(began)),
    });
    Ok(RootScan {
        published: published.to_string(),
        entries,
        errors: ctx.errors.into_inner().unwrap(),
        excluded_dirs: ctx.excluded_dirs.into_inner(),
    })
}

fn walk<'s>(
    scope: &rayon::Scope<'s>,
    ctx: &'s Ctx<'s>,
    dir: PathBuf,
    published: String,
    rel: String,
) {
    if ctx.track.cancelled() {
        return;
    }
    ctx.track.enter(&published);
    ctx.track.tick();
    let read = match fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(err) => {
            ctx.error(&dir, err);
            return;
        }
    };
    let mut found = Vec::new();
    for (i, child) in read.enumerate() {
        if i % CANCEL_CHECK_EVERY == CANCEL_CHECK_EVERY - 1 {
            if ctx.track.cancelled() {
                break;
            }
            ctx.track.tick();
        }
        let child = match child {
            Ok(c) => c,
            Err(err) => {
                ctx.error(&dir, err);
                continue;
            }
        };
        let path = child.path();
        let Ok(name) = child.file_name().into_string() else {
            ctx.error(&path, "name is not valid UTF-8; skipped");
            continue;
        };
        let child_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        // d_type, no stat: an excluded child is never stat'd
        let is_dir = child.file_type().is_ok_and(|t| t.is_dir());
        if ctx.exclude.is_excluded(&child_rel, is_dir) {
            if is_dir {
                ctx.excluded_dirs.fetch_add(1, Ordering::Relaxed);
            }
            continue;
        }
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(err) => {
                ctx.error(&path, err);
                continue;
            }
        };
        let child_published = if published.ends_with('/') {
            format!("{published}{name}")
        } else {
            format!("{published}/{name}")
        };
        let entry = entry_for(child_published.clone(), &name, &meta);
        ctx.track.count(&entry);
        found.push(entry);
        let descend = meta.is_dir()
            && !(ctx.one_filesystem
                && ctx.root_device.is_some()
                && device(&meta) != ctx.root_device);
        if descend {
            scope.spawn(move |s| walk(s, ctx, path, child_published, child_rel));
        }
    }
    ctx.entries.lock().unwrap().extend(found);
}

fn dir_entry(published_path: String, meta: &Metadata) -> Entry {
    let name = last_segment(&published_path).to_string();
    entry_for(published_path, &name, meta)
}

fn entry_for(published_path: String, name: &str, meta: &Metadata) -> Entry {
    let ft = meta.file_type();
    let kind = if ft.is_symlink() {
        EntryKind::Link
    } else if ft.is_dir() {
        EntryKind::Dir
    } else {
        EntryKind::File
    };
    Entry {
        published_path,
        kind,
        size: if kind == EntryKind::File {
            meta.len()
        } else {
            0
        },
        mtime: meta.modified().ok().map_or(0, unix_seconds),
        btime: meta.created().ok().map(unix_seconds),
        flags: flags_for(name, meta),
    }
}

fn unix_seconds(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

fn flags_for(name: &str, meta: &Metadata) -> EntryFlags {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut flags = EntryFlags {
        hidden: name.starts_with('.'),
        system: false,
        readonly: meta.permissions().readonly(),
        symlink: meta.file_type().is_symlink(),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        let attrs = meta.file_attributes();
        flags.hidden = attrs & HIDDEN != 0;
        flags.system = attrs & SYSTEM != 0;
    }
    flags
}

#[cfg(unix)]
fn device(meta: &Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(meta.dev())
}

#[cfg(not(unix))]
fn device(_meta: &Metadata) -> Option<u64> {
    None
}
