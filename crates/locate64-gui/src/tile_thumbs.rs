//! Thumbnails for the tiles of the Thumbnails view (content-access/14): which
//! Hits to ask for (only the tiles in view), the worker that asks for them,
//! newest request first, and the store of the answers the tiles show.

use crate::latest::Latest;
use crate::preview::Target;
use crate::server::{Failure, ServerContent, ThumbnailAnswer};
use crate::thumbnails::Asked;
use locate64_core::EntryKind;
use locate64_core::content::{Pixels, decode_rgba, mime_for};
use locate64_core::search_window::{HitKey, Row, SourceId, SourceKind};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What a thumbnail is of: the Hit as it was when asked. An edited file or an
/// Update with a new size or mtime is another key, so it gets a new thumbnail.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub hit: HitKey,
    pub size: Option<u64>,
    /// Modified time in seconds since the Unix epoch.
    pub mtime: i64,
}

impl TileKey {
    pub fn of(row: &Row) -> TileKey {
        TileKey {
            hit: row.key(),
            size: row.hit.size(),
            mtime: row.hit.mtime(),
        }
    }

    /// Whether this is `row`'s key; compares in place, nothing is cloned.
    pub fn matches(&self, row: &Row) -> bool {
        row.source == self.hit.source
            && row.hit.published_path() == self.hit.published_path
            && row.hit.size() == self.size
            && row.hit.mtime() == self.mtime
    }
}

/// One tile to give a thumbnail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileJob {
    pub id: TileKey,
    pub target: Target,
    /// The thumbnail size asked for (see `locate64_core::thumbnail_bucket_for`).
    pub bucket: u32,
    /// The Hit is a Server's and its name is a picture, video or PDF: its
    /// Server is asked first. (Asking for every file of a result page would be
    /// a request per file.)
    pub ask_server: bool,
}

/// Whether a Hit named `name` can have a thumbnail from a Server.
fn server_may_thumbnail(name: &str) -> bool {
    mime_for(name, &[]).is_some_and(|m| {
        m.starts_with("image/") || m.starts_with("video/") || m == "application/pdf"
    })
}

/// The jobs for the tiles `visible` (indexes into `rows`) at `bucket`: files
/// that `known` has no answer for yet. A local Hit, or a Server Hit a Remap
/// rule matches, has a file to read; a Server Hit whose name is one of a
/// picture, video or PDF is asked of its Server (a Remap match is the
/// fallback). Folders keep their icon.
pub fn tile_jobs(
    rows: &[Row],
    visible: Range<usize>,
    bucket: u32,
    known: &dyn Fn(&TileKey) -> bool,
) -> Vec<TileJob> {
    rows.get(visible)
        .unwrap_or_default()
        .iter()
        .filter(|row| row.hit.kind() == EntryKind::File)
        .filter_map(|row| {
            let target = crate::preview::target_of(row);
            let ask_server =
                target.source == SourceKind::Server && server_may_thumbnail(&target.name);
            let askable = target.local_path.is_some() || ask_server;
            let id = TileKey::of(row);
            (askable && !known(&id)).then_some(TileJob {
                id,
                target,
                bucket,
                ask_server,
            })
        })
        .collect()
}

/// What making a tile's thumbnail came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Made {
    /// The encoded image.
    Image(Vec<u8>),
    /// The encoded image of the Hit's own file, found because its Server was
    /// unreachable or answered 401, 429 or 5xx: the Server is not asked
    /// again for the rest of the list, like for [`Made::Unreachable`].
    ImageServerDown(Vec<u8>),
    /// There is none (refused, or nothing makes one): the tile keeps its icon.
    NoThumbnail,
    /// The Server could not be reached, or answered 401, 429 or 5xx: not a
    /// final answer, the tile is asked again later (and the Server is not
    /// asked again for the rest of the list). Other failures (404 ...) are
    /// [`Made::NoThumbnail`].
    Unreachable,
}

