//! What the Error list window shows and how the Settings window leads to it.
//! No window code lives here, so it is testable headless.

use crate::desktop::PlatformError;
use crate::format::count_text;
use crate::server::{Method, Request, TokenStore, Transport, TransportError, endpoint};
use crate::settings_admin_rows::{AdminRef, AdminRow};
use crate::settings_rows::{Line, RowRef};
use locate64_core::settings_window::ViewState;
use locate64_core::{
    Config, ErrorList, ErrorListError, ErrorListEvent, ErrorListHeader, ErrorListModel, ErrorRow,
    ErrorRowKind, error_list_path, index_file_suffixes, index_path, percent_encode_component,
    read_error_list, read_error_list_header, read_index_version,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, SystemTime};

/// What a scan found of one local Database.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    /// The version of its Index, if there is a readable one.
    pub index: Option<u64>,
    /// The header of its stored Error list, if that list is of this Index.
    pub list: Option<ErrorListHeader>,
}

/// What the last scan reported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredLists {
    /// The latest request for a scan that had been made when it began.
    pub epoch: u64,
    /// By name, every Database that has an Index or a list.
    pub databases: BTreeMap<String, Stored>,
}

/// The version of the Index `database` has now, if there is a readable one.
fn current_index(data_dir: &Path, database: &str) -> Option<u64> {
    let index = File::open(index_path(data_dir, database)).ok();
    index.and_then(read_index_version)
}

/// Whether a list of `version` is of the Index `database` has now. Without a
/// readable Index there is nothing to tell it apart by.
fn belongs_to_index(data_dir: &Path, database: &str, version: u64) -> bool {
    current_index(data_dir, database).is_none_or(|current| current == version)
}

/// The modification time and length of a file.
type Stamp = (Option<SystemTime>, u64);

/// Looks at the Indexes and stored Error lists in a data directory, reading
/// only their headers, and a list's only when its file changed.
pub struct ListScanner {
    data_dir: PathBuf,
    /// Database name to what was read of its list at which stamp.
    lists: HashMap<String, (Stamp, Option<ErrorListHeader>)>,
}

impl ListScanner {
    pub fn new(data_dir: PathBuf) -> ListScanner {
        ListScanner {
            data_dir,
            lists: HashMap::new(),
        }
    }

    pub fn scan(&mut self) -> BTreeMap<String, Stored> {
        let [index_suffix, _, list_suffix] = index_file_suffixes();
        let mut read = std::mem::take(&mut self.lists);
        let mut found = BTreeMap::<String, Stored>::new();
        let mut listed = Vec::new();
        let entries = std::fs::read_dir(&self.data_dir);
        for entry in entries.into_iter().flatten().flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if let Some(database) = name.strip_suffix(&index_suffix) {
                found.entry(database.into()).or_default().index =
                    current_index(&self.data_dir, database);
                continue;
            }
            let Some(database) = name.strip_suffix(&list_suffix) else {
                continue;
            };
            let Ok(metadata) = std::fs::metadata(entry.path()) else {
                continue;
            };
            let stamp = (metadata.modified().ok(), metadata.len());
            let header = match read.remove(database) {
                Some((at, header)) if at == stamp => header,
                _ => File::open(entry.path())
                    .ok()
                    .and_then(|file| read_error_list_header(file).ok()),
            };
            self.lists.insert(database.into(), (stamp, header));
            if let Some(header) = header {
                listed.push((database.to_string(), header));
            }
        }
        for (database, list) in listed {
            let stored = found.entry(database).or_default();
            if stored.index.is_none_or(|index| index == list.index_version) {
                stored.list = Some(list);
            }
        }
        found
    }
}

/// Scans at once, then every `interval` and whenever `requests` brings the
/// number of a new request, while `alive()` holds. Passes what it finds to
/// `on_change` when it is not what was passed last (at first: nothing), or
/// answers a new request. Blocks; run it on its own thread.
pub fn watch_lists(
    mut scanner: ListScanner,
    interval: Duration,
    alive: impl Fn() -> bool,
    requests: Receiver<u64>,
    on_change: impl Fn(StoredLists),
) {
    let mut reported = StoredLists::default();
    let mut epoch = 0;
    while alive() {
        epoch = requests.try_iter().last().unwrap_or(epoch);
        let found = StoredLists {
            epoch,
            databases: scanner.scan(),
        };
        if found != reported {
            reported = found.clone();
            on_change(found);
        }
        match requests.recv_timeout(interval) {
            Ok(request) => epoch = request,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(interval),
        }
    }
}