/// The Server gave no answer, or one that a later request may improve (401,
/// 429, 5xx): not final for a tile. Any other status (404, 400 ...) is.
fn is_transient(answer: &ThumbnailAnswer) -> bool {
    match answer {
        ThumbnailAnswer::Unreachable => true,
        ThumbnailAnswer::Failed(Failure { status, .. }) => {
            matches!(status, 401 | 429) || *status >= 500
        }
        _ => false,
    }
}

/// Makes the thumbnail of `job`, like the Preview pane does: a Hit with
/// `ask_server` is asked of its Server (`server`, `None` when there is no
/// connection) unless `server_down`; an image from it wins, and a refusal or
/// any failure (unreachable, 401, 404, 429, 5xx ...) leaves the Hit's file (a
/// Remap match) to `local` ([`Made::ImageServerDown`] when the failure was
/// transient, so the worker stops asking that Server).
/// A Server that granted `content` but has no thumbnail (204) leaves the
/// icon, the file unread ([`Asked::allows_local_read`]).
/// With no file either, an unreachable Server or a transient failure (401,
/// 429, 5xx) is [`Made::Unreachable`], any other failure [`Made::NoThumbnail`].
pub fn make_tile(
    job: &TileJob,
    server: Option<&ServerContent<'_>>,
    server_down: bool,
    local: &dyn Fn(&Target, u32) -> Option<Vec<u8>>,
) -> Made {
    let mut unreachable = false;
    if job.ask_server
        && !server_down
        && let Some(server) = server
    {
        let answer = server.thumbnail(&job.target.published_path, job.bucket);
        let asked = Asked::from(&answer);
        unreachable = is_transient(&answer);
        if !asked.allows_local_read() {
            return match answer {
                ThumbnailAnswer::Image(bytes) => Made::Image(bytes),
                _ => Made::NoThumbnail,
            };
        }
    }
    match local(&job.target, job.bucket) {
        Some(bytes) if unreachable => Made::ImageServerDown(bytes),
        Some(bytes) => Made::Image(bytes),
        None if unreachable || (job.ask_server && server_down) => Made::Unreachable,
        None => Made::NoThumbnail,
    }
}

/// What the worker found for a tile.
#[derive(Debug)]
pub struct TileResult {
    pub key: TileKey,
    /// The size it was made at.
    pub bucket: u32,
    pub answer: Answer,
}

fn image_answer(bytes: &[u8]) -> Answer {
    match decode_rgba(bytes) {
        Some(pixels) => Answer::Image(pixels),
        None => Answer::NoThumbnail,
    }
}

#[derive(Debug)]
pub enum Answer {
    /// The decoded thumbnail.
    Image(Pixels),
    /// The tile keeps its icon (the policy said no, or the backend had none).
    NoThumbnail,
    /// Not answered: the Server was unreachable or failed transiently (401,
    /// 429, 5xx). Nothing is kept; the tile is asked for again with a later
    /// list.
    Unreachable,
}

/// The thread that makes the thumbnails of the tiles in view. Giving it a new
/// list replaces the old one: tiles that scrolled away are not started.
pub struct TileThumbnails {
    latest: Latest<Vec<TileJob>>,
    /// The list last given, to skip giving the same one again (that would
    /// only restart the debounce). Emptied when a job found its Server
    /// unreachable, so that the next list is given even if it is the same.
    last: Arc<Mutex<Vec<TileJob>>>,
}