/// Offers "Show all…" under each local Database that has a stored list of the
/// Update on screen, and fills in its count where no lines do. The lines of an
/// Update the Index has left behind go, and its version is added to
/// `left_behind` to keep them gone. Nothing is added while `stored` answers an
/// earlier request for a scan than `requested`, or an Update is running.
pub fn offer_error_lists(
    lines: &mut [(RowRef, Line)],
    view: &ViewState,
    stored: &StoredLists,
    requested: u64,
    left_behind: &mut HashSet<u64>,
) {
    for (row, line) in lines {
        let (RowRef::UpdateTools(id), Some(update)) = (*row, line.update.as_mut()) else {
            continue;
        };
        let Some(database) = view.databases.iter().find(|d| d.id == id) else {
            continue;
        };
        let name = database.applied_name.as_ref();
        let found = name.and_then(|name| stored.databases.get(name)).copied();
        let found = found.unwrap_or_default();
        let watched = database.update.last.as_ref().and_then(|r| r.index_version);
        let settled = stored.epoch >= requested && database.update.row.line.is_none();
        // an Index version is never used again: once left behind, for good
        if let Some(watched) = watched
            && settled
            && found.index.is_some_and(|index| index != watched)
        {
            left_behind.insert(watched);
        }
        let dropped = watched.is_some_and(|version| left_behind.contains(&version));
        if dropped {
            update.last.clear();
            update.last_errors.clear();
        }
        let on_screen = if dropped {
            found.index
        } else {
            watched.or(found.index)
        };
        let count = found
            .list
            .filter(|list| on_screen.is_none_or(|version| version == list.index_version))
            .map(|list| list.error_count);
        update.show_errors = count.is_some();
        if let Some(count) = count
            && update.last_errors.is_empty()
        {
            update.last_errors = count_label(usize::try_from(count).unwrap_or(usize::MAX));
        }
    }
}

/// The Server (`None`: local) and name of a Database: whose list a link opens.
pub type ListedDatabase = (Option<String>, String);

/// The Database of line `index` of the local list, if it is an Update's.
pub fn error_list_of_row(
    view: &ViewState,
    lines: &[(RowRef, Line)],
    index: usize,
) -> Option<ListedDatabase> {
    let (RowRef::UpdateTools(id), _) = lines.get(index)? else {
        return None;
    };
    let database = view.databases.iter().find(|d| d.id == *id)?;
    Some((None, database.applied_name.clone()?))
}

/// The same for a line of the Server administration: an Update's or an Update
/// history's.
pub fn error_list_of_admin_row(row: &AdminRef) -> Option<ListedDatabase> {
    match &row.row {
        AdminRow::Update(name) | AdminRow::History(name) => {
            Some((Some(row.server.clone()), name.clone()))
        }
        _ => None,
    }
}

/// Rows asked from the model at once: a little more than a window shows.
const HELD: usize = 64;
/// How many of them lie before the row that was asked for, as a list also
/// asks upwards.
const BEFORE: usize = 16;

/// What a key does in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKey {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    /// Close the row, or go to the row it is in.
    Left,
    /// Open the row, or go to its first row.
    Right,
    /// Enter or Space.
    Toggle,
}

/// What [`ErrorRows::key`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keyed {
    /// The row the keyboard is on now.
    pub current: Option<usize>,
    /// A row was opened or closed.
    pub changed: bool,
}

/// The visible rows of an [`ErrorListModel`], of which only a stretch around
/// the last one asked for is ever made.
pub struct ErrorRows {
    model: ErrorListModel,
    /// The number of the first held row, and the held rows.
    held: RefCell<(usize, Vec<ErrorRow>)>,
}

impl ErrorRows {
    pub fn new(model: ErrorListModel) -> ErrorRows {
        ErrorRows {
            model,
            held: RefCell::default(),
        }
    }

    pub fn len(&self) -> usize {
        self.model.row_count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The numbers of the rows that are held.
    pub fn held(&self) -> Range<usize> {
        let held = self.held.borrow();
        held.0..held.0 + held.1.len()
    }

    pub fn row(&self, at: usize) -> Option<ErrorRow> {
        if at >= self.len() {
            return None;
        }
        if !self.held().contains(&at) {
            let start = at.saturating_sub(BEFORE);
            *self.held.borrow_mut() = (start, self.model.rows(start, start + HELD));
        }
        let held = self.held.borrow();
        held.1.get(at - held.0).cloned()
    }

    /// Opens or closes row `at`; `false` if it is not one that opens.
    pub fn toggle(&mut self, at: usize) -> bool {
        match self.row(at) {
            Some(row) if row.kind != ErrorRowKind::Path => {
                self.send(ErrorListEvent::Toggle { id: row.id });
                true
            }
            _ => false,
        }
    }

    /// Filters by `text`; `false` if the rows stay as they are.
    pub fn set_filter(&mut self, text: &str) -> bool {
        // every regrouping gives the rows new ids
        let first = self.row(0).map(|row| row.id);
        let count = self.len();
        self.send(ErrorListEvent::SetFilter { text: text.into() });
        self.row(0).map(|row| row.id) != first || self.len() != count
    }

    fn send(&mut self, event: ErrorListEvent) {
        self.model.dispatch(event);
        *self.held.borrow_mut() = (0, Vec::new());
    }

    /// How many errors the filter keeps.
    pub fn error_count(&self) -> usize {
        self.model.error_count()
    }

    pub fn copy_all(&self) -> String {
        self.model.copy_all()
    }

    /// The row the row `at` is in.
    fn parent(&self, at: usize) -> Option<usize> {
        let depth = self.row(at)?.depth;
        let mut end = at;
        while end > 0 {
            let start = end.saturating_sub(HELD);
            let rows = self.model.rows(start, end);
            if let Some(i) = rows.iter().rposition(|row| row.depth < depth) {
                return Some(start + i);
            }
            end = start;
        }
        None
    }

    /// Does what `key` asks with the keyboard on row `current`, `page` rows
    /// being in view.
    pub fn key(&mut self, current: Option<usize>, key: ListKey, page: usize) -> Keyed {
        let Some(last) = self.len().checked_sub(1) else {
            return Keyed {
                current: None,
                changed: false,
            };
        };
        let mut changed = false;
        let at = current.map(|at| at.min(last));
        let to = match (key, at) {
            (ListKey::Home, _) => 0,
            (ListKey::End, _) => last,
            // the first key only shows where the keyboard is
            (_, None) => 0,
            (ListKey::Up, Some(at)) => at.saturating_sub(1),
            (ListKey::Down, Some(at)) => (at + 1).min(last),
            (ListKey::PageUp, Some(at)) => at.saturating_sub(page),
            (ListKey::PageDown, Some(at)) => (at + page).min(last),
            (ListKey::Toggle, Some(at)) => {
                changed = self.toggle(at);
                at
            }
            (ListKey::Right, Some(at)) => match self.row(at) {
                Some(row) if row.open => (at + 1).min(last),
                _ => {
                    changed = self.toggle(at);
                    at
                }
            },
            (ListKey::Left, Some(at)) => match self.row(at) {
                Some(row) if row.open => {
                    changed = self.toggle(at);
                    at
                }
                _ => self.parent(at).unwrap_or(at),
            },
        };
        Keyed {
            current: Some(to),
            changed,
        }
    }
}

/// The rows as a Slint model, each made into the window's type when it is
/// drawn. Empty until a list is set.
pub struct RowsModel<T> {
    rows: RefCell<Option<ErrorRows>>,
    data: fn(&ErrorRow) -> T,
    notify: slint::ModelNotify,
}

impl<T> RowsModel<T> {
    pub fn new(data: fn(&ErrorRow) -> T) -> RowsModel<T> {
        RowsModel {
            rows: RefCell::new(None),
            data,
            notify: slint::ModelNotify::default(),
        }
    }

    pub fn set(&self, rows: ErrorRows) {
        *self.rows.borrow_mut() = Some(rows);
        self.notify.reset();
    }

    /// Frees the list.
    pub fn clear(&self) {
        *self.rows.borrow_mut() = None;
        self.notify.reset();
    }

    /// Runs `change` on the rows and, if it says they changed, has the list
    /// drawn anew. A reset keeps the scroll position and makes only the rows
    /// in view, however many were added.
    pub fn change(&self, change: impl FnOnce(&mut ErrorRows) -> bool) -> bool {
        let changed = self.rows.borrow_mut().as_mut().is_some_and(change);
        if changed {
            self.notify.reset();
        }
        changed
    }