impl TileThumbnails {
    /// `make` makes one job's thumbnail; its second argument says that the
    /// job's Server was unreachable (or failed transiently) for an earlier
    /// job of this list (it is not asked again for the rest of the list, so a
    /// dead Server does not stall the queue; a 404 on one Hit does not
    /// count). `deliver` gets each answer, on the worker thread.
    pub fn spawn(
        debounce: Duration,
        make: impl Fn(&TileJob, bool) -> Made + Send + 'static,
        deliver: impl Fn(TileResult) + Send + 'static,
    ) -> TileThumbnails {
        let last = Arc::new(Mutex::new(Vec::new()));
        let forget = last.clone();
        let latest = Latest::spawn(debounce, move |jobs: Vec<TileJob>, current| {
            let mut down: HashSet<SourceId> = HashSet::new();
            for job in jobs {
                if !current() {
                    return;
                }
                let server_down = down.contains(&job.id.hit.source);
                let answer = match make(&job, server_down) {
                    Made::Image(bytes) => image_answer(&bytes),
                    Made::ImageServerDown(bytes) => {
                        down.insert(job.id.hit.source.clone());
                        forget.lock().unwrap_or_else(|e| e.into_inner()).clear();
                        image_answer(&bytes)
                    }
                    Made::NoThumbnail => Answer::NoThumbnail,
                    Made::Unreachable => {
                        down.insert(job.id.hit.source.clone());
                        forget.lock().unwrap_or_else(|e| e.into_inner()).clear();
                        Answer::Unreachable
                    }
                };
                deliver(TileResult {
                    key: job.id,
                    bucket: job.bucket,
                    answer,
                });
            }
        });
        TileThumbnails { latest, last }
    }

    /// The tiles in view are now `jobs`; whatever was wanted before and is not
    /// started yet is dropped. The list given last is not given again.
    pub fn want(&self, jobs: Vec<TileJob>) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if *last == jobs {
            return;
        }
        last.clone_from(&jobs);
        self.latest.submit(jobs);
    }
}

struct Entry<I> {
    image: Option<I>,
    cost: u64,
    used: u64,
}

/// The answers the tiles show, per Hit: an image, or `None` for a tile that
/// keeps its icon. Bounded by the bytes the images take and by count; the
/// least recently used go first.
pub struct TileStore<I> {
    bucket: u32,
    budget: u64,
    max_entries: usize,
    bytes: u64,
    tick: u64,
    entries: HashMap<TileKey, Entry<I>>,
}

impl<I> TileStore<I> {
    pub fn new(budget_bytes: u64, max_entries: usize) -> Self {
        TileStore {
            bucket: 0,
            budget: budget_bytes,
            max_entries,
            bytes: 0,
            tick: 0,
            entries: HashMap::new(),
        }
    }

    /// The size the thumbnails are wanted at; answers made at another are
    /// forgotten, and ones that arrive for another are dropped.
    pub fn set_bucket(&mut self, bucket: u32) {
        if self.bucket != bucket {
            self.bucket = bucket;
            self.bytes = 0;
            self.entries.clear();
        }
    }

    pub fn bucket(&self) -> u32 {
        self.bucket
    }

    /// Whether `key` has its answer already (an image or a refusal).
    pub fn contains(&self, key: &TileKey) -> bool {
        self.entries.contains_key(key)
    }

    /// The image of `key`, if it has one; this counts as a use.
    pub fn get(&mut self, key: &TileKey) -> Option<&I> {
        self.tick += 1;
        let entry = self.entries.get_mut(key)?;
        entry.used = self.tick;
        entry.image.as_ref()
    }

    /// Keeps the answer for `key` made at `bucket` (`cost` bytes if an
    /// image). `false` when it was made for another size: it is dropped.
    pub fn insert(&mut self, key: TileKey, bucket: u32, image: Option<I>, cost: u64) -> bool {
        if bucket != self.bucket {
            return false;
        }
        self.tick += 1;
        let cost = if image.is_some() { cost } else { 0 };
        let entry = Entry {
            image,
            cost,
            used: self.tick,
        };
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.cost;
        }
        self.bytes += cost;
        while self.entries.len() > 1
            && (self.bytes > self.budget || self.entries.len() > self.max_entries)
        {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| k.clone());
            if let Some(old) = oldest.and_then(|k| self.entries.remove(&k)) {
                self.bytes -= old.cost;
            }
        }
        true
    }
}