    pub fn read<R>(&self, read: impl FnOnce(&ErrorRows) -> R) -> Option<R> {
        self.rows.borrow().as_ref().map(read)
    }
}

impl<T: 'static> slint::Model for RowsModel<T> {
    type Data = T;

    fn row_count(&self) -> usize {
        self.read(ErrorRows::len).unwrap_or(0)
    }

    fn row_data(&self, row: usize) -> Option<T> {
        self.read(|rows| rows.row(row))
            .flatten()
            .map(|r| (self.data)(&r))
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}

/// The characters a label keeps at its end, however narrow the window.
const TAIL: usize = 24;
/// Labels up to this many characters are one piece.
const SHORT: usize = 32;

/// A folder or path as two pieces, so that it can be elided in the middle:
/// the first is cut when there is no room, the second is shown whole. The
/// second is the last name with its separator, or the end of a long one.
pub fn split_label(label: &str) -> (String, String) {
    let chars = label.chars().count();
    if chars <= SHORT {
        return (label.into(), String::new());
    }
    let nth_last = |n: usize| label.char_indices().nth_back(n - 1).map_or(0, |(i, _)| i);
    let windows = label.starts_with(r"\\") || label.get(1..3) == Some(":\\");
    let separator = label.rfind(|c| c == '/' || (windows && c == '\\'));
    let at = separator
        .filter(|&i| i > 0 && i >= nth_last(TAIL))
        .unwrap_or_else(|| nth_last(TAIL));
    (label[..at].into(), label[at..].into())
}

/// The characters of a line of a row's tooltip.
const TOOLTIP_LINE: usize = 48;
/// The lines a tooltip shows of each end of a text longer than twice as many.
const TOOLTIP_ENDS: usize = 4;

/// A row's full text in lines, as a tooltip does not break a path (it has no
/// spaces) and runs off the window instead. A line ends after a separator or
/// a space when there is one.
pub fn tooltip_text(text: &str) -> String {
    let mut lines = Vec::new();
    let mut rest = text;
    while let Some((end, _)) = rest.char_indices().nth(TOOLTIP_LINE) {
        let cut = rest[..end]
            .rfind(['/', '\\', ' '])
            // one near the start would leave a line almost empty
            .filter(|&i| i >= end / 2)
            .map_or(end, |i| i + 1);
        lines.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    lines.push(rest);
    if lines.len() > 2 * TOOLTIP_ENDS {
        lines.splice(TOOLTIP_ENDS..lines.len() - TOOLTIP_ENDS, ["\u{2026}"]);
    }
    lines.join("\n")
}

/// "171,701 errors".
pub fn count_label(errors: usize) -> String {
    // TODO(fluent)
    match errors {
        1 => "1 error".into(),
        n => format!("{} errors", count_text(n as u64)),
    }
}

/// Time allowed for fetching a Server's list.
const TIMEOUT: Duration = Duration::from_secs(60);
/// The most bytes of compressed list taken from a Server; 200,000 errors are
/// a few MiB.
const MAX_BODY: u64 = 64 << 20;

/// Why there is no list to show. Its message is what the window says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadProblem {
    /// No errors were stored for the last Update, or the Database is gone.
    NoList,
    Damaged,
    UnknownVersion,
    TooLarge,
    /// The local file could not be read.
    Unreadable(String),
    SignedOut,
    NotAllowed,
    Unreachable,
    Certificate,
    /// Another HTTP status.
    Status(u16),
}

impl std::fmt::Display for LoadProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // TODO(fluent)
        match self {
            LoadProblem::NoList => f.write_str("There is no error list for the last Update."),
            LoadProblem::Damaged => f.write_str("The error list is damaged."),
            LoadProblem::UnknownVersion => {
                f.write_str("The error list was written by a newer version of locate64.")
            }
            LoadProblem::TooLarge => f.write_str("The error list is too large to show."),
            LoadProblem::Unreadable(why) => write!(f, "Cannot read the error list: {why}."),
            LoadProblem::SignedOut => f.write_str("Not signed in to the Server."),
            LoadProblem::NotAllowed => {
                f.write_str("Only the Admin of the Server may see the errors.")
            }
            LoadProblem::Unreachable => f.write_str("The Server cannot be reached."),
            LoadProblem::Certificate => f.write_str("The Server's certificate is not trusted."),
            LoadProblem::Status(status) => write!(f, "The Server answered {status}."),
        }
    }
}

/// What a load that failed does to the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// The message takes the place of the list.
    Replace(String),
    /// The list stays, and the message is noted above it.
    Note(String),
}

/// `shown` says whether a list is on screen. One that could not be read again
/// stays, unless there is no list any more.
pub fn load_failed(problem: &LoadProblem, shown: bool) -> Failed {
    if shown && *problem != LoadProblem::NoList {
        Failed::Note(problem.to_string())
    } else {
        Failed::Replace(problem.to_string())
    }
}

fn decode(bytes: &[u8]) -> Result<ErrorList, LoadProblem> {
    read_error_list(bytes).map_err(|e| match e {
        ErrorListError::Damaged => LoadProblem::Damaged,
        ErrorListError::UnknownVersion(_) => LoadProblem::UnknownVersion,
        ErrorListError::TooLarge => LoadProblem::TooLarge,
    })
}

/// The stored Error list of a local Database. One that names another Index
/// version than the Index has is left from an earlier Update.
pub fn load_local(data_dir: &Path, database: &str) -> Result<ErrorList, LoadProblem> {
    let bytes = std::fs::read(error_list_path(data_dir, database)).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => LoadProblem::NoList,
        _ => LoadProblem::Unreadable(e.to_string()),
    })?;
    let list = decode(&bytes)?;
    if belongs_to_index(data_dir, database, list.index_version) {
        Ok(list)
    } else {
        Err(LoadProblem::NoList)
    }
}

/// The stored Error list of a Database of the Server at `url`, with the token
/// and pin `config_text` has for it.
pub fn load_server(
    transport: &dyn Transport,
    secrets: &dyn TokenStore,
    config_text: &str,
    url: &str,
    database: &str,
) -> Result<ErrorList, LoadProblem> {
    let server = Config::parse_servers_lenient(config_text)
        .ok()
        .and_then(|(servers, _)| servers.into_iter().find(|s| s.url == url))
        .ok_or(LoadProblem::SignedOut)?;
    let token = secrets
        .token(url, server.token_storage)
        .ok_or(LoadProblem::SignedOut)?;
    let path = format!(
        "/api/v1/admin/databases/{}/errors",
        percent_encode_component(database)
    );
    let mut request = Request::new(Method::Get, endpoint(url, &path), TIMEOUT)
        .bearer(&token)
        .max_body(MAX_BODY);
    if let Some(pin) = server.tls_fingerprint {
        request = request.pinned(pin);
    }
    let reply = transport.send_bytes(&request).map_err(|e| match e {
        TransportError::Failed(_) => LoadProblem::Unreachable,
        TransportError::TooLarge => LoadProblem::TooLarge,
        TransportError::Untrusted { .. } | TransportError::Changed { .. } => {
            LoadProblem::Certificate
        }
    })?;
    match reply.status {
        200 => decode(&reply.body),
        401 => Err(LoadProblem::SignedOut),
        403 => Err(LoadProblem::NotAllowed),
        404 => Err(LoadProblem::NoList),
        status => Err(LoadProblem::Status(status)),
    }
}

/// Copies `text` with `copy` and says how it went. A clipboard that takes at
/// most `limit` bytes is not offered more: it would serve nothing while the
/// copy seemed to have worked. `local` is the Database of a local list.
pub fn copy_text(
    text: &str,
    limit: Option<usize>,
    local: Option<&str>,
    copy: impl FnOnce(&str) -> Result<(), PlatformError>,
) -> String {
    if limit.is_some_and(|limit| text.len() > limit) {
        // TODO(fluent)
        return match local {
            Some(name) => {
                let plain = name
                    .chars()
                    .all(|c| c.is_alphanumeric() || "-_.".contains(c));
                let quote = if plain { "" } else { "\"" };
                // short: the command has to fit the narrowest window
                format!("Too large. Filter, or run: locate64 errors {quote}{name}{quote}")
            }
            None => "Too large to copy. Filter the list first.".into(),
        };
    }
    // TODO(fluent)
    match copy(text) {
        Ok(()) => "Copied".into(),
        Err(e) => {
            tracing::warn!("cannot copy the Error list: {e:?}");
            "Cannot copy to the clipboard.".into()
        }
    }
}
