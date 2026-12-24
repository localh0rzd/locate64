//! The search-window model: all search-window behaviour, free of I/O and UI.
//!
//! The host feeds it [`SearchWindowEvent`]s, reads the [`ViewState`] and drains
//! [`SearchWindowCommand`]s to execute. Time only enters as events.

mod chips;
mod facts;
mod hits;
mod narrow;
mod order;
mod saved;
mod web;
pub(crate) mod wire;

use crate::hit::Hit;
pub use crate::message::{Message, MessageArg};
use crate::query::{ModifierName, Query, QueryErrorKind};
use crate::remap::{RemappedPrefix, remap_path};
use crate::search::{Direction, Order, SortKey, compare_hits, hit_fold_key, hit_fold_key_into};
use crate::server_token::normalise_server_url;
use crate::update_control::{UpdateAccess, UpdateControl};
pub use crate::viewer::Viewer;
use crate::window_state::WindowState;
use crate::zone::QueryZone;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::SystemTime;

pub use crate::remap::RemapRule;
pub use crate::update_control::{ProgressReport, UpdateOutcome, UpdateRowView};
pub use crate::update_progress::{UpdatePhase, UpdateProgress};
pub use chips::{Chip, ChipState, ChipView};
use facts::{Carry, Facts, FactsJob, Known};
use hits::Hits;
use narrow::NarrowState;
use order::{Discarded, OrderJob, RowOrder};
pub use saved::{
    CheatSheetEntry, MAX_SAVED_SEARCH_NAME_CHARS, START_PANEL_HISTORY, SavedSearch, SavedSearchKey,
    SavedSearchStore, StartPanel,
};
pub use web::{
    DatabaseStorage, Header, Language, LanguageChoice, SearchLocally, StorageEstimate,
    SyncConfirmation, SyncTrigger, UserMenuItem,
};
pub use wire::{
    saved_search_from_json, saved_search_to_json, view_settings_from_json, view_settings_to_json,
};

/// Typing pause before a local search starts.
const LOCAL_DEBOUNCE_MS: u32 = 150;
/// Typing pause before a Server search starts.
const SERVER_PAUSE_MS: u32 = 400;
/// Most Hits one local search may hand to the window: a performance cap of
/// the host, not a limit of the Index. Hosts search for this many plus one,
/// to learn whether the result was capped.
pub const LOCAL_HIT_LIMIT: usize = 10_000;

/// Most Queries History keeps. Hosts that persist History should cap it at
/// the same number.
pub const HISTORY_LIMIT: usize = 100;
/// Smallest and largest thumbnail size (pixels), and the default.
pub const MIN_THUMBNAIL_SIZE: u32 = 48;
pub const MAX_THUMBNAIL_SIZE: u32 = 320;
pub const DEFAULT_THUMBNAIL_SIZE: u32 = 128;
/// Smallest and largest Preview pane width (pixels), and the default.
pub const MIN_PREVIEW_WIDTH: u32 = 200;
pub const MAX_PREVIEW_WIDTH: u32 = 900;
pub const DEFAULT_PREVIEW_WIDTH: u32 = 360;
/// How long a search's Hits must stand before its Query counts as used.
const HISTORY_PAUSE_MS: u32 = 2000;

/// Identifies a Source within one search window.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct SourceId(String);

impl SourceId {
    /// A Source id from its name.
    pub fn new(id: impl Into<String>) -> SourceId {
        SourceId(id.into())
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The id of a Server's Database as a Source: unique across Servers and
/// local Databases. The URL is taken in its normal form.
pub fn server_source_id(server_url: &str, database: &str) -> SourceId {
    SourceId::new(format!(
        "{database}@{}",
        crate::server_token::normal_url(server_url)
    ))
}

/// A place Hits come from: a local Database or a Database on a Server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    id: SourceId,
    kind: SourceKind,
    /// The Server's name, for grouping its Databases; `None` for local Sources.
    server: Option<String>,
    /// The Database's own name, as the sidebar shows it. For a Server Source
    /// this is the Server's Database name: Hit links (`db=`, and so `/open`)
    /// are built from it, so it must stay that name.
    display_name: String,
    /// The viewer of this Server is the Guest (a native window can hold a
    /// guest Server next to a User's). Always `false` for local Sources.
    guest: bool,
    /// The Database is marked for syncing in the config (native): its row
    /// offers "Sync now". Has no effect for a local Source or a guest Server's.
    marked_for_sync: bool,
}

impl Source {
    /// The name the Source column shows: the Database name, with the Server
    /// in brackets for a Server's Database.
    fn column_name(&self) -> String {
        match &self.server {
            Some(server) => format!("{} ({server})", self.display_name),
            None => self.display_name.clone(),
        }
    }
}

/// Where a Source is searched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum SourceKind {
    /// A local Database, searched by Local search.
    Local,
    /// A Database on a Server, searched by Server search, or by Local search
    /// of its Synced index while the Server is unreachable, or (web) while
    /// "search locally" is on and the Database is synced.
    Server,
}

impl Source {
    /// A local Database Source with the given id.
    pub fn local(id: impl Into<String>) -> Source {
        let id = SourceId::new(id);
        Source {
            kind: SourceKind::Local,
            server: None,
            display_name: id.as_str().to_string(),
            guest: false,
            marked_for_sync: false,
            id,
        }
    }

    /// A Database on a Server, searched by Server search.
    pub fn server(
        id: impl Into<String>,
        server: impl Into<String>,
        display_name: impl Into<String>,
    ) -> Source {
        Source {
            id: SourceId::new(id),
            kind: SourceKind::Server,
            server: Some(server.into()),
            display_name: display_name.into(),
            guest: false,
            marked_for_sync: false,
        }
    }

    /// Marks the Database as one the config syncs (export-sync/12): its row
    /// offers "Sync now". Ignored for a guest Server's Database, which has no
    /// account to sync with.
    pub fn marked_for_sync(mut self) -> Source {
        self.marked_for_sync = true;
        self
    }

    /// Whether "Sync now" is offered for this Source.
    fn can_sync_now(&self) -> bool {
        self.kind == SourceKind::Server && self.marked_for_sync && !self.guest
    }

    /// Marks the Source's Server as one the viewer uses as the Guest: its
    /// menu is the Guest's and the window keeps no account storage or Admin
    /// features for it.
    pub fn as_guest(mut self) -> Source {
        self.guest = true;
        self
    }
}

/// A Database of a Server as the host lists it (see
/// [`SearchWindowEvent::ServerDatabasesChanged`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ListedDatabase {
    /// The Source's id.
    pub id: SourceId,
    /// The Database's name, as the sidebar shows it.
    pub display_name: String,
    /// The config marks the Database for syncing (native hosts): its row
    /// offers "Sync now". Follows the config while the window is open.
    #[serde(default)]
    pub marked_for_sync: bool,
}

/// Platform inputs.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct Platform {
    /// Running on macOS: Cmd replaces Ctrl in every shortcut, and Ctrl
    /// chords do nothing.
    pub macos: bool,
    /// Running in the browser rather than natively. The web Action bar has
    /// Download and a `locate64://` link instead of the file actions.
    pub web: bool,
    /// The host can search locally what it syncs from a Server (web: OPFS
    /// Synced indexes). When false the model leaves `search_locally` empty on
    /// every Source row, never emits `LookUpExportSize`, `SyncSource`,
    /// `CancelSync` or `DiscardSyncedIndex`, and ignores
    /// `SearchLocallyToggled` and `SyncRequested`. Native hosts leave it off.
    pub local_search: bool,
    /// The viewer (User or Guest) has the `content` Permission (web: enables Download).
    pub content_permission: bool,
    /// The connection is metered (`saveData` or a slow effective type): sync
    /// is never started automatically (web).
    pub metered_connection: bool,
    /// The Server's name, for the web header.
    pub server_name: Option<String>,
    /// The language in use.
    pub language: Language,
    /// The host can put files on the clipboard as files (native): without it
    /// Copy as file is disabled.
    pub can_copy_files: bool,
    /// The host can start an OS drag of files (native): without it dragging
    /// out does nothing.
    pub can_drag_out: bool,
    /// The host can show the OS's own file menu (Windows: Explorer) for the
    /// selection (native): without it the context menu has no such item.
    pub can_shell_menu: bool,
    /// A phone-sized web layout: no Details table, Sources and Preview are
    /// sheets of which one shows at a time (`ViewState::sheet`), and the Query
    /// is never focused by the window itself (that raises the soft keyboard).
    /// The host sets it from the screen when it builds the window and tells
    /// the model when the screen changes (`PhoneLayoutChanged`); native hosts
    /// leave it off.
    pub phone: bool,
    /// The searcher's IANA time zone (the browser's
    /// `Intl.DateTimeFormat().resolvedOptions().timeZone`, or the system's):
    /// the Query time zone of narrowing on held Hits, which must agree with
    /// the zone the host sends with its Server searches (ADR 0013). `None`
    /// or an unknown name means UTC.
    pub time_zone: Option<String>,
    /// How many used Queries History keeps (the Settings History limit; 0
    /// keeps none). `None` is [`HISTORY_LIMIT`].
    pub history_limit: Option<u32>,
    /// Who the window is shown to. The Guest has no account features: no
    /// account Saved searches, API tokens or Update controls; its History and
    /// Saved searches stay local, and its header offers Sign in.
    pub viewer: Viewer,
    /// The signed-in User's name, for the web header (`GET /api/v1/user`).
    pub user: Option<String>,
    /// The provider account behind an admin-group OIDC sign-in (the User is
    /// `admin`): the header then reads `admin (account)`.
    pub oidc_account: Option<String>,
}

/// Whether `modifiers` are the shortcut modifier: Ctrl, or Cmd on macOS, and
/// no other of the two. With Alt held too, Ctrl is AltGr (Windows) composing
/// a character, not a shortcut.
pub fn command_modifier(modifiers: Modifiers, macos: bool) -> bool {
    if modifiers.alt {
        return false;
    }
    if macos {
        modifiers.meta && !modifiers.ctrl
    } else {
        modifiers.ctrl && !modifiers.meta
    }
}

/// The identity of a Hit across re-sorts, pages and Streaming batches: its
/// Source and Published path (never a row index).
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct HitKey {
    /// The Source the Hit came from.
    pub source: SourceId,
    /// The Published path.
    pub published_path: String,
}

impl HitKey {
    /// The key of the Hit with `published_path` in `source`.
    pub fn new(source: SourceId, published_path: impl Into<String>) -> HitKey {
        HitKey {
            source,
            published_path: published_path.into(),
        }
    }
}

/// How a click on a row combines with the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum ClickModifier {
    /// A plain click: select only this Hit and make it the anchor.
    Plain,
    /// Ctrl (Cmd on macOS) click: toggle this Hit and make it the anchor.
    Toggle,
    /// Shift click: select the range from the anchor to this Hit.
    Range,
}

/// A key, platform-neutral. Letters and digits are `Char` (case does not
/// matter for shortcuts); Space is its own key because it is a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum Key {
    /// A character key.
    Char(char),
    /// The Space bar.
    Space,
    /// Enter / Return.
    Enter,
    /// Esc.
    Escape,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Home.
    Home,
    /// End.
    End,
    /// The F10 key.
    F10,
    /// The Menu (context-menu) key.
    Menu,
    /// Tab.
    Tab,
}

/// The modifier keys held with a [`Key`]. `meta` is Cmd on macOS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct Modifiers {
    /// Ctrl.
    pub ctrl: bool,
    /// Shift.
    pub shift: bool,
    /// Alt / Option.
    pub alt: bool,
    /// Cmd on macOS, the Windows key elsewhere.
    pub meta: bool,
}

/// Where keyboard focus is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Focus {
    /// The Query field.
    #[default]
    Query,
    /// The results list.
    Results,
    /// A side panel (the sidebar).
    Panel,
}

/// A command of the window's menu bar. The host sends it for the menu item,
/// the gear and (through the keyboard model) the shortcut alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum MenuAction {
    /// Tools ▸ Settings, the gear, Ctrl+,. Emits `OpenSettings`.
    Settings,
    /// Tools ▸ Add a folder…: emits `OpenAddFolder` for a Server the viewer
    /// administers, and nothing otherwise.
    AddFolder,
}

/// The results view (Ctrl+1/2/3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    /// Columns.
    #[default]
    Details,
    /// A compact list.
    List,
    /// Large thumbnails.
    Thumbnails,
}

/// The view settings the host remembers: per Database (handed back when that
/// Database is the active scope) and per Saved search (carried by it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewSettings {
    /// The results view.
    pub view: ViewMode,
    /// The optional Details columns shown, in the order they were added.
    pub optional_columns: Vec<Column>,
    /// How the Hits are ordered.
    pub sort: Order,
    /// Whether the Preview pane is open.
    pub preview_open: bool,
    /// The Preview pane's width in pixels.
    pub preview_width: u32,
    /// The thumbnail size in pixels (used in Thumbnails view).
    pub thumbnail_size: u32,
}

impl ViewSettings {
    /// The settings with a sort their columns cannot show replaced by Ranked.
    fn normalised(mut self) -> ViewSettings {
        if !sortable_with(self.sort, &self.optional_columns) {
            self.sort = Order::Ranked;
        }
        self
    }

    /// The settings with sizes clamped to their ranges and the optional
    /// columns de-duplicated and stripped of default columns.
    pub fn sanitized(mut self) -> ViewSettings {
        self.preview_width = self
            .preview_width
            .clamp(MIN_PREVIEW_WIDTH, MAX_PREVIEW_WIDTH);
        self.thumbnail_size = self
            .thumbnail_size
            .clamp(MIN_THUMBNAIL_SIZE, MAX_THUMBNAIL_SIZE);
        let mut columns: Vec<Column> = Vec::new();
        for column in self.optional_columns {
            ColumnOp::Added(column).apply(&mut columns);
        }
        self.optional_columns = columns;
        self
    }
}

impl Default for ViewSettings {
    fn default() -> ViewSettings {
        ViewSettings {
            view: ViewMode::Details,
            optional_columns: Vec::new(),
            sort: Order::Ranked,
            preview_open: false,
            preview_width: DEFAULT_PREVIEW_WIDTH,
            thumbnail_size: DEFAULT_THUMBNAIL_SIZE,
        }
    }
}

/// An Action bar / context-menu item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Action {
    /// Open the file (native).
    Open,
    /// Reveal the file in the file manager (native).
    OpenFolder,
    /// Copy the (remapped) paths.
    CopyPath,
    /// Open with ▸ another application (native).
    OpenWith,
    /// Put the files on the clipboard as files (native).
    CopyAsFile,
    /// The OS's own file menu for the files (native, context menu only).
    ExplorerMenu,
    /// Download from the Server (web).
    Download,
    /// Copy Hit links (web: every Hit; native: offered only when every
    /// selected Hit comes from a Server).
    CopyLink,
    /// Open the Hit's Web link in the browser. Present only when the one
    /// selected Hit has a Web link.
    OpenWebLink,
    /// Copy the Web links of the selected Hits. Present only when every
    /// selected Hit has one.
    CopyWebLink,
    /// Open the Web folder link of the one selected Hit (the link to the
    /// folder holding it). Present only when that Hit has one.
    OpenWebFolderLink,
    /// Copy the distinct Web folder links of the selected Hits. Present only
    /// when every selected Hit has one.
    CopyWebFolderLink,
    /// "Add a web link for me…" on a folder: a User's own Web link, prefilled
    /// with the folder's Published path. In the context menu only.
    AddWebLink,
}

/// An Action bar item with its enablement.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ActionItem {
    /// The action.
    pub action: Action,
    /// Whether it can be invoked.
    pub enabled: bool,
    /// Why it cannot, when disabled.
    pub disabled_reason: Option<Message>,
}

/// A selected Hit as an action's target.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ActionTarget {
    /// The Source of the Hit.
    pub source: SourceId,
    /// The Published path.
    pub published_path: String,
    /// The Server of the Hit's Source, as given to [`Source::server`]; `None` for local Sources.
    pub server: Option<String>,
    /// The path on this machine: remapped for a Server Hit a rule matches, otherwise as shown.
    pub path: String,
}

/// A Server Hit to link to, with the Server it is on.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ServerHitLink {
    /// The Server, as given to [`Source::server`].
    pub server: String,
    /// The Hit.
    pub link: crate::HitLink,
}

/// The selection as shown in the status bar.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Selection {
    /// How many shown Hits are selected.
    pub count: u64,
    /// Sum of their sizes in bytes: each Hit's own size, folders at their Folder size.
    pub total_size: u64,
}

/// What the host found out about a local path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum PathState {
    /// The path exists.
    Exists,
    /// The path does not exist.
    Missing,
    /// The path could not be checked (an unmounted share, a permission error).
    Unreachable,
}

/// Where a path check stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Existence {
    /// Asked of the host in batch number `.0`, no answer yet.
    Requested(u64),
    Answered(PathState),
}

/// A selected row: the Source's position and the Hit's index in it.
type Pick = (u32, u32);

/// The selected Hits: the ones named, and after Select all every Hit the checked Sources held
/// then (no key per Hit, so a million Hits are selected at once). Where a Source's Hits are replaced
/// or cleared its share is carried on by the Hits' path hashes (`carry_source`): indexes mean other
/// Hits then.
#[derive(Default)]
struct SelectedSet {
    /// Tells this selection from those before it (a carry under way belongs to one).
    serial: u64,
    keys: HashSet<HitKey>,
    all: Option<AllSelected>,
    /// Per Source, the Published paths' hashes of Hits a Select all held before their Source's
    /// Hits were replaced: such Hits are selected where they come back.
    carried: HashMap<SourceId, HashSet<u64>>,
}

/// Select all: Hit `i` of the Source at `pos` is selected while `i < lens[pos]`, unless in `except`.
struct AllSelected {
    lens: Vec<usize>,
    except: HashSet<HitKey>,
}

impl SelectedSet {
    fn new(keys: HashSet<HitKey>, all: Option<AllSelected>) -> SelectedSet {
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        SelectedSet {
            serial: SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            keys,
            all,
            carried: HashMap::new(),
        }
    }

    fn only(key: HitKey) -> SelectedSet {
        SelectedSet::new(HashSet::from([key]), None)
    }

    fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.all.is_none() && self.carried.is_empty()
    }

    /// How many Hits are named, by key or carried.
    fn named(&self) -> usize {
        self.keys.len() + self.carried.values().map(HashSet::len).sum::<usize>()
    }

    fn covers(&self, pos: usize, i: usize) -> bool {
        self.all
            .as_ref()
            .is_some_and(|a| a.lens.get(pos).is_some_and(|&n| i < n))
    }
}

/// How many named Hits are looked up one by one before the rows are scanned instead.
const FEW_SELECTED: usize = 256;

/// A row with what the model needs besides what renderers see.
struct RowData {
    row: Row,
}

/// How many screens of rows [`SearchWindow::view_window`] adds on either side of the visible ones.
pub const VIEW_WINDOW_MARGIN: usize = 2;
/// How many rows [`SearchWindow::view_window`] adds on either side besides those screens.
pub const VIEW_WINDOW_MIN_MARGIN: usize = 100;

/// Where the Hits of each Source are, by the hash of their Published path: what finds a [`HitKey`]'s Hit
/// without a pass over all of them. It follows the Hits being added and starts again when they change.
#[derive(Default)]
struct HitIndex {
    epoch: u64,
    /// Per Source position: how many Hits are indexed, and the first Hit of each path hash.
    sources: Vec<(usize, HashMap<u64, u32>)>,
}

/// [`SearchWindow::pick_path`] under `remap_rules` (Remap rules per Server).
fn path_with<'a>(
    remap_rules: &'a HashMap<String, Vec<RemapRule>>,
    state: &'a SourceState,
    hit: &'a Hit,
) -> (Cow<'a, str>, bool) {
    let rules = match (&state.source.server, state.source.kind) {
        (Some(server), SourceKind::Server) => remap_rules.get(&server_key(server)),
        _ => None,
    };
    match rules {
        None => (
            Cow::Borrowed(hit.published_path()),
            state.source.kind == SourceKind::Local,
        ),
        Some(rules) => {
            let (path, prefix) = remap_path(rules, hit.published_path());
            (
                Cow::Owned(path),
                state.source.kind == SourceKind::Local || prefix.is_some(),
            )
        }
    }
}

fn path_hash(path: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    hasher.finish()
}

/// What the window has done for its rows, to see that an event costs what the rows shown cost and
/// not what all the Hits cost (see [`SearchWindow::work`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// Rows built (a [`Row`] clones its Hit).
    pub rows_built: u64,
    /// Display orders made from all the Hits.
    pub orders_sorted: u64,
    /// Display orders made by merging added Hits into the one before.
    pub orders_merged: u64,
    /// Hits put through a sort, by either.
    pub hits_ordered: u64,
    /// Hits looked at one by one to find a Hit by its path (a shared hash only).
    pub hits_scanned: u64,
    /// Rows or named Hits walked to find the selected ones (once per change of the selection).
    pub picks_walked: u64,
}

#[derive(Default)]
struct WorkCounters {
    rows_built: std::sync::atomic::AtomicU64,
    orders_sorted: std::sync::atomic::AtomicU64,
    orders_merged: std::sync::atomic::AtomicU64,
    hits_ordered: std::sync::atomic::AtomicU64,
    hits_scanned: std::sync::atomic::AtomicU64,
    picks_walked: std::sync::atomic::AtomicU64,
}

fn count(counter: &std::sync::atomic::AtomicU64, by: usize) {
    counter.fetch_add(by as u64, std::sync::atomic::Ordering::Relaxed);
}

/// Something that happened, reported by the host.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum SearchWindowEvent {
    /// The window opened: ask the host for the stored view settings of the
    /// active Database (see [`SearchWindowCommand::LoadViewSettings`], which a
    /// change of the active Database emits as well). Hosts send it right
    /// after constructing the window; until the answer arrives nothing is
    /// persisted, and the user's changes are kept over the answer.
    Opened,
    /// A view was chosen in the view switcher.
    ViewSwitched(ViewMode),
    /// The thumbnail size slider moved. Ignored outside Thumbnails view.
    /// Hosts send it when the drag ends, not per pixel: every change is persisted.
    ThumbnailSizeChanged(u32),
    /// The Preview pane was toggled (Space, or the toolbar button).
    PreviewToggled,
    /// A small screen starts with the sidebar and the Preview closed. Only
    /// for this session: the stored `preview_open` is neither changed nor
    /// written (`PersistViewSettings` is not emitted); the next
    /// `PreviewToggled` opens the Preview and stores that, as any toggle.
    PanesStartClosed,
    /// The Preview pane was resized. Hosts send it when the drag ends, not per
    /// pixel: every change is persisted.
    PreviewWidthChanged(u32),
    /// Answer to [`SearchWindowCommand::LoadViewSettings`]: what is stored for
    /// the Database, `None` if nothing is (defaults apply). Ignored unless a
    /// load for that Database is pending (a late or duplicate answer).
    ViewSettingsLoaded {
        /// The Database.
        database: SourceId,
        /// The stored settings.
        settings: Option<ViewSettings>,
    },
    /// ☆ was pressed: save the current Query with its view settings as a
    /// Saved search in `store` (the host's dialog chooses the store and the
    /// name; Ctrl+S skips it and saves locally under the Query text), replacing
    /// one of the same name there. Ignored for an empty or malformed Query, or
    /// an account of a Server that is not a Source or cannot be reached. The
    /// name is cut to [`MAX_SAVED_SEARCH_NAME_CHARS`]. The new Saved search
    /// becomes the one in use. While the Database's stored view settings are
    /// still loading it saves the settings shown; the Database's answer then
    /// waits behind the Saved search, like when one is chosen.
    SaveSearchRequested {
        /// The name; the Query text when `None` or blank.
        name: Option<String>,
        /// Where to store it (see `ViewState::save_targets`).
        store: SavedSearchStore,
    },
    /// The Saved searches of a store, loaded by the host (local ones at
    /// startup, a Server's when its account is reached). Replaces that
    /// store's earlier ones.
    SavedSearchesLoaded {
        /// The store they come from.
        store: SavedSearchStore,
        /// The Saved searches; their `store` is taken to be `store`.
        searches: Vec<SavedSearch>,
        /// Entries the host could not read (or a whole unreadable file,
        /// counted as one); they are counted in `saved_search_notice` with
        /// the ones the model rejects.
        skipped: u64,
    },
    /// A Saved search was chosen (sidebar or Start panel): it restores its
    /// view settings, becomes the Query and runs at once. Ignored if unknown.
    SavedSearchChosen(SavedSearchKey),
    /// The host stored a Saved search (answer to `SaveSearch`; every one is
    /// answered with this or `SaveSearchFailed`). `key` is the one sent. `id`
    /// is the Server's id of an account Saved search it created (a local one
    /// has none). A change made meanwhile is sent as one update now. Ignored
    /// if no save of `key` is unanswered.
    SaveSearchStored {
        /// The Saved search, as it was sent.
        key: SavedSearchKey,
        /// The Server's id, for an account Saved search.
        id: Option<i64>,
    },
    /// Storing a Saved search failed: the entry goes back to the last
    /// version the host confirmed (removed if it was new), changes made
    /// since are dropped, and `saved_search_notice` says so. Ignored if no
    /// save of `key` is unanswered.
    SaveSearchFailed {
        /// The Saved search, as it was sent.
        key: SavedSearchKey,
    },
    /// A Server's Remap rules were loaded or edited, in priority order (the
    /// first rule that matches a Published path wins, ADR-0006). They apply
    /// to Hits of that Server's Sources only; local Hits are never remapped.
    RemapRulesChanged {
        /// The Server, as in [`Source::server`] (URL form is normalised on both sides).
        server: String,
        /// The rules, replacing that Server's earlier ones.
        rules: Vec<RemapRule>,
    },
    /// The language in use changed (Settings or the config file); native hosts
    /// send it, the web header's picker sends `LanguageChosen`. Emits nothing.
    LanguageChanged(Language),
    /// A row was clicked.
    HitClicked {
        /// The Hit.
        hit: HitKey,
        /// Which modifier was held.
        modifier: ClickModifier,
    },
    /// A Hit link was followed and the route said `Open` (see
    /// [`crate::HitLink::route`]): only the link's Database is checked, the
    /// Query becomes the one that matches exactly that Hit and runs at once,
    /// and when the Hit arrives it is selected and its Preview opens. When
    /// the search settles without it, `ViewState::hit_link_gone` is set.
    /// Ignored in effect when the Database is not a Source (the same
    /// message). The next Query or Source change by the user ends the wait.
    HitLinkFollowed {
        /// The Hit.
        link: crate::HitLink,
    },
    /// A Hit link was followed and the route said `Gone`: the window opens
    /// as usual with `ViewState::hit_link_gone` set.
    HitLinkGone,
    /// The Viewer was asked for (Enter on a picture or video, a click on it).
    /// It opens only on the focused Hit when the Viewer can show it (a
    /// picture or a video whose content the signed-in User or Guest may see); otherwise
    /// nothing happens.
    ViewerOpened,
    /// The Viewer was closed. It also closes by itself when the focused Hit
    /// goes away or the results give way to the start panel.
    ViewerClosed,
    /// The page was reloaded with a Window state in its address (the
    /// fragment [`ViewState::window_state`] gave); hosts send it after
    /// `Opened`. The Sources it names that the viewer can see are checked and
    /// all others unchecked (when none is visible the defaults stay checked
    /// and `source_gone` says so); the Query is set and run without entering
    /// the History; the view settings are the ones it holds, whatever
    /// `ViewSettingsLoaded` answers, and are not persisted; the focused Hit
    /// is focused, selected and scrolled into view once it arrives, and shown
    /// in the Preview only if the restored Preview state is open (nothing is
    /// said when it does not arrive), and `viewer=1` then opens the Viewer on it if it can show it.
    /// On a phone the sheet it names opens, and an open sheet it does not
    /// name closes.
    WindowStateRestored {
        /// The fragment, without `#`.
        state: String,
    },
    /// A Back or Forward of the Navigation history reached an entry whose
    /// Window state is `state`, in a window that is already open. The view
    /// settings in it are ignored (and nothing is persisted). When the Query
    /// and the checked Sources are those shown nothing is searched: only the
    /// focused Hit, the Viewer and the (phone) sheet change to match.
    /// Otherwise the Sources are set and the Query runs as
    /// `WindowStateRestored` runs it, the Hit awaited the same way. An empty
    /// Query returns to the Start panel.
    WindowStateNavigated {
        /// The fragment, without `#`.
        state: String,
    },
    /// The "This Hit no longer exists or you can't see it" message was
    /// dismissed ("Back to search"): it goes, and so does the exact
    /// Query a followed link left in the field.
    HitLinkGoneDismissed,
    /// Ctrl+A: select every shown Hit.
    SelectAll,
    /// A context menu was requested on a Hit (right-click, Shift+F10 or the
    /// Menu key). A Hit outside the selection becomes the only selected Hit.
    ContextMenuRequested {
        /// The Hit.
        hit: HitKey,
    },
    /// Shift+right-click on a Hit: the OS's own file menu at once, where the
    /// host has one and it can be shown for the selection; otherwise as
    /// `ContextMenuRequested`.
    ExplorerMenuRequested {
        /// The Hit.
        hit: HitKey,
    },
    /// The context menu was closed by the host (a click outside, focus lost).
    ContextMenuDismissed,
    /// An Action bar or context-menu item was chosen. Ignored when disabled.
    ActionInvoked(Action),
    /// The Preview pane's Open button: open the Hit the pane shows (the
    /// focused one), whatever the selection is. Emits `Open` when the Hit is
    /// local or remapped; its existence is not checked first (opening a file
    /// that is gone fails in the host).
    PreviewOpenRequested,
    /// The user began dragging the selected Hits out of the window. Emits
    /// `DragOut` when the host can drag and every selected Hit has a mapped,
    /// existing local path, and nothing otherwise.
    DragOutStarted,
    /// Answer to [`SearchWindowCommand::CheckPathsExist`]. The host answers
    /// every requested path of a batch, verbatim, in one event; a path of
    /// that batch left out counts as `Unreachable`. Answers for paths not currently
    /// requested (no longer selected, or from an earlier search) are ignored.
    /// `batch` is the one of the command being answered: only paths still
    /// requested in that batch are touched, so a late answer never closes a
    /// newer request.
    PathsChecked {
        /// The batch of the `CheckPathsExist` this answers.
        batch: u64,
        /// What was found for each path.
        results: Vec<(String, PathState)>,
    },
    /// A language was chosen in the web header's picker. Ignored on native.
    /// Emits `SetLanguage`. Hosts turn a language code into a [`Language`]
    /// with [`Language::from_code`].
    LanguageChosen(Language),
    /// A menu-bar entry, the toolbar's gear or its shortcut was used.
    MenuAction(MenuAction),
    /// An item of the User menu was chosen: on web, the header's (`server` is
    /// `None`, the one Server); on native, a Server's ⋯ menu (`server` is that
    /// Server's name, as in [`Source::server`], and must be one of the
    /// Sources'). Otherwise ignored. Emits `UserMenuAction`.
    UserMenuItemChosen {
        /// The item.
        item: UserMenuItem,
        /// The Server, on native.
        server: Option<String>,
    },
    /// The "search locally" toggle of a Server's Database was switched
    /// (web only; ignored on native and for local Databases). Turning it on
    /// asks the host for the Export size (`LookUpExportSize`) and shows a
    /// confirmation; nothing is synced before `SearchLocallyConfirmed`.
    /// Turning it off discards the Synced index (`DiscardSyncedIndex`) and
    /// searches the Server again.
    SearchLocallyToggled {
        /// The Source.
        source: SourceId,
        /// The toggle's new state.
        enabled: bool,
    },
    /// The Settings page's "Search locally" list was opened (web only):
    /// asks the host for the browser's storage figures (`EstimateStorage`)
    /// and again whenever they change while it is open.
    SearchLocallyListOpened,
    /// The list was closed (Settings left, or the section went away).
    SearchLocallyListClosed,
    /// Answer to `EstimateStorage`: what the browser says it uses and may
    /// use (`None` when it cannot say), and each listed Database's Export
    /// size and stored bytes. Ignored while the list is not open.
    StorageEstimated {
        /// Bytes the origin uses.
        usage: Option<u64>,
        /// Bytes the origin may use.
        quota: Option<u64>,
        /// The Databases the host could say something about.
        databases: Vec<DatabaseStorage>,
    },
    /// Answer to `LookUpExportSize`. Ignored unless that Source is awaiting
    /// confirmation.
    ExportSizeReceived {
        /// The Source.
        source: SourceId,
        /// The Export size in bytes.
        bytes: u64,
        /// How much of it the browser already stores (a re-enabled Database),
        /// if known.
        stored_bytes: Option<u64>,
    },
    /// The Export size could not be looked up. The confirmation stays, marked
    /// as failed and not confirmable.
    ExportSizeFailed {
        /// The Source.
        source: SourceId,
    },
    /// The user confirmed the sync after seeing the Export size (also on a
    /// metered connection, where the UI warned first). Ignored unless the size
    /// is known. Emits a manual `SyncSource`.
    SearchLocallyConfirmed {
        /// The Source.
        source: SourceId,
    },
    /// The user declined: the toggle goes back off and nothing is synced.
    SearchLocallyDeclined {
        /// The Source.
        source: SourceId,
    },
    /// The host found the Database already searched locally (a Synced index
    /// from an earlier session): the toggle is on, with no confirmation and
    /// no sync.
    SearchLocallyRestored {
        /// The Source.
        source: SourceId,
        /// How long ago its Synced index was last synced, if it has one. Sent
        /// here, not as `LastSyncedChanged`, which is ignored for a Database
        /// whose toggle is off (it may report a discarded index).
        age_secs: Option<u64>,
    },
    /// The host starts loading the Synced index kept from an earlier session
    /// (web): the row shows it loading and offers no toggle until
    /// `SearchLocallyRestored` or `SearchLocallyRestoreEnded`.
    SearchLocallyRestoring {
        /// The Source.
        source: SourceId,
    },
    /// The restore of a Source ended without an index to search (none was
    /// there, the browser removed it, locate64 found it damaged and deleted
    /// it, a newer build wrote it, the Worker failed): the toggle stays off.
    SearchLocallyRestoreEnded {
        /// The Source.
        source: SourceId,
    },
    /// The host's local search of a Source failed because the engine is
    /// unavailable (not because the index is gone): the Source is searched on
    /// the Server until its next sync, and stays one the browser keeps.
    LocalSearchUnavailable {
        /// The Source.
        source: SourceId,
    },
    /// The host's local search engine (web: the Worker) began loading or
    /// assembling the Synced index of a Source, and answers nothing else
    /// until `LocalEngineFree`. Meanwhile every other locally searched Source
    /// is searched on the Server (search-window/24). Reports may overlap; each
    /// `LocalEngineFree` ends one `LocalEngineBusy`.
    LocalEngineBusy {
        /// The Source whose index is being loaded or assembled.
        source: SourceId,
    },
    /// The engine finished (or gave up) the work `LocalEngineBusy` reported
    /// for the Source. The other Sources' next Queries are searched locally again.
    LocalEngineFree {
        /// The Source.
        source: SourceId,
    },
    /// The user asked to sync a locally searched Database now (the "sync
    /// available" hint). Emits a manual `SyncSource`; ignored while syncing.
    SyncRequested {
        /// The Source.
        source: SourceId,
    },
    /// A sync of a Source made progress; `None` when none is running.
    SyncProgressChanged {
        /// The Source.
        source: SourceId,
        /// Progress, 0 to 100.
        percent: Option<u8>,
    },
    /// A sync failed.
    SyncFailed {
        /// The Source.
        source: SourceId,
    },
    /// A sync ended and its Synced index was swapped in. `LastSyncedChanged`
    /// only reports the age of the Synced index (it also ticks while a sync
    /// runs), so it never ends a sync.
    SyncFinished {
        /// The Source.
        source: SourceId,
    },
    /// The connection became metered or unmetered. Applies to the open
    /// confirmations and to every later automatic-sync decision. Becoming
    /// unmetered does not start the syncs that were flagged `sync_available`:
    /// the user starts them, or the next "Index updated" does.
    MeteredConnectionChanged(bool),
    /// The viewer's (User or Guest) `content` Permission changed while the window is
    /// open (web: the Access rules were edited). Download follows it, in the
    /// Action bar and the open context menu alike.
    ContentPermissionChanged(bool),
    /// The Server refused the content of a Hit (403 `no_content_permission`
    /// for its Preview): the Hit's row is `content_allowed: false` and its
    /// Preview locked, until the `content` Permission changes.
    ContentRefused(HitKey),
    /// The Query text was edited.
    QueryChanged(String),
    /// A debounce timer requested earlier has elapsed.
    DebounceElapsed {
        /// Search counter of the request that scheduled the timer (not an Index version).
        generation: u64,
    },
    /// Enter was pressed in the Query field: start pending searches now.
    EnterPressed,
    /// The host's answer to [`SearchWindowCommand::ScheduleWork`]: the model
    /// does another slice of the work it has left (ordering the rows,
    /// freeing discarded Hits), a few milliseconds' worth.
    WorkTick,
    /// A Server-search pause timer requested earlier has elapsed.
    ServerPauseElapsed {
        /// Search counter of the request that scheduled the timer (not an Index version).
        generation: u64,
    },
    /// One page of a Server search arrived.
    ServerPageReceived {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
        /// Offset of the page's first Hit; 0 replaces the Source's Hits, later pages append.
        offset: u64,
        /// The page's Hits, in any order.
        hits: Vec<Hit>,
        /// How many Hits the Server found in all (at most its cap), not just on this page.
        total: u64,
        /// Whether the Server capped the result.
        capped: bool,
    },
    /// The header of an NDJSON stream arrived (ADR-0005): the Server search of
    /// this Source is now in Streaming mode and has no pages. Replaces the
    /// Source's Hits.
    StreamStarted {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
    },
    /// A batch of a stream arrived: Hits in no particular order, each once.
    /// They are inserted in sorted position.
    StreamBatchReceived {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
        /// The batch's Hits.
        hits: Vec<Hit>,
    },
    /// The trailer of a stream arrived. Its totals replace the running count.
    StreamTrailerReceived {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
        /// How many Hits the Server found in all (at most its cap).
        total: u64,
        /// Whether the Server capped the result.
        capped: bool,
        /// Whether the search covered everything; `false` marks the result incomplete.
        complete: bool,
    },
    /// A stream ended without a trailer (the connection was cut off). The
    /// Hits received are kept and the result is marked incomplete.
    StreamCutOff {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
    },
    /// The Cancel action of the Streaming status bar was activated.
    StreamCancelRequested,
    /// A key was pressed. The model maps shortcuts to state changes and
    /// commands; keys it does not claim (typing in the Query field) are left
    /// to the host's text field, which reports the edit as `QueryChanged`.
    /// Esc closes the context menu, then History, then cancels a running
    /// stream, then returns focus to the Query.
    KeyPressed {
        /// The key.
        key: Key,
        /// The modifiers held.
        modifiers: Modifiers,
    },
    /// A key was pressed while the Query has the model's focus but the host's text
    /// field does not hold the keyboard (the page's focus was elsewhere): a
    /// printable character the model would leave to the field is typed at the end
    /// of the Query instead, so it is not lost; any other key is a `KeyPressed`.
    KeyPressedOutsideQueryField {
        /// The key.
        key: Key,
        /// The modifiers held.
        modifiers: Modifiers,
    },
    /// The host moved keyboard focus (a click, Tab).
    FocusChanged(Focus),
    /// The host scrolled the list. Cheap; it fires on every scroll.
    ScrollPositionChanged {
        /// Index (into the view's `rows`) of the top visible row.
        top_row: usize,
        /// How many rows are visible.
        visible_rows: usize,
    },
    /// The "↑ N new above" pill was activated: jump to the top.
    NewAboveActivated,
    /// The Thumbnails grid now holds `per_row` tiles a row (its width or the tile size
    /// changed): Up and Down move by a row of tiles.
    GridColumnsChanged {
        /// Tiles in a row; 0 is taken as 1.
        per_row: usize,
    },
    /// The last page of a Server search was received.
    ServerSearchFinished {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
    },
    /// A Source was checked or unchecked.
    SourceToggled {
        /// The Source.
        source: SourceId,
        /// Its new state.
        checked: bool,
    },
    /// A Server search failed: the Source could not be reached.
    ServerSearchFailed {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
    },
    /// A Server search was answered 429: the Server is reachable but the
    /// searches came too often. A search can get two 429 codes, the Guest's
    /// per-address `rate_limited` and `too_many_searches`, the limit on
    /// concurrent searches (per User, or per address for the Guest;
    /// `Retry-After` 1); hosts send this event for both, because the message
    /// fits both. (`too_many_streams` only /events gives, and a sign-in limit
    /// is not a search.) The Source keeps the Hits it held (a refresh) and
    /// `ViewState::rate_limited` says when to try again; Enter searches the
    /// limited Sources again.
    ServerSearchRateLimited {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
        /// The answer's `Retry-After`, in seconds.
        retry_after_secs: u64,
    },
    /// A Source's reachability was learned outside a search. The host probes
    /// unreachable Sources; going from `Unreachable` to `Reachable` re-runs the
    /// search for that Source.
    SourceHealthChanged {
        /// The Source.
        source: SourceId,
        /// Its health.
        health: SourceHealth,
    },
    /// A configured Server does not answer and none of its Databases are known
    /// (none is marked for syncing), so it has no Sources: the sidebar still
    /// shows it, as unreachable, and `ViewState::warning` names it, until
    /// `ServerDatabasesChanged` for it arrives. Native only.
    ServerUnreachable {
        /// The Server's name, as in [`Source::server`].
        server: String,
        /// Whether the connection is the Guest's (no account on the Server).
        guest: bool,
    },
    /// The browser's storage for a Source's Synced index has a problem, or
    /// has none any more (`None`). Web only; shown as a Source-health
    /// warning. It never changes what is searched.
    SourceStorageChanged {
        /// The Source.
        source: SourceId,
        /// The problem, if any.
        problem: Option<StorageProblem>,
    },
    /// A Server search was answered 401: the session or token is no longer
    /// valid (token and guest Servers alike). The Server did answer, so the
    /// Source is reachable; `ViewState::sign_in_again` says to sign in again.
    /// Same guards as `ServerSearchFailed`.
    ServerSearchUnauthorized {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
    },
    /// A sheet was dismissed (its close button, a tap outside it). Closes that
    /// sheet if it is the open one, and does nothing otherwise, so a second
    /// close for the same sheet cannot reopen or close another (phone).
    SheetClosed(Sheet),
    /// The Query field lost the page's focus (a tap elsewhere, the keyboard
    /// dismissed). On a phone the focus then rests in the results instead of
    /// the model still saying Query (which would pull it back and raise the
    /// keyboard); on a desktop nothing else changes. Autocomplete closes with it and
    /// stays closed until `QueryChanged` or `CursorMoved`.
    QueryBlurred,
    /// The screen became a phone's, or stopped being one (a rotation, a
    /// resized window): the layout changes and the session carries on. A
    /// sheet closes, and each layout keeps its own sidebar and Preview state.
    PhoneLayoutChanged(bool),
    /// The sidebar was collapsed or expanded (Ctrl+B).
    SidebarToggled,
    /// A column header was clicked: sort by it, ascending first, then reversing.
    ColumnClicked(Column),
    /// Back to Ranked order.
    SortReset,
    /// An optional column (Created, Ext, Type, Flags) was added to Details.
    ColumnAdded(Column),
    /// An optional column was removed; the default columns cannot be removed.
    ColumnRemoved(Column),
    /// A chip was set: write its modifier into the Query. An empty value
    /// clears it; `Case` and `Fold` ignore the value.
    ChipSet {
        /// The chip.
        chip: Chip,
        /// The modifier's value text, unquoted.
        value: String,
    },
    /// A chip was cleared: remove its modifier from the Query.
    ChipCleared(Chip),
    /// "+ filter" added a chip (Created, Path, Regex, Case or Fold) to the row.
    FilterChipAdded(Chip),
    /// The cursor in the Query field moved, as a character offset. To a place the model did not have,
    /// it brings back the Autocomplete list closed by `QueryBlurred`.
    CursorMoved(usize),
    /// The cursor moved without the User moving it (the field took the focus and selected its
    /// text, the program rewrote the Query): the model follows it; Autocomplete stays as it was.
    CursorSynced(usize),
    /// How long ago a Source's Synced index was last synced; `None` if it has
    /// none. For a web Server Database whose "search locally" toggle is off it
    /// is ignored (it may report a discarded or cancelled index): the host
    /// reports an existing one with `SearchLocallyRestored`.
    LastSyncedChanged {
        /// The Source.
        source: SourceId,
        /// Age in seconds.
        age_secs: Option<u64>,
    },
    /// "Update now" on a Database row.
    UpdateRequested {
        /// The Source.
        source: SourceId,
    },
    /// "Update all" on the local header.
    UpdateAllRequested,
    /// "Stop" on a Database row; the host asks first when the row said so.
    UpdateStopRequested {
        /// The Source.
        source: SourceId,
    },
    /// "Sync now" on a Server Database row marked for syncing (native). The
    /// host syncs it, or lets a running sync run once more. Not the web's
    /// `SyncRequested`.
    SyncNowRequested {
        /// The Source.
        source: SourceId,
    },
    /// An Update of a Source's Database waits its turn.
    UpdateQueued {
        /// The Source.
        source: SourceId,
    },
    /// A snapshot of a running Update, with the previous Index's Entry count
    /// and the event clock.
    UpdateProgressReported {
        /// The Source.
        source: SourceId,
        /// The snapshot, with the previous Entry count and the event clock.
        report: ProgressReport,
    },
    /// Only the phase of a running Update is known (a Server Database seen
    /// by a User who is not the Admin).
    UpdatePhaseReported {
        /// The Source.
        source: SourceId,
        /// The phase.
        phase: UpdatePhase,
    },
    /// An Update ended. For a succeeded local Update the host sends this
    /// only once the new Index is open for searching: the model searches that
    /// Source again at once.
    UpdateFinished {
        /// The Source.
        source: SourceId,
        /// How it ended.
        outcome: UpdateOutcome,
        /// Now, by the event clock.
        #[serde(with = "crate::update_progress::unix_secs")]
        now: SystemTime,
    },
    /// Whether the signed-in User is the Admin of a Server (its Databases
    /// then have Update controls and full progress).
    ServerAdminChanged {
        /// The Server's name.
        server: String,
        /// Whether the User is its Admin.
        admin: bool,
    },
    /// The account Saved searches of a Server changed (SSE `config_changed`,
    /// part `saved_searches`, from another tab or client). Emits
    /// `LoadAccountSavedSearches`; the Guest has no account and gets nothing.
    ServerSavedSearchesChanged {
        /// The Server's name, as in [`Source::server`].
        server: String,
    },
    /// The Databases the viewer sees on a Server changed (SSE `config_changed`,
    /// part `databases`, then the host read the list again): `databases` is
    /// the whole list now, in the Server's order. A Database that is gone
    /// leaves the sidebar with its Hits and its running search; a new one
    /// joins checked, and is searched at once while a search shows. Sources of
    /// other Servers, and the state of the ones that stay, are untouched.
    ServerDatabasesChanged {
        /// The Server's name, as in [`Source::server`].
        server: String,
        /// Whether the connection is the Guest's (no account on the Server).
        guest: bool,
        /// Every Database the viewer sees on it.
        databases: Vec<ListedDatabase>,
    },
    /// The local Databases of the config changed (Settings, the CLI, a hand
    /// edit): `databases` is every name now, in config order. A gone one
    /// leaves the sidebar with its Hits and selection and the status bar says
    /// so (`status-source-gone`, arg `name`); a new one joins checked and is
    /// searched at once while a search shows. Server Sources and the state of
    /// the staying ones are untouched. A rename is a removal and an addition.
    LocalDatabasesChanged {
        /// The name (and id) of every local Database.
        databases: Vec<String>,
    },
    /// "Index updated" arrived for a Source's Database: refresh its Hits.
    IndexUpdated {
        /// The Source.
        source: SourceId,
    },
    /// An autocomplete suggestion was accepted: it replaces the partial
    /// modifier at the cursor. Ignored unless it is currently suggested.
    SuggestionAccepted(String),
    /// The saved History, most recent first, loaded by the host at startup.
    HistoryLoaded(Vec<String>),
    /// The History limit of Settings changed (0 keeps none). A shorter History
    /// is cut and stored (`StoreHistory`).
    HistoryLimitChanged(u32),
    /// ↓ or Ctrl+H was pressed: open History. Ignored unless the Query is empty.
    HistoryRequested,
    /// The History dropdown was dismissed (Esc, focus lost).
    HistoryDismissed,
    /// An item of the History dropdown was chosen: it becomes the Query and
    /// runs at once. Ignored unless it is in History.
    HistoryItemChosen(String),
    /// A History pause timer requested earlier has elapsed.
    HistoryPauseElapsed {
        /// Search counter of the request that scheduled the timer (not an Index version).
        generation: u64,
    },
    /// A local search finished.
    LocalHitsReceived {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Source that was searched.
        source: SourceId,
        /// Its Hits, in any order, at most [`LOCAL_HIT_LIMIT`].
        hits: Vec<Hit>,
        /// Whether more than [`LOCAL_HIT_LIMIT`] Hits matched and the rest were dropped.
        capped: bool,
    },
    /// How long a Source's search took, as measured by the host.
    SearchTimed {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The searched Source.
        source: SourceId,
        /// Milliseconds the Source's search itself took, from the host starting
        /// it to its last answer. Excludes the typing debounce and Server pause.
        elapsed_ms: u64,
    },
}

/// A side effect the host should perform.
// RunLocalSearch carries the parsed Query; commands are short-lived.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum SearchWindowCommand {
    /// Start an Update of the Source's Database (local: queue it behind any
    /// running one; Server: the Admin's `POST`). Progress arrives as
    /// `UpdateProgressReported`, the end as `UpdateFinished`.
    StartUpdate {
        /// The Database's Source.
        source: SourceId,
    },
    /// Stop (or dequeue) the Source's Update.
    StopUpdate {
        /// The Database's Source.
        source: SourceId,
    },
    /// Tell the user how an Update ended (a desktop notification, or an
    /// in-page message on the web).
    NotifyUpdate {
        /// The Database's Source.
        source: SourceId,
        /// The Server's name; `None` for a local Database.
        server: Option<String>,
        /// How it ended.
        outcome: UpdateOutcome,
    },
    /// The Databases whose Synced index is searched locally, after that set
    /// changed (web): a host that keeps it for the next visit writes exactly
    /// this, and on its next start asks for those Synced indexes to be loaded
    /// (`SearchLocallyRestored`), taking a missing one as removed by the
    /// browser. Only a Database with a finished sync is in it, so an
    /// interrupted first sync is not expected back. Never emitted unless
    /// `Platform::local_search`.
    PersistSearchLocally {
        /// The Databases, in the window's order.
        sources: Vec<SourceId>,
    },
    /// Read the browser's storage estimate (usage and quota) and, for each
    /// of these Databases, its Export size and the bytes the browser stores
    /// of it; answer with `StorageEstimated`. Emitted while the Settings
    /// page's "Search locally" list is open (web).
    EstimateStorage {
        /// The Databases with a toggle, in the window's order.
        sources: Vec<SourceId>,
    },
    /// Look up the Database's Export size for the User, from the Server's
    /// Databases list (export-sync/05), and answer with `ExportSizeReceived`
    /// or `ExportSizeFailed` (web).
    LookUpExportSize {
        /// The Database's Source.
        source: SourceId,
    },
    /// Sync the Database's Synced index from its Server. Progress arrives as
    /// `SyncProgressChanged`, the end as `SyncFinished` or `SyncFailed`.
    /// One sync per Source runs at a time.
    SyncSource {
        /// The Database's Source.
        source: SourceId,
        /// Whether the user asked for it.
        trigger: SyncTrigger,
    },
    /// Sync the Database now (native "Sync now"); the host starts a sync
    /// unless one runs, which then runs once more. Progress arrives as
    /// `SyncProgressChanged`, the end as `SyncFinished` or `SyncFailed`.
    SyncNow {
        /// The Database's Source.
        source: SourceId,
    },
    /// Abandon the running sync of the Database. Emitted just before
    /// `DiscardSyncedIndex` when "search locally" is turned off during a sync;
    /// the host must stop reporting that sync (it also precedes any new
    /// `SyncSource` of the Database).
    CancelSync {
        /// The Database's Source.
        source: SourceId,
    },
    /// Delete the Database's Synced index and its Chunks (web: "search
    /// locally" turned off).
    DiscardSyncedIndex {
        /// The Database's Source.
        source: SourceId,
    },
    /// Switch the window to a language (web header).
    SetLanguage {
        /// The language.
        language: Language,
    },
    /// A followed Hit link settled, for the Guest, without the Hit: the host
    /// shows the sign-in page, and the link leads on to the Hit once signed
    /// in. (The Guest's own "Sign in" is `OpenSettings`.)
    SignInForHitLink {},
    /// Open Settings, on `category` or, with `None`, the first. Emitted by
    /// `MenuAction::Settings`, the User menu's Account and the Guest's Sign in.
    OpenSettings {
        /// The category to open.
        category: Option<crate::settings_window::SettingsCategory>,
    },
    /// Open Settings on Indexed folders with the add-folder wizard open for
    /// `server` (`MenuAction::AddFolder`): the host sends the settings model
    /// `FolderWizardOpened` for the Server, which also opens the category.
    OpenAddFolder {
        /// The Server, as `ServerAdminChanged` named it.
        server: String,
    },
    /// Carry out an item of the web User menu: open the account Saved
    /// searches page, or sign out.
    UserMenuAction {
        /// The item.
        item: UserMenuItem,
        /// The Server it is for: `None` on web (the one Server), the Server's
        /// name on native.
        server: Option<String>,
    },
    /// Read the account Saved searches of `server` again and answer with
    /// `SavedSearchesLoaded` (nothing when the read fails: the list stays).
    LoadAccountSavedSearches {
        /// The Server's name.
        server: String,
    },
    /// Read the stored view settings of `database` and answer with
    /// `ViewSettingsLoaded`. Emitted on `Opened` and whenever `database`
    /// becomes the only checked Source (the active scope).
    LoadViewSettings {
        /// The Database.
        database: SourceId,
    },
    /// Store the view settings of `database`, the active scope. Emitted when
    /// a view setting changes, never for settings that were just restored.
    PersistViewSettings {
        /// The Database.
        database: SourceId,
        /// The settings to remember.
        settings: ViewSettings,
    },
    /// Check which of these local paths exist and answer with `PathsChecked`
    /// (native). The paths are those of selected Hits: remapped paths of
    /// Server Hits and the as-indexed paths of local Hits. The host answers
    /// each batch with its own `PathsChecked` echoing `batch`.
    CheckPathsExist {
        /// Identifies this request; the host echoes it in `PathsChecked`.
        batch: u64,
        /// The paths on this machine.
        paths: Vec<String>,
    },
    /// Open the files with their default application.
    Open {
        /// The selected Hits.
        targets: Vec<ActionTarget>,
    },
    /// Reveal the files in the file manager.
    OpenFolder {
        /// The selected Hits.
        targets: Vec<ActionTarget>,
    },
    /// Put the files on the clipboard as files (not their paths).
    CopyAsFile {
        /// The selected Hits.
        targets: Vec<ActionTarget>,
    },
    /// Start an OS drag of the files into another application. The host
    /// can turn it down on a platform that cannot drag (nothing to show).
    DragOut {
        /// The selected Hits.
        targets: Vec<ActionTarget>,
    },
    /// Show the OS's own file menu for the files, run on the UI thread. The
    /// host places it where the menu was asked for. `extended`: asked with
    /// Shift (the OS's extended entries).
    ShellMenu {
        /// The selected Hits (all in one folder).
        targets: Vec<ActionTarget>,
        /// Shift+right-click.
        extended: bool,
    },
    /// Show the Open with ▸ handlers for the files.
    OpenWith {
        /// The selected Hits.
        targets: Vec<ActionTarget>,
    },
    /// Put `text` on the clipboard: the remapped paths, or the Web links, one
    /// per line.
    CopyToClipboard {
        /// The text.
        text: String,
    },
    /// Download the files from their Server.
    Download {
        /// The selected Hits.
        targets: Vec<ActionTarget>,
    },
    /// Put Hit links (`<origin>/open?db=..&path=..`, one per line) to the Hits on the
    /// clipboard: the host knows the origin and formats them.
    CopyLink {
        /// The selected Hits.
        targets: Vec<ActionTarget>,
    },
    /// Put Hit links to Server Hits on the clipboard, one per line (native):
    /// the host builds each with [`crate::HitLink::to_url`] from its Server's
    /// Public URL, else the address it reached the Server at.
    CopyHitLinks {
        /// The selected Hits, in display order.
        links: Vec<ServerHitLink>,
    },
    /// Open `url` (a Web link) in the default browser.
    OpenUrl {
        /// The address.
        url: String,
    },
    /// Open the own-Web-link form of the Settings for `server`, prefilled
    /// with `published_path`: the host forwards it to the Settings model as
    /// `SettingsWindowEvent::OwnWebLinkRequested`.
    AddWebLink {
        /// The Server of the folder's Source, as given to [`Source::server`].
        server: String,
        /// The folder's Published path.
        published_path: String,
    },
    /// Store `search` as a Saved search in its store: locally (replacing the
    /// one of the same name), or in the User's account on a Server. For an
    /// account one, `search.id` tells the host what to do: `None` creates it,
    /// `Some` updates that id. The host answers every `SaveSearch` with
    /// `SaveSearchStored` (carrying the new id after a create) or
    /// `SaveSearchFailed`. Until then further changes are held and follow as
    /// a single update, so there is at most one unanswered `SaveSearch` per
    /// Saved search. Emitted by `SaveSearchRequested` and Ctrl+S, and when a
    /// view setting changes while the Saved search is in use. Thumbnail size
    /// and Preview width reach the model at drag end (see their events), so
    /// it is not emitted per pixel.
    SaveSearch {
        /// The Saved search to store.
        search: SavedSearch,
    },
    /// Add `query` to the saved History as its most recent entry: remove an
    /// equal entry, keep at most the History limit. Emitted only for Queries
    /// that were used, never for every typed prefix. Always followed by
    /// `StoreHistory`, which the hosts (web and native) store instead: they ignore this.
    AppendHistory {
        /// The Query text.
        query: String,
    },
    /// The whole saved History, most recent first, after the model changed it
    /// (a used Query, or a lower History limit): every host (web and native) writes
    /// exactly this and ignores `AppendHistory`. A Query that spans lines cannot be
    /// kept by a line-based file and is skipped there.
    StoreHistory {
        /// The entries to keep.
        entries: Vec<String>,
    },
    /// Send `HistoryPauseElapsed` back after `delay_ms`. Scheduled once the
    /// current search first returns Hits; if the Query is still the same when
    /// it elapses, the model adds it to History.
    ScheduleHistoryPause {
        /// Search counter to echo back (not an Index version).
        generation: u64,
        /// How long to wait, in milliseconds.
        delay_ms: u32,
    },
    /// Send [`SearchWindowEvent::WorkTick`] back soon, after the input that
    /// is waiting has been handled (a zero timer): the model has work left
    /// that it does in slices so as not to hold up the UI thread. Emitted
    /// once per tick asked for.
    ScheduleWork {},
    /// Send `DebounceElapsed` back after `delay_ms`.
    ScheduleDebounce {
        /// Search counter to echo back (not an Index version).
        generation: u64,
        /// How long to wait, in milliseconds.
        delay_ms: u32,
    },
    /// Send `ServerPauseElapsed` back after `delay_ms`.
    ScheduleServerPause {
        /// Search counter to echo back (not an Index version).
        generation: u64,
        /// How long to wait, in milliseconds.
        delay_ms: u32,
    },
    /// Start a Server search and answer with `ServerPageReceived` pages.
    StartServerSearch {
        /// Search counter to echo back (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
        /// The Query text.
        query: String,
        /// The order to return the Hits in.
        order: Order,
        /// The searcher's IANA time zone (`Platform::time_zone`), to send as
        /// the request's `time_zone` so calendar dates count days there; the
        /// Server uses UTC when `None`.
        time_zone: Option<String>,
    },
    /// Abandon a Server search that a newer one superseded.
    CancelServerSearch {
        /// Search counter of the search to abandon (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
    },
    /// Search a local Source and answer with `LocalHitsReceived`.
    RunLocalSearch {
        /// Search counter to echo back (not an Index version).
        generation: u64,
        /// The Source to search.
        source: SourceId,
        /// The Query text.
        query: String,
        /// The same Query, parsed once by the model.
        #[serde(skip)]
        parsed: Query,
        /// The order to return the Hits in (applied before the host's limit).
        order: Order,
    },
}

/// Byte ranges as `[start, end]` pairs, the shape of a Hit's match ranges.
fn ranges_as_pairs<S: serde::Serializer>(
    ranges: &[Range<usize>],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(ranges.iter().map(|r| [r.start, r.end]))
}

/// The key Remap rules are stored under: the Server URL, normalised.
fn server_key(server: &str) -> String {
    normalise_server_url(server).unwrap_or_else(|| server.to_string())
}

/// A Details column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    /// The name, with its icon.
    Name,
    /// The remapped path.
    Path,
    /// File size, or Folder size for directories.
    Size,
    /// Modified time.
    Modified,
    /// Birth time (optional).
    Created,
    /// File extension (optional).
    Ext,
    /// Entry type (optional).
    Type,
    /// Entry flags (optional).
    Flags,
}

/// The Details columns every window shows.
const DEFAULT_COLUMNS: [Column; 4] = [Column::Name, Column::Path, Column::Size, Column::Modified];

impl Column {
    /// Whether the column is shown by default and cannot be removed.
    pub fn is_default(self) -> bool {
        DEFAULT_COLUMNS.contains(&self)
    }

    /// The core sort key of the column; `None` for columns that cannot be sorted.
    pub fn sort_key(self) -> Option<SortKey> {
        match self {
            Column::Name => Some(SortKey::Name),
            Column::Path => Some(SortKey::Path),
            Column::Size => Some(SortKey::Size),
            Column::Modified => Some(SortKey::Modified),
            Column::Created => Some(SortKey::Created),
            Column::Ext | Column::Type | Column::Flags => None,
        }
    }
}

/// Compares two Hits of the same Query in `order`, the way core search does:
/// the key, then Published path. For paged results, Streaming insertion and
/// narrowing.
///
/// This builds the case-folded keys of both Hits on every call, so it suits a
/// single insertion; sorting a whole list should compute the keys once with
/// `view()`'s approach instead of calling this per comparison.
pub fn compare_hits_by(order: Order, a: &Hit, b: &Hit) -> Ordering {
    compare_hits(
        order,
        a,
        &hit_fold_key(order, a),
        b,
        &hit_fold_key(order, b),
    )
}

/// Sorts `hits` into `order` (as [`compare_hits_by`] compares), computing
/// each Hit's case-folded key once. For a whole list, such as a Streaming
/// result.
pub fn sort_hits(order: Order, hits: &mut Vec<Hit>) {
    let mut keyed: Vec<(String, Hit)> = std::mem::take(hits)
        .into_iter()
        .map(|h| (hit_fold_key(order, &h), h))
        .collect();
    keyed.sort_by(|(ka, a), (kb, b)| compare_hits(order, a, ka, b, kb));
    hits.extend(keyed.into_iter().map(|(_, h)| h));
}

/// What the window shows in its main area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Mode {
    /// The Start panel (no Query).
    StartPanel,
    /// The result list.
    Results,
}

/// Why a Preview is locked, and which action helps.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PreviewLock {
    /// `preview-locked-guest` (sign in) or `preview-locked-user` (ask the Admin).
    pub reason: Message,
    /// The Guest can sign in to see it: the Preview offers Sign in.
    pub sign_in: bool,
}

/// One visible row of the result list.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Row {
    /// The Source the Hit came from.
    pub source: SourceId,
    /// The Hit.
    pub hit: Hit,
    /// The Path column text: for a Server Hit, the Published path remapped by
    /// the Server's Remap rules (unchanged when no rule matches); for a local
    /// Hit, the path as indexed. Renderers read everything else (the name's
    /// match ranges, the Published path for a tooltip, the Folded name for the
    /// ≈ marker) from `hit`.
    pub path: String,
    /// Whether the Source is local or a Server's.
    pub source_kind: SourceKind,
    /// A Remap rule applied to the Path (even one that left it unchanged).
    pub remapped: bool,
    /// Byte ranges of the Query terms in `path`, for highlighting. Text
    /// replaced by a Remap rule is not highlighted.
    #[serde(serialize_with = "ranges_as_pairs")]
    pub path_ranges: Vec<Range<usize>>,
    /// The Source's readable name for the Source column, e.g. `media (srv.test)`.
    pub source_name: Arc<str>,
    /// Whether the Hit has a Web link (the globe marker, the actions).
    pub has_web_link: bool,
    /// The Hit has a Web folder link.
    pub has_web_folder_link: bool,
    /// Whether the viewer may see the Hit's content (Preview, Download). False
    /// for a Server Hit when the web viewer holds no `content` Permission, or
    /// when the Server refused this Hit's content (`ContentRefused`); a local
    /// Hit is always allowed. The Preview of a Hit that is not allowed is
    /// locked (`ViewState::preview_lock`).
    pub content_allowed: bool,
    /// Whether the Hit is selected.
    pub selected: bool,
}

impl Row {
    /// The Hit's identity.
    pub fn key(&self) -> HitKey {
        HitKey::new(self.source.clone(), self.hit.published_path())
    }
}

/// Whether a Source can be reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SourceHealth {
    /// The Source answers.
    Reachable,
    /// The Source failed to answer.
    Unreachable,
}

/// Why a Source's Synced index may not survive in the browser's storage
/// (web only). The host reports it; the window turns it into a Source-health
/// warning.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum StorageProblem {
    /// The browser refused `navigator.storage.persist()`: the Chunks can be
    /// evicted under storage pressure.
    Refused,
    /// The Chunks or the state of a Synced index that was stored are gone
    /// (the browser evicted them, or the user cleared site data).
    Evicted,
    /// The stored Synced index did not match its Chunks (or its state did not
    /// parse) and locate64 deleted it. The toggle goes off; the User turns
    /// "Search locally" on again to fetch it anew.
    Damaged,
    /// The browser has no usable storage for it (no OPFS: plain http, a
    /// private window), so nothing can be synced.
    Unavailable,
}

impl StorageProblem {
    /// The status-bar message id for this problem.
    fn message_id(self) -> &'static str {
        match self {
            StorageProblem::Refused => "warning-storage-refused",
            StorageProblem::Evicted => "warning-storage-evicted",
            StorageProblem::Damaged => "warning-storage-damaged",
            StorageProblem::Unavailable => "warning-storage-unavailable",
        }
    }
}

/// The Streaming part of the status bar.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Streaming {
    /// The progress text (`status-streaming`, arg `count`: Hits received by
    /// running streams so far). The status bar shows a Cancel action next to
    /// it while this is present.
    pub progress: Message,
}

/// One sidebar row.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SourceRow {
    /// The Source.
    pub source: SourceId,
    /// Whether it is a local Database or a Server's.
    pub kind: SourceKind,
    /// Whether its Hits are included.
    pub checked: bool,
    /// Whether it can be reached.
    pub health: SourceHealth,
    /// "Last synced" (`age`, `age_unit`), if it has a Synced index.
    pub last_synced: Option<Message>,
    /// The Server's name, for grouping; `None` for local Sources.
    pub server: Option<String>,
    /// The Database's name as the sidebar shows it.
    pub display_name: String,
    /// Update progress line and controls.
    pub update: UpdateRowView,
    /// Sync progress, 0 to 100, while its Synced index is syncing.
    pub sync_progress: Option<u8>,
    /// Web only: the storage warning of its Synced index (the browser refused
    /// persistent storage, evicted the Chunks, or has no storage).
    pub storage_warning: Option<Message>,
    /// Native only: the sync progress line (`sidebar-syncing`, arg
    /// `percent`) while its Synced index syncs, or `sidebar-sync-failed`
    /// after a sync failed, until the next one runs or ends. Always `None`
    /// on the web.
    pub sync_line: Option<Message>,
    /// "Sync now" is offered: native, for a Database marked for syncing.
    pub can_sync_now: bool,
    /// The "search locally" toggle: web only, for a Server's Databases.
    pub search_locally: Option<SearchLocally>,
}

/// The Sources sidebar.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Sidebar {
    /// Whether the sidebar is collapsed.
    pub collapsed: bool,
    /// One row per Source, in the order the Sources were given.
    pub rows: Vec<SourceRow>,
    /// "Update all" on the local header is offered.
    pub can_update_all: bool,
    /// The same rows grouped for display: local Databases first, then one
    /// group per Server in the order its first Source was given, then the
    /// Servers that do not answer and have no Sources.
    pub groups: Vec<SidebarGroup>,
    /// The Saved searches, listed below the Sources: local ones first, then
    /// each Server's account in the order loaded.
    pub saved_searches: Vec<SavedSearch>,
}

/// A group of sidebar rows under one heading.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SidebarGroup {
    /// The Server's name; `None` for the local Databases.
    pub server: Option<String>,
    /// The group's rows.
    pub rows: Vec<SourceRow>,
    /// The Server's ⋯ User menu on native; empty on web (the header has it)
    /// and for the local Databases.
    pub user_menu: Vec<UserMenuItem>,
    /// A Server whose Sources are all unreachable, or that has no rows because
    /// it does not answer; never set for the local Databases.
    pub unreachable: bool,
}

/// Everything a UI renders.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ViewState {
    /// The Query text.
    pub query: String,
    /// Start panel or results.
    pub mode: Mode,
    /// Visible rows, in display order: all of them from [`SearchWindow::view`],
    /// the ones around the scroll position from [`SearchWindow::view_window`].
    pub rows: Vec<Row>,
    /// Index of `rows[0]` among all the rows.
    pub rows_start: usize,
    /// How many rows there are in all (`rows` may hold only some of them).
    pub row_count: usize,
    /// How the rows are ordered.
    pub sort: Order,
    /// The Details columns, in display order (the Source column is separate).
    pub columns: Vec<Column>,
    /// Whether the Source column is shown (more than one Source checked).
    pub show_source_column: bool,
    /// Status-bar count; `None` in the Start panel and until the current search returns.
    pub status: Option<Message>,
    /// Cursor in the Query field, as a character offset. Chip edits keep it
    /// at the same place in the text.
    pub cursor: usize,
    /// The chips shown: Type, Size, Modified and Ext always, the others once
    /// added with "+ filter" or while the Query has their modifier.
    pub chips: Vec<ChipView>,
    /// What "+ filter" still offers.
    pub filter_menu: Vec<Chip>,
    /// Set when a "custom" chip was edited: it is edited in the Query.
    pub chip_notice: Option<Message>,
    /// The Sources sidebar.
    pub sidebar: Sidebar,
    /// Modifier completions for the word at the cursor (`size:`), in grammar
    /// order; empty when there is nothing to complete.
    pub suggestions: Vec<String>,
    /// The History dropdown while open (most recent first); `None` while closed.
    pub history: Option<Vec<String>>,
    /// The History entry the arrow keys are on while the dropdown is open:
    /// ↑/↓ move it, Enter chooses it. `None` until ↓ moves onto the first entry.
    pub history_highlight: Option<usize>,
    /// Whether a History request would open the dropdown: the Query is empty
    /// and there are entries.
    pub history_requestable: bool,
    /// A followed Hit link leads nowhere the viewer can see: the window says
    /// "This Hit no longer exists or you can't see it", with a way into the
    /// normal search window (`HitLinkGoneDismissed`). The same for a missing
    /// Permission and a Hit that is not there.
    pub hit_link_gone: bool,
    /// The Viewer is open on the focused Hit (`ViewerOpened`).
    pub viewer_open: bool,
    /// The Window state: the fragment (without `#`) of the Query, the checked
    /// Sources, the focused Hit, the view settings and the Viewer. Empty for
    /// an untouched window. The web app keeps it in the address.
    pub window_state: String,
    /// How deep the window is in the Navigation history: 0 on the Start panel,
    /// +1 with a Query, +1 with the Viewer open, +1 with a phone sheet open.
    /// The web app compares it with the entry's to push, go back or update.
    pub navigation_depth: u32,
    /// Source-health warnings for the status bar, mirrored by the sidebar rows.
    pub warning: Option<Message>,
    /// Set while a checked Source's last search was refused with 429, either
    /// code (`rate_limited`, the Guest's per-address limit, or `too_many_searches`,
    /// the limit on concurrent searches per User or, for the Guest, per address;
    /// `status-rate-limited`, arg `seconds`: the longest retry time); cleared
    /// when the Source is searched again.
    pub rate_limited: Option<Message>,
    /// Set while a checked Source's last search was refused with 401
    /// (`settings-admin-error-not-signed-in`); cleared when it is searched again.
    pub sign_in_again: Option<Message>,
    /// A Source went away since the last Query (`status-source-gone`, args
    /// `count` and `name`: the display names, joined by `', '`).
    pub source_gone: Option<Message>,
    /// Search time of the current search: the slowest Source's own search,
    /// excluding the typing debounce and Server pause. Once reported.
    pub elapsed_ms: Option<u64>,
    /// A search is under way: from the keystroke or chip change (debounce
    /// included) until every checked Source has answered, failed or been
    /// cancelled; a stream counts until its last Hit. `false` in the Start
    /// panel. Hosts dim the Hits and show a spinner once it has lasted ~150 ms.
    pub searching: bool,
    /// `true` once the current search has answered and its result is not
    /// capped; `false` while pending, in the Start panel, or when capped.
    pub complete: bool,
    /// Inline parse error of the typed Query; the previous Hits stay shown.
    pub query_error: Option<Message>,
    /// A message shown in place of the list: no Databases, no Source selected
    /// or no Hits.
    pub notice: Option<Message>,
    /// Count and total size of the selected Hits.
    pub selection: Selection,
    /// Status-bar text for the selection (`status-selection`, args `count`,
    /// `size` in bytes); `None` while nothing is selected.
    pub selection_status: Option<Message>,
    /// Streaming progress and the Cancel action while a stream runs; `None`
    /// otherwise.
    pub streaming: Option<Streaming>,
    /// Index into `rows` of the row the list should show at its top. The
    /// model moves it while Streaming so the anchor row keeps its screen
    /// position; hosts follow it.
    pub scroll_top: usize,
    /// Counts the times the Hits shown were replaced by a new search's (a new Query, a Source
    /// switched off, another order), which start at the top: a host whose view keeps its own
    /// scroll position takes it to the top when this changes. A refresh in the background does
    /// not count.
    pub searches_begun: u64,
    /// Hits a stream inserted above the anchor row: the "↑ N new above" pill
    /// shows while it is not zero.
    pub new_above: u64,
    /// Action bar items; empty while nothing is selected.
    pub actions: Vec<ActionItem>,
    /// Context-menu items: `actions` plus ExplorerMenu and AddWebLink where
    /// they apply.
    pub context_menu: Vec<ActionItem>,
    /// The context menu is open (Menu key, Shift+F10, or a context-menu request).
    pub context_menu_open: bool,
    /// Where keyboard focus is.
    pub focus: Focus,
    /// The Hit the arrow keys act from, if it is still shown.
    pub focused_hit: Option<HitKey>,
    /// Where `focused_hit` is among all the rows (`rows` may not hold it).
    pub focused_row: Option<usize>,
    /// The results view.
    pub view_mode: ViewMode,
    /// Whether the Preview pane is open (Space in the results).
    pub preview_open: bool,
    /// The Preview pane's width in pixels; kept while it is closed.
    pub preview_width: u32,
    /// What the open Preview pane shows: the focused Hit, if it is still
    /// shown. The row carries the Hit's Folder size and Entry count.
    pub preview_target: Option<Row>,
    /// Set while the Preview target's content is not allowed (a file Hit the
    /// viewer may see by name only): the Preview says why instead of loading.
    pub preview_lock: Option<PreviewLock>,
    /// The thumbnail size in pixels; present only in Thumbnails view.
    pub thumbnail_size: Option<u32>,
    /// Why the last Saved-search action did nothing or was rolled back
    /// (`saved-search-save-failed`, `saved-search-unavailable`,
    /// `saved-search-skipped` with arg `count`); cleared by the next event.
    pub saved_search_notice: Option<Message>,
    /// The Saved search in use: the Query is still the one it restored.
    /// View setting changes are stored with it.
    pub active_saved_search: Option<SavedSearchKey>,
    /// Where ☆ can save: Local, then the account of each Server among the Sources.
    pub save_targets: Vec<SavedSearchStore>,
    /// Whether ☆ can save now: there is a runnable Query and a place to store it.
    pub can_save: bool,
    /// The Start panel; present exactly in `Mode::StartPanel`.
    pub start_panel: Option<StartPanel>,
    /// The web header; `None` on native, where its items live in each
    /// Server's ⋯ menu.
    pub header: Option<Header>,
    /// The browser's storage, once the host reported it for the open
    /// Settings list (web); `None` before.
    pub search_locally_storage: Option<StorageEstimate>,
    /// The phone layout is in force (`Platform::phone`).
    pub phone: bool,
    /// On a phone, the sheet that covers the results, if one is open. At
    /// most one: `sidebar.collapsed` and `preview_open` agree with it.
    pub sheet: Option<Sheet>,
    /// The view modes the switcher offers: a phone has no Details table.
    pub view_modes: Vec<ViewMode>,
}

/// Which search path serves a Source: the Local one (as-you-type) or the
/// Server's (on a typing pause or Enter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchPath {
    Local,
    Server,
}

/// One Source with everything the window holds for it.
struct SourceState {
    source: Source,
    checked: bool,
    /// Name for the Source column.
    column_name: Arc<str>,
    /// Hits received for the current search.
    hits: Hits,
    /// Hits the Server reports in all; only meaningful for Server Sources.
    total: u64,
    /// The Server capped the current result.
    capped: bool,
    /// (search generation, milliseconds) of this Source's last reported search.
    elapsed: Option<(u64, u64)>,
    /// Generation of a Server search started and not yet finished.
    in_flight_generation: Option<u64>,
    /// A local search was started for the current Query and has not answered.
    local_in_flight: bool,
    /// The host's engine is busy with another Source: this one is searched on
    /// the Server for now, even when it has a Synced index.
    engine_busy_elsewhere: bool,
    /// The path that searched the Hits held (decided when that search started,
    /// so a busy report cannot change how an answered search is counted).
    held_path: SearchPath,
    /// The generation of the last search started for this Source and not
    /// abandoned since: a search for it has answered or is running. `pending()`
    /// reads it so a Source whose search was abandoned counts as waiting again.
    searched_for_generation: Option<u64>,
    /// The generation of a local search the engine's busy report moved to the
    /// Server: the host may still answer it, and it is taken again if the
    /// Source goes back to Local before a Server search starts.
    abandoned_local: Option<u64>,
    health: SourceHealth,
    storage_problem: Option<StorageProblem>,
    last_synced_age_secs: Option<u64>,
    update: UpdateControl,
    sync_progress: Option<u8>,
    /// The web "search locally" toggle and its sync.
    local_sync: web::LocalSync,
    /// The Export size the host last said (web); outlives the toggle.
    export_size: Option<u64>,
    /// "Index updated" arrived while a search of this Source was running.
    refresh_pending: bool,
    /// Its Server search is a stream that has not ended.
    streaming: bool,
    /// Its result came from a stream: in no order of the Server's, so a
    /// re-sort never asks the Server again (ADR-0005).
    streamed: bool,
    /// The result is partial: cancelled, cut off, or reported incomplete.
    incomplete: bool,
    /// Which Query the held Hits answer, for narrowing.
    narrow: NarrowState,
    /// The Index was seen replaced while the running Update of this local
    /// Source had not ended: its end has nothing new to search.
    index_replaced_in_update: bool,
    /// The last Server search was refused with 429; seconds until it may retry.
    rate_limited: Option<u64>,
    /// The last Server search was refused with 401.
    unauthorized: bool,
    /// This state's identity in the display order, which outlives its position.
    serial: u64,
    /// Bumped whenever `hits` are replaced or removed (not when Hits are added).
    hits_epoch: u64,
    /// The Hits from this one on came from a stream's batches: those that
    /// are ordered above the row the view holds on to move it down.
    unshifted: usize,
}

impl SourceState {
    /// A checked Source with nothing searched yet.
    fn new(source: Source) -> SourceState {
        SourceState {
            column_name: source.column_name().into(),
            update: UpdateControl::new(match source.kind {
                SourceKind::Local => UpdateAccess::Local,
                SourceKind::Server => UpdateAccess::ServerUser,
            }),
            source,
            checked: true,
            hits: Hits::default(),
            total: 0,
            capped: false,
            elapsed: None,
            in_flight_generation: None,
            local_in_flight: false,
            engine_busy_elsewhere: false,
            held_path: SearchPath::Local,
            searched_for_generation: None,
            abandoned_local: None,
            health: SourceHealth::Reachable,
            storage_problem: None,
            last_synced_age_secs: None,
            sync_progress: None,
            local_sync: web::LocalSync::default(),
            export_size: None,
            refresh_pending: false,
            streaming: false,
            streamed: false,
            incomplete: false,
            narrow: NarrowState::default(),
            index_replaced_in_update: false,
            rate_limited: None,
            unauthorized: false,
            serial: order::next_serial(),
            hits_epoch: 0,
            unshifted: 0,
        }
    }

    /// Puts `hits` in place of the Hits held, which it returns (to be discarded).
    #[must_use]
    fn replace_hits(&mut self, hits: Hits) -> Hits {
        self.hits_epoch += 1;
        self.unshifted = hits.len();
        std::mem::replace(&mut self.hits, hits)
    }

    /// Forgets the result; returns its Hits (to be discarded).
    #[must_use]
    fn clear_result(&mut self) -> Hits {
        self.rate_limited = None;
        self.unauthorized = false;
        let hits = self.replace_hits(Hits::default());
        self.total = 0;
        self.capped = false;
        self.incomplete = false;
        self.streamed = false;
        self.streaming = false;
        self.narrow.forget();
        hits
    }

    /// Whether a re-sort must search this Source again: its capped result
    /// holds only the Hits found in the old order, and a search still running
    /// would answer in it. Streamed results and running streams are unsorted
    /// and are re-sorted locally instead (ADR-0005).
    fn needs_search_on_resort(&self) -> bool {
        self.checked
            && ((self.capped && !self.streamed) || (self.is_searching() && !self.streaming))
    }

    /// Whether a Synced index the user chose to search locally answers its
    /// Queries (web "search locally", once synced).
    fn searches_synced_index(&self) -> bool {
        self.keeps_synced_index() && !self.local_sync.unavailable
    }

    /// Whether the browser keeps a Synced index of it for the next visit: the
    /// toggle is on and an index was synced, whether or not the engine can
    /// search it right now.
    fn keeps_synced_index(&self) -> bool {
        self.local_sync.view.enabled && self.last_synced_age_secs.is_some()
    }

    /// Which search path serves it: a Server's Database whose Synced index is
    /// searched locally takes the local, as-you-type path.
    fn search_path(&self) -> SearchPath {
        let synced_here = self.searches_synced_index() && !self.engine_busy_elsewhere;
        if synced_here || self.source.kind == SourceKind::Local {
            SearchPath::Local
        } else {
            SearchPath::Server
        }
    }

    fn is_searching(&self) -> bool {
        self.in_flight_generation.is_some() || self.local_in_flight
    }

    /// Whether searches go to its Synced index because the Server is down.
    fn falls_back_to_synced(&self) -> bool {
        self.health == SourceHealth::Unreachable && self.last_synced_age_secs.is_some()
    }
}

/// The inline error for a Query that does not parse: a message id per kind,
/// with the position counted in characters.
fn query_error_message(text: &str, error: &crate::query::QueryError) -> Message {
    let mut cut = error.position.min(text.len());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let position = text[..cut].chars().count() as u64;
    let detail = || ("detail", MessageArg::Text(error.message.clone()));
    let (id, with_detail) = match error.kind {
        QueryErrorKind::UnclosedParen => ("query-error-unclosed-paren", false),
        QueryErrorKind::EmptyParens => ("query-error-empty-parens", false),
        QueryErrorKind::UnterminatedQuote => ("query-error-unterminated-quote", false),
        QueryErrorKind::InvalidSize => ("query-error-invalid-size", true),
        QueryErrorKind::InvalidDate => ("query-error-invalid-date", true),
        QueryErrorKind::InvalidRegex => ("query-error-invalid-regex", true),
        QueryErrorKind::Other => ("query-error", true),
    };
    let mut args = vec![("position", MessageArg::Number(position))];
    if with_detail {
        args.push(detail());
    }
    Message { id, args }
}

/// Splits an age into a whole number and a unit, for Fluent.
fn age_args(secs: u64) -> [(&'static str, MessageArg); 2] {
    let (age, unit) = match secs {
        0..3600 => (secs / 60, "minutes"),
        3600..86_400 => (secs / 3600, "hours"),
        _ => (secs / 86_400, "days"),
    };
    [
        ("age", MessageArg::Number(age)),
        ("age_unit", MessageArg::Text(unit.into())),
    ]
}

/// A sheet that covers the results on a phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sheet {
    /// The Sources and Saved searches.
    Sources,
    /// The Preview of the focused Hit.
    Preview,
}

/// What a key press does (see `SearchWindow::key_action`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyAction {
    Cancel,
    QueryDown,
    MoveFocus {
        step: isize,
        extend: bool,
    },
    /// Up or Down in the Thumbnails grid: to the tile above or below.
    MoveFocusRow {
        down: bool,
        extend: bool,
    },
    SubmitQuery,
    Invoke(Action),
    TogglePreview,
    ContextMenu {
        plain_f10: bool,
    },
    Shortcut(char),
    Type(char),
    HistoryDown,
    HistoryUp,
    ChooseHistory(String),
    AcceptSuggestion(String),
}

/// A Server that does not answer and has no Sources.
#[derive(Clone, Debug)]
struct DownServer {
    server: String,
    guest: bool,
}

/// The search-window model.
pub struct SearchWindow {
    sources: Vec<SourceState>,
    /// The Servers that do not answer and have no Sources (`ServerUnreachable`).
    down_servers: Vec<DownServer>,
    /// The last Query that parsed: what searches run.
    query: String,
    /// `query`, parsed.
    parsed: Query,
    /// The text as typed, possibly malformed.
    typed: String,
    /// Parse error of `typed`, if any.
    query_error: Option<Message>,
    /// Per-search counter, bumped on every Query edit.
    generation: u64,
    /// Search counter the held Hits belong to.
    hits_generation: Option<u64>,
    commands: Vec<SearchWindowCommand>,
    /// The `PersistSearchLocally` set the host was last told.
    persisted_search_locally: Vec<SourceId>,
    /// The Sources the host's local engine is loading or assembling now, one
    /// entry per unanswered `LocalEngineBusy`.
    engine_busy: Vec<SourceId>,
    /// The Settings page's list is open: storage figures are kept current.
    storage_list_open: bool,
    search_locally_storage: Option<StorageEstimate>,
    local_started: bool,
    server_started: bool,
    /// The desktop sidebar is collapsed (a phone has `sheet` instead).
    sidebar_collapsed: bool,
    /// On a phone, the sheet that covers the results. It is the only phone
    /// state: the desktop's `sidebar_collapsed` and `settings.preview_open`
    /// are left as they are, and so is what is stored for the Database.
    sheet: Option<Sheet>,
    /// Where the focus was when the sheet opened, to give back on close.
    sheet_opener: Option<Focus>,
    /// A Server-search pause timer is scheduled for the current Query.
    server_pause_scheduled: bool,
    /// The view settings in force: view, sort, optional columns, Preview
    /// pane and thumbnail size. The one copy; what the host remembers per
    /// Database is a clone of it.
    settings: ViewSettings,
    /// Cursor in `typed`, in characters.
    cursor: usize,
    /// Chips added with "+ filter" that may be empty.
    added_chips: Vec<Chip>,
    /// Why the last chip edit did nothing; cleared by the next chip event,
    /// cursor move or Query edit.
    chip_notice: Option<Message>,
    /// Remap rules per Server (keyed by its normalised URL), first match wins.
    remap_rules: HashMap<String, Vec<RemapRule>>,
    platform: Platform,
    /// The platform's time zone as a [`QueryZone`].
    query_zone: QueryZone,
    selection: SelectedSet,
    /// Bumped by every event that can change the selection or what its actions say.
    selection_gen: u64,
    /// What the selection comes to (its summary and Actions), made a slice at a time.
    facts: Facts,
    /// The walk of the selection under way, if one is.
    facts_job: Option<FactsJob>,
    /// The selected paths are to be asked about (native): the next walk does.
    facts_check: bool,
    /// Select alls carried into new searches, a slice at a time.
    carrying: Vec<Carry>,
    /// The Hit a Shift-click range starts from.
    range_anchor: Option<HitKey>,
    /// What the host said about local paths of selected Hits (native).
    known: Known,
    /// Number of the next batch of path checks.
    next_check_batch: u64,
    /// Bumped wherever the held Hits change.
    hits_revision: u64,
    /// Bumped wherever Hits are replaced or removed; Hits that are only added keep it.
    order_epoch: u64,
    /// The last display order made (see [`order`]): sorted once per change of what it depends
    /// on; added Hits are merged in.
    row_order: std::sync::Mutex<Option<Arc<RowOrder>>>,
    /// The order being made, a slice at a time.
    order_job: Option<OrderJob>,
    /// Narrowings whose Hits are being filtered, a slice at a time.
    narrowing: Vec<narrow::NarrowPass>,
    /// Hits let go of, freed a slice at a time.
    discarded: Discarded,
    /// A `ScheduleWork` is out and its `WorkTick` has not come back.
    work_scheduled: bool,
    /// The host's clock, in milliseconds, if it gave one: a slice of work then lasts [`order::SLICE_MS`].
    clock: Option<Arc<dyn Fn() -> f64 + Send + Sync>>,
    /// A slice of work in this event finished an order that changes what the selection comes to.
    order_changed_selection: bool,
    /// The last event's slice of work changed what the view shows.
    view_changed_by_work: bool,
    /// Finds the Hit of a [`HitKey`].
    hit_index: std::sync::Mutex<HitIndex>,
    work: WorkCounters,
    /// Used Queries, most recent first.
    history: Vec<String>,
    /// How many entries `history` keeps.
    history_limit: usize,
    history_open: bool,
    /// Autocomplete was closed by the Query losing the focus; an edit or a caret move opens it.
    suggestions_dismissed: bool,
    /// The History entry the arrow keys are on (see `history_highlight`).
    history_highlight: Option<usize>,
    /// Search counter whose Query was already added to History.
    history_recorded: Option<u64>,
    /// Search counter a History pause timer was scheduled for (a restored
    /// Window state's search is marked too, so that none is).
    history_pause_scheduled: Option<u64>,
    /// Index of the top visible row, as last reported or adjusted.
    scroll_top: usize,
    searches_begun: u64,
    /// How many rows the host last reported visible.
    visible_rows: usize,
    /// Tiles in a row of the Thumbnails grid, as the host last reported (at least 1).
    grid_columns: usize,
    /// Hits a stream inserted above the anchor row since the last jump to the top.
    new_above: u64,
    focus: Focus,
    /// The last event changed the selection (reset by every `send`).
    selection_touched: bool,
    /// Hits selected by name arrived in a stream while many were named: their paths are asked
    /// about, and the selection counted again, when no Source streams any more.
    existence_owed: bool,
    /// The Hit the arrow keys move from.
    focused_hit: Option<HitKey>,
    /// Hits whose content the Server refused (`ContentRefused`).
    content_refused: HashSet<HitKey>,
    /// A Shift+right-click waits for the existence check of its selection:
    /// the OS menu starts only once every path is known to exist (a dead
    /// share would block the host's UI thread). Any other event drops it.
    pending_shell_menu: bool,
    context_menu_open: bool,
    /// The Database whose view settings are remembered: the only checked Source.
    settings_scope: Option<SourceId>,
    /// The Servers the viewer is the Admin of.
    admin_servers: std::collections::BTreeSet<String>,
    /// The Database a `LoadViewSettings` was asked for and not yet answered.
    /// Nothing is persisted meanwhile, so settings left over from before the
    /// scope changed are never written under it.
    pending_load: Option<SourceId>,
    /// What the user changed while the load was pending; merged with the
    /// loaded settings when they arrive.
    edits_during_load: LoadEdits,
    /// Saved searches, local first, then accounts in the order loaded.
    saved_searches: Vec<SavedSearch>,
    /// The Saved search in use (the Query is still the one it restored).
    in_use: Option<saved::InUse>,
    /// The settings changed by this event are not the user's edit: a Saved
    /// search was restored or ended, or a Window state was restored or
    /// navigated to. Not persisted, and not an edit made
    /// while the Database's settings load.
    change_is_not_an_edit: bool,
    /// `PanesStartClosed`: the Preview is hidden although the stored setting
    /// says open, until the user toggles it.
    preview_start_closed: bool,
    /// The status bar's "Database is no longer available", until the next Query.
    source_gone: Option<Message>,
    /// The names that message is about: a Database that comes back leaves it.
    source_gone_names: Vec<String>,
    /// The Hit a followed link or a restored Window state waits for.
    awaited: Option<AwaitedHit>,
    /// The Query a followed link put in the field, until it is changed or the message dismissed.
    link_query: Option<String>,
    /// The Sources that were checked before a followed link narrowed them to
    /// its Database: "Back to search" checks them again.
    link_unchecked: Vec<SourceId>,
    /// See `ViewState::hit_link_gone`.
    hit_link_gone: bool,
    /// See `ViewState::viewer_open`.
    viewer_open: bool,
    /// The view settings a restored Window state holds, or those shown when a
    /// navigation started the load: they win over the answer to the pending
    /// load of the Database's stored ones.
    restored_settings: Option<ViewSettings>,
    /// The Preview a followed link opened: for this session only, the stored
    /// `preview_open` stays as it was.
    link_preview: bool,
    /// Why the last Saved-search action did nothing or was rolled back.
    saved_search_notice: Option<Message>,
    /// How many entries of each store the last load skipped: the notice is
    /// told again only when the count changes.
    skipped_seen: Vec<(SavedSearchStore, u64)>,
    /// Saves the host has not answered yet.
    pending_saves: Vec<saved::PendingSave>,
}

/// A change to the optional columns, kept as an operation so it can be
/// replayed onto the stored list.
#[derive(Clone, Copy)]
enum ColumnOp {
    Added(Column),
    Removed(Column),
}

impl ColumnOp {
    fn apply(self, columns: &mut Vec<Column>) {
        match self {
            ColumnOp::Added(c) => {
                if !c.is_default() && !columns.contains(&c) {
                    columns.push(c);
                }
            }
            ColumnOp::Removed(c) => columns.retain(|x| *x != c),
        }
    }
}

/// The Hit a window waits to see among its rows.
#[derive(Clone, Debug)]
struct AwaitedHit {
    key: HitKey,
    kind: AwaitedKind,
    /// The `hits_revision` the shown rows were last searched for `key` at.
    checked_revision: Option<u64>,
}

/// Where an awaited Hit came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AwaitedKind {
    /// A followed Hit link: the Preview opens, and a Hit that does not
    /// arrive is reported.
    Link,
    /// A restored Window state: the restored Preview state stands, nothing is
    /// said about a Hit that does not arrive, and `viewer_open` asks for the
    /// Viewer once the Hit is focused.
    Restored { viewer_open: bool },
}

/// The user's changes during a pending load: for each setting, its latest
/// value if the user changed it. The sort counts only when the user chose it.
#[derive(Default)]
struct LoadEdits {
    /// The settings in force when the load began.
    before: ViewSettings,
    view: Option<ViewMode>,
    sort: Option<Order>,
    preview_open: Option<bool>,
    preview_width: Option<u32>,
    thumbnail_size: Option<u32>,
    /// The optional columns after the user's latest column change.
    columns: Option<Vec<Column>>,
}

/// Whether Hits can be sorted by `order` with these optional columns shown.
fn sortable_with(order: Order, optional: &[Column]) -> bool {
    match order {
        Order::Ranked => true,
        Order::By(key, _) => DEFAULT_COLUMNS
            .iter()
            .chain(optional)
            .any(|c| c.sort_key() == Some(key)),
    }
}

/// Notes `after` in `slot` if the event changed it from `before`.
fn edit<T: PartialEq + Clone>(slot: &mut Option<T>, before: &T, after: &T) {
    if before != after {
        *slot = Some(after.clone());
    }
}

impl LoadEdits {
    fn begin(before: ViewSettings) -> LoadEdits {
        LoadEdits {
            before,
            ..LoadEdits::default()
        }
    }

    /// Notes what one event changed. `user_sort` is whether the event was a
    /// sort the user chose, not the fallback to Ranked of a removed column.
    fn record(&mut self, before: &ViewSettings, after: &ViewSettings, user_sort: bool) {
        edit(&mut self.view, &before.view, &after.view);
        if user_sort {
            edit(&mut self.sort, &before.sort, &after.sort);
        } else if before.sort != after.sort {
            // The fallback of a removed column: the sort the user chose is gone.
            self.sort = None;
        }
        edit(
            &mut self.preview_open,
            &before.preview_open,
            &after.preview_open,
        );
        edit(
            &mut self.preview_width,
            &before.preview_width,
            &after.preview_width,
        );
        edit(
            &mut self.thumbnail_size,
            &before.thumbnail_size,
            &after.thumbnail_size,
        );
        edit(
            &mut self.columns,
            &before.optional_columns,
            &after.optional_columns,
        );
    }

    /// The loaded settings with the edits laid over them. An edit that ends
    /// where it started is dropped; the columns change by their net
    /// difference from the start (removals, then additions); a sort the
    /// merged columns cannot show keeps the loaded sort. The result is
    /// sanitized.
    fn merge(mut self, loaded: ViewSettings) -> ViewSettings {
        let pre = &self.before;
        self.view.take_if(|v| *v == pre.view);
        self.sort.take_if(|v| *v == pre.sort);
        self.preview_open.take_if(|v| *v == pre.preview_open);
        self.preview_width.take_if(|v| *v == pre.preview_width);
        self.thumbnail_size.take_if(|v| *v == pre.thumbnail_size);

        let mut merged = loaded.sanitized();
        if let Some(after) = &self.columns {
            for removed in pre.optional_columns.iter().filter(|c| !after.contains(c)) {
                ColumnOp::Removed(*removed).apply(&mut merged.optional_columns);
            }
            for added in after.iter().filter(|c| !pre.optional_columns.contains(c)) {
                ColumnOp::Added(*added).apply(&mut merged.optional_columns);
            }
        }
        merged.view = self.view.unwrap_or(merged.view);
        merged.preview_open = self.preview_open.unwrap_or(merged.preview_open);
        merged.preview_width = self.preview_width.unwrap_or(merged.preview_width);
        merged.thumbnail_size = self.thumbnail_size.unwrap_or(merged.thumbnail_size);
        if let Some(sort) = self.sort
            && sortable_with(sort, &merged.optional_columns)
        {
            merged.sort = sort;
        }
        merged
    }
}

impl SearchWindow {
    /// A window over the given Sources, showing the Start panel.
    pub fn new(sources: Vec<Source>, platform: Platform) -> SearchWindow {
        let query_zone = platform
            .time_zone
            .as_deref()
            .and_then(QueryZone::from_name)
            .unwrap_or(QueryZone::UTC);
        let phone = platform.phone;
        let history_limit = platform.history_limit.map_or(HISTORY_LIMIT, |n| n as usize);
        let mut window = SearchWindow {
            sources: sources.into_iter().map(SourceState::new).collect(),
            query: String::new(),
            parsed: Query::parse("").expect("the empty Query parses"),
            typed: String::new(),
            query_error: None,
            generation: 0,
            hits_generation: None,
            commands: Vec::new(),
            persisted_search_locally: Vec::new(),
            engine_busy: Vec::new(),
            storage_list_open: false,
            search_locally_storage: None,
            local_started: false,
            server_started: false,
            sidebar_collapsed: false,
            sheet: None,
            sheet_opener: None,
            server_pause_scheduled: false,
            settings: ViewSettings::default(),
            cursor: 0,
            added_chips: Vec::new(),
            chip_notice: None,
            remap_rules: HashMap::new(),
            platform,
            query_zone,
            selection: SelectedSet::default(),
            selection_gen: 0,
            facts: Facts::default(),
            facts_job: None,
            facts_check: false,
            carrying: Vec::new(),
            range_anchor: None,
            known: Known::default(),
            next_check_batch: 0,
            hits_revision: 0,
            order_epoch: 0,
            row_order: std::sync::Mutex::new(None),
            order_job: None,
            narrowing: Vec::new(),
            discarded: Discarded::default(),
            work_scheduled: false,
            clock: None,
            order_changed_selection: false,
            view_changed_by_work: false,
            hit_index: std::sync::Mutex::new(HitIndex::default()),
            work: WorkCounters::default(),
            history: Vec::new(),
            history_limit,
            history_open: false,
            suggestions_dismissed: false,
            history_highlight: None,
            history_recorded: None,
            history_pause_scheduled: None,
            scroll_top: 0,
            searches_begun: 0,
            visible_rows: 0,
            grid_columns: 1,
            new_above: 0,
            // a phone's Query takes the focus only when it is tapped or asked for
            focus: if phone { Focus::Results } else { Focus::Query },
            selection_touched: false,
            existence_owed: false,
            focused_hit: None,
            content_refused: HashSet::new(),
            context_menu_open: false,
            pending_shell_menu: false,
            settings_scope: None,
            admin_servers: Default::default(),
            pending_load: None,
            saved_searches: Vec::new(),
            in_use: None,
            change_is_not_an_edit: false,
            preview_start_closed: false,
            source_gone: None,
            source_gone_names: Vec::new(),
            down_servers: Vec::new(),
            awaited: None,
            link_query: None,
            link_unchecked: Vec::new(),
            hit_link_gone: false,
            viewer_open: false,
            restored_settings: None,
            link_preview: false,
            saved_search_notice: None,
            skipped_seen: Vec::new(),
            pending_saves: Vec::new(),
            edits_during_load: LoadEdits::default(),
        };
        window.settings_scope = window.current_scope();
        // Nothing is persisted before the stored settings are known.
        if let Some(database) = window.settings_scope.clone() {
            window.begin_load(database);
        }
        window
    }

    /// Feeds one event to the model.
    pub fn send(&mut self, event: SearchWindowEvent) {
        use SearchWindowEvent as E;
        let selection_event = matches!(
            event,
            E::HitClicked { .. } | E::SelectAll | E::ContextMenuRequested { .. }
        );
        // Only the user's own input and a changed selection or result set drop a
        // waiting Shift+right-click; focus changes and background progress do not.
        if matches!(
            event,
            E::HitClicked { .. }
                | E::SelectAll
                | E::ContextMenuRequested { .. }
                | E::ContextMenuDismissed
                | E::ActionInvoked(_)
                | E::KeyPressed { .. }
                | E::KeyPressedOutsideQueryField { .. }
                | E::QueryChanged(_)
                | E::SourceToggled { .. }
                | E::FilterChipAdded(_)
                | E::SavedSearchChosen(_)
                | E::PreviewOpenRequested
                | E::DragOutStarted
        ) {
            self.pending_shell_menu = false;
        }
        self.selection_touched = false;
        self.order_changed_selection = false;
        self.change_is_not_an_edit = false;
        self.saved_search_notice = None;
        let answers_load = matches!(event, E::ViewSettingsLoaded { .. });
        let settings_before = self.settings.clone();
        let scope_before = self.settings_scope.clone();
        let user_sort = matches!(event, E::ColumnClicked(_) | E::SortReset);
        let remap_event = matches!(event, E::RemapRulesChanged { .. });
        let revision = self.hits_revision;
        let adopted = self.hits_generation;
        // Scrolling, a stream's batch and the like cannot change what the selection comes to.
        let keeps_selection = matches!(
            event,
            E::ScrollPositionChanged { .. }
                | E::StreamBatchReceived { .. }
                | E::PreviewToggled
                | E::PreviewWidthChanged(_)
                | E::FocusChanged(_)
                | E::ThumbnailSizeChanged(_)
                | E::ViewSwitched(_)
                // timers and progress: they change the Hits only through `hits_revision`, seen below
                | E::DebounceElapsed { .. }
                | E::ServerPauseElapsed { .. }
                | E::HistoryPauseElapsed { .. }
                | E::SearchTimed { .. }
                | E::UpdateProgressReported { .. }
                | E::UpdatePhaseReported { .. }
                | E::SyncProgressChanged { .. }
                | E::StorageEstimated { .. }
                | E::ExportSizeReceived { .. }
                | E::SearchLocallyListOpened
                | E::SearchLocallyListClosed
                // a finished order says so itself (`order_changed_selection`)
                | E::WorkTick
        );
        let appends_only = matches!(event, E::StreamBatchReceived { .. });
        // A batch holding a Hit that is selected by name (it was selected before this search
        // replaced it, or by a link) makes it count again: the selection comes to more.
        let batch_has_selected = match &event {
            E::StreamBatchReceived { source, hits, .. } => {
                let carried = self.selection.carried.get(source);
                (!self.selection.keys.is_empty() || carried.is_some())
                    && hits.iter().any(|h| {
                        carried.is_some_and(|c| c.contains(&path_hash(h.published_path())))
                            || self
                                .selection
                                .keys
                                .contains(&HitKey::new(source.clone(), h.published_path()))
                    })
            }
            _ => false,
        };
        // (a large named selection is counted when the stream ends: each count is a walk)
        let batch_selected = batch_has_selected && self.selection.named() <= FEW_SELECTED;
        if batch_has_selected && !batch_selected {
            self.existence_owed = true;
        }
        self.handle(event);
        // every event does a slice of the work left (a tick asks for the next): the rows first
        let clock = self.clock.clone();
        let mut budget = order::Budget::new(clock.as_deref());
        let rows_made = self.rows_slice(&mut budget);
        self.settle_awaited_hit();
        self.settle_viewer();
        let stream_ended = self.existence_owed && !self.sources.iter().any(|s| s.streaming);
        if stream_ended {
            self.existence_owed = false;
        }
        if !keeps_selection
            || stream_ended
            || self.selection_touched
            || batch_selected
            || (self.hits_revision != revision && !appends_only)
        {
            self.selection_gen += 1;
        }
        self.persist_search_locally();
        if self.pending_load.is_some()
            && !answers_load
            && !self.change_is_not_an_edit
            && self.in_use.is_none()
        {
            self.edits_during_load
                .record(&settings_before, &self.settings, user_sort);
        }
        self.track_view_settings(settings_before, scope_before, answers_load);
        if self.pending_load.is_none() {
            // no stored settings left to win over
            self.restored_settings = None;
        }
        if self.in_use.is_some() && self.saved_in_use().is_none_or(|s| s.query != self.typed) {
            self.end_saved_search();
        }
        // A key counts as a selection event only if it moved the selection.
        let selection_event = selection_event || self.selection_touched;
        let mut refresh = selection_event
            || remap_event
            || batch_selected
            || stream_ended
            || self.order_changed_selection;
        // Confirmed paths are only good for the search they were found in.
        if self.hits_generation != adopted {
            let known = self.known.take();
            self.discarded.let_go(known);
            refresh = true;
        }
        if self.hits_revision != revision && !appends_only {
            // Until the search has settled, Hits of Sources that have not
            // answered yet are missing, not gone; unshown keys are inert.
            if self.is_start_panel()
                || (self.hits_generation == Some(self.generation) && !self.pending())
            {
                self.prune_selection();
            }
            refresh = true;
        }
        if refresh {
            self.refresh_existence(selection_event);
        }
        // then what the selection comes to
        self.work_slice(&mut budget, rows_made);
    }

    /// The Database the remembered view settings belong to: the only checked
    /// Source, if there is exactly one.
    fn current_scope(&self) -> Option<SourceId> {
        let mut checked = self.sources.iter().filter(|s| s.checked);
        let first = checked.next()?;
        checked.next().is_none().then(|| first.source.id.clone())
    }

    /// Starts waiting for the stored settings of `database`.
    fn begin_load(&mut self, database: SourceId) {
        self.pending_load = Some(database);
        self.edits_during_load = LoadEdits::begin(self.settings.clone());
    }

    /// Asks the host for the stored settings of `database`; edits made since
    /// the wait began (at construction, say) are kept.
    fn request_view_settings(&mut self, database: SourceId) {
        if self.pending_load.as_ref() != Some(&database) {
            self.begin_load(database.clone());
        }
        self.commands
            .push(SearchWindowCommand::LoadViewSettings { database });
    }

    fn persist_view_settings(&mut self, database: SourceId, settings: ViewSettings) {
        self.commands
            .push(SearchWindowCommand::PersistViewSettings { database, settings });
    }

    /// After an event: ask for the settings of a newly active Database, or
    /// persist a change of the current ones (not while a load is pending, and
    /// not for the answer to a load itself).
    fn track_view_settings(
        &mut self,
        before: ViewSettings,
        scope_before: Option<SourceId>,
        answers_load: bool,
    ) {
        let scope = self.current_scope();
        if scope != scope_before {
            self.settings_scope = scope.clone();
            self.pending_load = None;
            // A change of scope ends the Saved search: its settings stay
            // shown (a multi-Source scope keeps the last ones, as in
            // search-window/13) and a single Database's load, if any,
            // replaces them. The parked settings belonged to the old Database.
            self.in_use = None;
            if let Some(database) = scope {
                self.request_view_settings(database);
            }
            return;
        }
        if self.settings == before || answers_load || self.change_is_not_an_edit {
            return;
        }
        // The settings are keyed per Saved search while one is in use.
        if self.in_use.is_some() {
            self.store_changed_settings();
        } else if self.pending_load.is_none()
            && let Some(database) = scope
        {
            self.persist_view_settings(database, self.settings.clone());
        }
    }

    /// Makes sanitized `settings` the settings in force, with one `set_sort`
    /// call; a sort the columns cannot show becomes Ranked.
    fn apply_view_settings(&mut self, settings: ViewSettings) {
        let mut settings = settings.normalised();
        let sort = std::mem::replace(&mut settings.sort, self.settings.sort);
        self.settings = settings;
        self.set_sort(sort);
    }

    /// The loaded settings arrived: apply them with the user's changes made
    /// meanwhile merged in, persisting only if that differs from what is stored.
    fn settings_loaded(&mut self, settings: ViewSettings) {
        self.pending_load = None;
        let edits = std::mem::take(&mut self.edits_during_load);
        let stored = settings.clone().sanitized();
        // what the merge is laid over, and what it must differ from to be written
        let (base, baseline) = match self.restored_settings.take() {
            // the Window state's settings win; only the user's later edits differ from them
            Some(restored) => {
                let restored = restored.normalised();
                (restored.clone(), restored)
            }
            None => (settings, stored),
        };
        let merged = edits.merge(base).normalised();
        let changed = merged != baseline;
        if let Some(in_use) = &mut self.in_use {
            // Not shown now: the Database's settings come back with the
            // Database when the Saved search ends.
            in_use.parked = merged.clone();
        } else {
            self.apply_view_settings(merged.clone());
        }
        if changed && let Some(database) = self.settings_scope.clone() {
            self.persist_view_settings(database, merged);
        }
    }

    fn handle(&mut self, event: SearchWindowEvent) {
        match event {
            SearchWindowEvent::Opened => {
                if let Some(database) = self.settings_scope.clone() {
                    self.request_view_settings(database);
                }
            }
            SearchWindowEvent::MenuAction(MenuAction::Settings) => self
                .commands
                .push(SearchWindowCommand::OpenSettings { category: None }),
            SearchWindowEvent::MenuAction(MenuAction::AddFolder) => {
                if let Some(server) = self.admin_servers.iter().next() {
                    self.commands.push(SearchWindowCommand::OpenAddFolder {
                        server: server.clone(),
                    });
                }
            }
            SearchWindowEvent::SaveSearchRequested { name, store } => self.save_search(name, store),
            SearchWindowEvent::SavedSearchesLoaded {
                store,
                searches,
                skipped,
            } => {
                // the Guest has no account
                let guest_store = match &store {
                    SavedSearchStore::Local => false,
                    SavedSearchStore::Account { server } => self.is_guest_server(Some(server)),
                };
                if !guest_store {
                    self.saved_searches_loaded(store, searches, skipped)
                }
            }
            SearchWindowEvent::SavedSearchChosen(key) => self.choose_saved_search(key),
            SearchWindowEvent::SaveSearchStored { key, id } => self.save_stored(key, id),
            SearchWindowEvent::SaveSearchFailed { key } => self.save_failed(key),
            SearchWindowEvent::ViewSwitched(view) => self.settings.view = view,
            SearchWindowEvent::ThumbnailSizeChanged(size) => {
                if self.settings.view == ViewMode::Thumbnails {
                    self.settings.thumbnail_size =
                        size.clamp(MIN_THUMBNAIL_SIZE, MAX_THUMBNAIL_SIZE);
                }
            }
            SearchWindowEvent::PreviewToggled if self.platform.phone => {
                self.toggle_sheet(Sheet::Preview)
            }
            SearchWindowEvent::PreviewToggled if self.link_preview => self.link_preview = false,
            SearchWindowEvent::PreviewToggled if self.preview_start_closed => {
                self.preview_start_closed = false;
                self.settings.preview_open = true;
            }
            SearchWindowEvent::PreviewToggled => {
                self.settings.preview_open = !self.settings.preview_open
            }
            SearchWindowEvent::PanesStartClosed if !self.platform.phone => {
                self.sidebar_collapsed = true;
                self.leave_panel();
                self.preview_start_closed = true;
            }
            SearchWindowEvent::PanesStartClosed => {}
            SearchWindowEvent::QueryBlurred => {
                // Autocomplete closes with the focus and stays closed (painted and for Tab)
                // until the next edit or caret move
                self.suggestions_dismissed = true;
                if self.platform.phone && self.focus == Focus::Query {
                    self.focus = Focus::Results;
                }
            }
            SearchWindowEvent::SheetClosed(sheet) => {
                if self.sheet == Some(sheet) {
                    self.close_sheet();
                }
            }
            SearchWindowEvent::PhoneLayoutChanged(phone) => {
                if self.platform.phone != phone {
                    self.platform.phone = phone;
                    self.close_sheet();
                    self.leave_panel();
                    if phone && self.focus == Focus::Query {
                        self.focus = Focus::Results;
                    }
                }
            }
            SearchWindowEvent::PreviewWidthChanged(width) => {
                self.settings.preview_width = width.clamp(MIN_PREVIEW_WIDTH, MAX_PREVIEW_WIDTH);
            }
            SearchWindowEvent::ViewSettingsLoaded { database, settings } => {
                if self.pending_load.as_ref() == Some(&database) {
                    self.settings_loaded(settings.unwrap_or_default());
                }
            }
            SearchWindowEvent::HitClicked { hit, modifier } => {
                self.context_menu_open = false;
                self.click(hit, modifier);
            }
            SearchWindowEvent::HitLinkFollowed { link } => self.follow_hit_link(link),
            SearchWindowEvent::HitLinkGone => self.hit_link_gone = true,
            SearchWindowEvent::ViewerOpened => self.viewer_open = self.focused_hit_viewable(),
            SearchWindowEvent::ViewerClosed => self.viewer_open = false,
            SearchWindowEvent::WindowStateRestored { state } => self.restore_window_state(&state),
            SearchWindowEvent::WindowStateNavigated { state } => self.navigate_window_state(&state),
            SearchWindowEvent::HitLinkGoneDismissed => {
                let restore = std::mem::take(&mut self.link_unchecked);
                let query = self.link_query.take();
                self.hit_link_gone = false;
                self.awaited = None;
                if let Some(query) = query
                    && self.typed == query
                {
                    self.handle(SearchWindowEvent::QueryChanged(String::new()));
                }
                for source in restore {
                    self.handle(SearchWindowEvent::SourceToggled {
                        source,
                        checked: true,
                    });
                }
            }
            SearchWindowEvent::SelectAll => {
                self.context_menu_open = false;
                self.selection_touched = true;
                self.selection = SelectedSet::new(
                    HashSet::new(),
                    Some(AllSelected {
                        lens: self
                            .sources
                            .iter()
                            .map(|s| if s.checked { s.hits.len() } else { 0 })
                            .collect(),
                        except: HashSet::new(),
                    }),
                );
            }
            SearchWindowEvent::ContextMenuRequested { hit } => {
                if self.row_position(&self.row_order(), &hit).is_none() {
                    return;
                }
                if !self.is_selected(&hit) {
                    self.click(hit.clone(), ClickModifier::Plain);
                }
                self.focused_hit = Some(hit);
                self.context_menu_open = true;
            }
            SearchWindowEvent::ExplorerMenuRequested { hit } => {
                if self.row_position(&self.row_order(), &hit).is_none() {
                    return;
                }
                if !self.is_selected(&hit) {
                    self.click(hit.clone(), ClickModifier::Plain);
                }
                self.focused_hit = Some(hit);
                self.context_menu_open = true;
                self.show_shell_menu_or_ours();
            }
            SearchWindowEvent::ActionInvoked(action) => {
                self.context_menu_open = false;
                self.invoke(action);
            }
            SearchWindowEvent::PreviewOpenRequested => self.open_preview_target(),
            SearchWindowEvent::DragOutStarted => self.drag_out(),
            SearchWindowEvent::KeyPressed { key, modifiers } => {
                self.press_key(key, modifiers, true)
            }
            SearchWindowEvent::KeyPressedOutsideQueryField { key, modifiers } => {
                self.press_key(key, modifiers, false)
            }
            SearchWindowEvent::ContextMenuDismissed => self.context_menu_open = false,
            SearchWindowEvent::FocusChanged(focus) => {
                if focus != self.focus {
                    self.context_menu_open = false;
                }
                self.focus = focus;
            }
            SearchWindowEvent::PathsChecked { batch, results } => {
                // Only paths still requested in this very batch are touched.
                // The early return also keeps a stale answer from consuming
                // `pending_shell_menu`.
                // (the answers are applied a slice at a time: `answered_paths`)
                self.known.receive(batch, results);
            }
            SearchWindowEvent::ContentPermissionChanged(held) => {
                self.platform.content_permission = held;
                // the rules changed: a refusal of before is asked again
                self.content_refused.clear();
            }
            SearchWindowEvent::ContentRefused(hit) => {
                self.content_refused.insert(hit);
            }
            SearchWindowEvent::RemapRulesChanged { server, rules } => {
                self.remap_rules.insert(server_key(&server), rules);
            }
            SearchWindowEvent::LanguageChanged(language) => {
                self.platform.language = language;
            }
            event @ (SearchWindowEvent::LanguageChosen(_)
            | SearchWindowEvent::UserMenuItemChosen { .. }
            | SearchWindowEvent::SyncFinished { .. }
            | SearchWindowEvent::SearchLocallyListOpened
            | SearchWindowEvent::SearchLocallyListClosed
            | SearchWindowEvent::StorageEstimated { .. }
            | SearchWindowEvent::MeteredConnectionChanged(_)
            | SearchWindowEvent::SearchLocallyToggled { .. }
            | SearchWindowEvent::ExportSizeReceived { .. }
            | SearchWindowEvent::ExportSizeFailed { .. }
            | SearchWindowEvent::SearchLocallyConfirmed { .. }
            | SearchWindowEvent::SearchLocallyDeclined { .. }
            | SearchWindowEvent::SearchLocallyRestored { .. }
            | SearchWindowEvent::SearchLocallyRestoring { .. }
            | SearchWindowEvent::SearchLocallyRestoreEnded { .. }
            | SearchWindowEvent::LocalSearchUnavailable { .. }
            | SearchWindowEvent::LocalEngineBusy { .. }
            | SearchWindowEvent::LocalEngineFree { .. }
            | SearchWindowEvent::SyncRequested { .. }
            | SearchWindowEvent::SyncProgressChanged { .. }
            | SearchWindowEvent::SyncFailed { .. }) => self.handle_web(event),
            SearchWindowEvent::QueryChanged(text) => {
                self.suggestions_dismissed = false;
                self.forget_hit_link();
                self.history_open = false;
                self.context_menu_open = false;
                self.focus = Focus::Query;
                self.query_error = None;
                self.chip_notice = None;
                let parsed = if text.trim().is_empty() {
                    Query::parse("")
                } else {
                    Query::parse(&text)
                };
                let parsed = match parsed {
                    Ok(parsed) => parsed,
                    Err(error) => {
                        // Keep the previous search, its Hits and its timers.
                        self.query_error = Some(query_error_message(&text, &error));
                        self.typed = text;
                        self.clamp_cursor();
                        return;
                    }
                };
                self.parsed = parsed;
                self.generation += 1;
                self.source_gone = None;
                self.source_gone_names.clear();
                self.content_refused.clear();
                self.local_started = false;
                self.server_started = false;
                self.server_pause_scheduled = false;
                self.typed = text.clone();
                self.query = text;
                self.clamp_cursor();
                for pos in 0..self.sources.len() {
                    self.cancel_in_flight(pos);
                    self.sources[pos].local_in_flight = false;
                }
                if self.is_start_panel() {
                    self.carry_all_sources();
                    for pos in 0..self.sources.len() {
                        let old = self.sources[pos].clear_result();
                        self.discard(old);
                    }
                    self.hits_replaced();
                    self.hits_generation = None;
                } else {
                    // Previous rows stay until the new search returns.
                    self.commands.push(SearchWindowCommand::ScheduleDebounce {
                        generation: self.generation,
                        delay_ms: LOCAL_DEBOUNCE_MS,
                    });
                    if self.active(SearchPath::Server).next().is_some() {
                        self.schedule_server_pause();
                    }
                }
            }
            SearchWindowEvent::WorkTick => self.work_scheduled = false,
            SearchWindowEvent::DebounceElapsed { generation } => {
                if self.is_current(generation) {
                    self.start_local();
                }
            }
            SearchWindowEvent::EnterPressed => {
                if !self.is_start_panel() {
                    self.start_local();
                    self.start_server();
                    self.retry_refused();
                    if self.query_error.is_none() {
                        self.record_history();
                    }
                }
            }
            SearchWindowEvent::ServerPauseElapsed { generation } => {
                if self.is_current(generation) {
                    self.start_server();
                }
            }
            SearchWindowEvent::ServerPageReceived {
                generation,
                source,
                offset,
                hits,
                total,
                capped,
            } => {
                if !self.awaits_server(generation, &source) {
                    return;
                }
                let Some(pos) = self.accept_result(generation, &source) else {
                    return;
                };
                self.hits_revision += 1;
                if offset == 0 {
                    self.carry_source(pos);
                    self.new_epoch();
                }
                let state = &mut self.sources[pos];
                state.health = SourceHealth::Reachable;
                state.narrow.forget();
                let old = if offset == 0 {
                    // the answer replaces what the earlier one lacked
                    state.incomplete = false;
                    state.replace_hits(hits.into())
                } else if offset == state.hits.len() as u64 {
                    state.hits.extend(hits);
                    state.unshifted = state.hits.len();
                    Hits::default()
                } else {
                    return; // duplicate or out-of-order page
                };
                state.total = total;
                state.capped |= capped;
                let any = !state.hits.is_empty();
                self.discard(old);
                self.note_hits(any);
            }
            SearchWindowEvent::StreamStarted { generation, source } => {
                let Some(pos) = self.accept_result(generation, &source) else {
                    return;
                };
                if self.sources[pos].in_flight_generation != Some(generation) {
                    return;
                }
                self.carry_source(pos);
                self.hits_replaced();
                let old = self.sources[pos].clear_result();
                self.discard(old);
                let state = &mut self.sources[pos];
                state.streaming = true;
                state.streamed = true;
                state.health = SourceHealth::Reachable;
            }
            SearchWindowEvent::StreamBatchReceived {
                generation,
                source,
                hits,
            } => {
                let Some(pos) = self.accept_stream(generation, &source) else {
                    return;
                };
                // the rows come in when they are ordered, and move the view then (`order::install`)
                self.sources[pos].narrow.forget();
                self.sources[pos].hits.extend(hits);
                self.sources[pos].total = self.sources[pos].hits.len() as u64;
                self.hits_revision += 1;
                let any = !self.sources[pos].hits.is_empty();
                self.note_hits(any);
            }
            SearchWindowEvent::StreamTrailerReceived {
                generation,
                source,
                total,
                capped,
                complete,
            } => {
                if let Some(pos) = self.accept_stream(generation, &source) {
                    let state = &mut self.sources[pos];
                    state.total = total;
                    state.capped = capped;
                    state.incomplete = !complete;
                    state.streaming = false;
                    state.narrow.settle_answer(state.refresh_pending);
                    self.finish_in_flight(pos, generation);
                    self.rerun_if_refresh_pending(pos);
                }
            }
            SearchWindowEvent::StreamCutOff { generation, source } => {
                if let Some(pos) = self.accept_stream(generation, &source) {
                    self.finish_in_flight(pos, generation);
                    self.end_stream_incomplete(pos);
                }
            }
            SearchWindowEvent::StreamCancelRequested => {
                self.cancel_streams();
            }
            SearchWindowEvent::ScrollPositionChanged {
                top_row,
                visible_rows,
            } => {
                self.scroll_top = top_row;
                self.visible_rows = visible_rows;
                if top_row == 0 {
                    self.new_above = 0;
                }
            }
            SearchWindowEvent::GridColumnsChanged { per_row } => {
                self.grid_columns = per_row.max(1);
            }
            SearchWindowEvent::NewAboveActivated => {
                self.scroll_top = 0;
                self.new_above = 0;
            }
            SearchWindowEvent::ServerSearchFinished { generation, source } => {
                if self.awaits_server(generation, &source)
                    && let Some(pos) = self.accept_result(generation, &source)
                {
                    let state = &mut self.sources[pos];
                    if state.in_flight_generation == Some(generation) && !state.streaming {
                        state.narrow.settle_answer(state.refresh_pending);
                    }
                    self.finish_in_flight(pos, generation);
                    self.rerun_if_refresh_pending(pos);
                }
            }
            SearchWindowEvent::SourceToggled { source, checked } => {
                self.forget_hit_link();
                if let Some(pos) = self.position_of(&source) {
                    let was_checked = self.sources[pos].checked;
                    self.sources[pos].checked = checked;
                    if !checked {
                        // its selected Hits go with it (as `prune_selection` would take them)
                        if let Some(all) = &mut self.selection.all
                            && let Some(n) = all.lens.get_mut(pos)
                        {
                            *n = 0;
                        }
                        self.abandon_search(pos, true);
                        self.scroll_top = 0;
                        self.searches_begun += 1;
                        self.new_above = 0;
                        self.prune_selection();
                    } else if !was_checked {
                        self.sources[pos].unshifted = self.sources[pos].hits.len();
                        self.start_checked_source(pos);
                    }
                }
            }
            SearchWindowEvent::ServerSearchFailed { generation, source } => {
                if self.awaits_server(generation, &source)
                    && let Some(pos) = self.accept_result(generation, &source)
                {
                    self.finish_in_flight(pos, generation);
                    let state = &mut self.sources[pos];
                    state.refresh_pending = false;
                    state.narrow.forget();
                    state.health = SourceHealth::Unreachable;
                    if state.falls_back_to_synced() {
                        self.carry_source(pos);
                        let old = self.sources[pos].clear_result();
                        self.discard(old);
                        self.hits_replaced();
                        self.run_local(pos);
                    }
                }
            }
            SearchWindowEvent::ServerSearchRateLimited {
                generation,
                source,
                retry_after_secs,
            } => self.server_search_refused(generation, &source, |state| {
                state.rate_limited = Some(retry_after_secs);
            }),
            SearchWindowEvent::ServerSearchUnauthorized { generation, source } => {
                self.server_search_refused(generation, &source, |state| state.unauthorized = true)
            }
            SearchWindowEvent::SourceHealthChanged { source, health } => {
                if let Some(pos) = self.position_of(&source) {
                    let was = std::mem::replace(&mut self.sources[pos].health, health);
                    if was != health {
                        // Held Hits may come from the Synced index fallback,
                        // and a Source turning Unreachable is searched
                        // through its Synced index, not narrowed.
                        self.sources[pos].narrow.forget();
                    }
                    if was == SourceHealth::Unreachable && health == SourceHealth::Reachable {
                        self.refresh_source(pos);
                    }
                }
            }
            SearchWindowEvent::ServerUnreachable { server, guest } => {
                self.down_servers.retain(|d| d.server != server);
                self.down_servers.push(DownServer { server, guest });
            }
            SearchWindowEvent::SourceStorageChanged { source, problem } => {
                if let Some(pos) = self.toggle_pos(&source) {
                    self.sources[pos].storage_problem = problem;
                }
            }
            SearchWindowEvent::SidebarToggled if self.platform.phone => {
                self.toggle_sheet(Sheet::Sources)
            }
            SearchWindowEvent::SidebarToggled => {
                self.sidebar_collapsed = !self.sidebar_collapsed;
                if self.sidebar_collapsed {
                    self.leave_panel();
                }
            }
            SearchWindowEvent::ColumnClicked(column) => {
                let Some(key) = column.sort_key() else {
                    return;
                };
                if !self.shown_columns().contains(&column) {
                    return;
                }
                self.set_sort(match self.settings.sort {
                    Order::By(k, Direction::Ascending) if k == key => {
                        Order::By(key, Direction::Descending)
                    }
                    _ => Order::By(key, Direction::Ascending),
                });
            }
            SearchWindowEvent::SortReset => self.set_sort(Order::Ranked),
            SearchWindowEvent::ColumnAdded(column) => {
                ColumnOp::Added(column).apply(&mut self.settings.optional_columns);
            }
            SearchWindowEvent::ColumnRemoved(column) => {
                ColumnOp::Removed(column).apply(&mut self.settings.optional_columns);
                if !sortable_with(self.settings.sort, &self.settings.optional_columns) {
                    self.set_sort(Order::Ranked);
                }
            }
            SearchWindowEvent::ChipSet { chip, value } => {
                if chip != Chip::Case && chip != Chip::Fold && value.trim().is_empty() {
                    return self.handle(SearchWindowEvent::ChipCleared(chip));
                }
                self.chip_notice = None;
                self.edit_chip(chip, &value, |text, parsed, cursor| {
                    chips::set(text, parsed, chip, &value, cursor)
                });
            }
            SearchWindowEvent::ChipCleared(chip) => {
                self.chip_notice = None;
                if self.edit_chip(chip, "", |text, parsed, cursor| {
                    chips::clear(text, parsed, chip, cursor)
                }) {
                    self.added_chips.retain(|c| *c != chip);
                }
            }
            SearchWindowEvent::FilterChipAdded(chip) => {
                self.chip_notice = None;
                if !chip.is_always_shown() && !self.added_chips.contains(&chip) {
                    self.added_chips.push(chip);
                }
            }
            SearchWindowEvent::CursorSynced(cursor) => {
                self.cursor = cursor;
                self.clamp_cursor();
            }
            SearchWindowEvent::CursorMoved(cursor) => {
                // a report of the caret where it was (a key coming up) is not a move
                if cursor != self.cursor {
                    self.suggestions_dismissed = false;
                }
                self.chip_notice = None;
                self.cursor = cursor;
                self.clamp_cursor();
            }
            SearchWindowEvent::LastSyncedChanged { source, age_secs } => {
                if let Some(pos) = self.position_of(&source)
                    && !self.ignores_sync_reports(pos)
                {
                    let was = self.sources[pos].falls_back_to_synced();
                    let was_local = self.sources[pos].searches_synced_index();
                    self.sources[pos].last_synced_age_secs = age_secs;
                    if age_secs.is_none() {
                        self.estimate_storage();
                    }
                    if was != self.sources[pos].falls_back_to_synced() {
                        // Its Hits come from the other side of the fallback.
                        self.sources[pos].narrow.forget();
                    }
                    if was_local != self.sources[pos].searches_synced_index() {
                        self.search_path_changed(pos);
                    }
                }
            }
            SearchWindowEvent::UpdateRequested { source } => {
                if let Some(pos) = self.position_of(&source)
                    && self.sources[pos].update.request_start()
                {
                    self.commands
                        .push(SearchWindowCommand::StartUpdate { source });
                }
            }
            SearchWindowEvent::SyncNowRequested { source } => {
                if !self.platform.web
                    && let Some(pos) = self.position_of(&source)
                    && self.sources[pos].source.can_sync_now()
                {
                    self.commands.push(SearchWindowCommand::SyncNow { source });
                }
            }
            SearchWindowEvent::UpdateAllRequested => {
                for s in &mut self.sources {
                    if s.source.kind == SourceKind::Local && s.update.request_start() {
                        self.commands.push(SearchWindowCommand::StartUpdate {
                            source: s.source.id.clone(),
                        });
                    }
                }
            }
            SearchWindowEvent::UpdateStopRequested { source } => {
                if let Some(pos) = self.position_of(&source)
                    && self.sources[pos].update.request_stop()
                {
                    self.commands
                        .push(SearchWindowCommand::StopUpdate { source });
                }
            }
            SearchWindowEvent::UpdateQueued { source } => {
                if let Some(pos) = self.position_of(&source) {
                    self.sources[pos].update.queued();
                }
            }
            SearchWindowEvent::UpdateProgressReported { source, report } => {
                if let Some(pos) = self.position_of(&source) {
                    self.sources[pos].update.progress(report);
                }
            }
            SearchWindowEvent::UpdatePhaseReported { source, phase } => {
                if let Some(pos) = self.position_of(&source) {
                    self.sources[pos].update.phase_only(Some(phase), None);
                }
            }
            SearchWindowEvent::UpdateFinished {
                source,
                outcome,
                now,
            } => {
                if let Some(pos) = self.position_of(&source) {
                    let server = self.sources[pos].source.server.clone();
                    // A Server's new Index version arrives as `IndexUpdated`;
                    // a local Update has no other word that it replaced the Index.
                    let seen = std::mem::take(&mut self.sources[pos].index_replaced_in_update);
                    if server.is_none() && outcome == UpdateOutcome::Succeeded && !seen {
                        self.sources[pos].narrow.forget();
                        self.refresh_source(pos);
                    }
                    if self.sources[pos].update.finished(outcome, now) {
                        self.commands.push(SearchWindowCommand::NotifyUpdate {
                            source,
                            server,
                            outcome,
                        });
                    }
                }
            }
            SearchWindowEvent::ServerAdminChanged { server, admin } => {
                if admin && !self.is_guest_server(Some(&server)) {
                    self.admin_servers.insert(server.clone());
                } else {
                    self.admin_servers.remove(&server);
                }
                // the Guest is never the Admin
                let access = if admin && !self.is_guest_server(Some(&server)) {
                    UpdateAccess::ServerAdmin
                } else {
                    UpdateAccess::ServerUser
                };
                for s in &mut self.sources {
                    if s.source.server.as_deref() == Some(server.as_str()) {
                        s.update.set_access(access);
                    }
                }
            }
            SearchWindowEvent::ServerSavedSearchesChanged { server } => {
                if !self.is_guest_server(Some(&server)) {
                    self.commands
                        .push(SearchWindowCommand::LoadAccountSavedSearches { server });
                }
            }
            SearchWindowEvent::ServerDatabasesChanged {
                server,
                guest,
                databases,
            } => {
                self.server_databases_changed(&server, guest, databases);
            }
            SearchWindowEvent::LocalDatabasesChanged { databases } => {
                self.local_databases_changed(databases);
            }
            SearchWindowEvent::IndexUpdated { source } => {
                if let Some(pos) = self.position_of(&source) {
                    // Its held Hits are of the old Index version.
                    self.sources[pos].narrow.forget();
                    if self.sources[pos].source.server.is_none() {
                        self.sources[pos].index_replaced_in_update =
                            self.sources[pos].update.is_active();
                    }
                    // A Source searched from its Synced index is refreshed when
                    // its sync finishes, not before the new Index version is in.
                    if !self.sources[pos].searches_synced_index() {
                        self.refresh_source(pos);
                    }
                    self.index_updated_sync(pos);
                }
            }
            SearchWindowEvent::SuggestionAccepted(text) => {
                let Some((start, _)) = self.completion() else {
                    return;
                };
                if !self.completions().contains(&text) {
                    return;
                }
                let chars: Vec<char> = self.typed.chars().collect();
                let mut edited: String = chars[..start].iter().collect();
                edited.push_str(&text);
                edited.extend(&chars[self.cursor.min(chars.len())..]);
                self.replace_query(edited, start + text.chars().count());
            }
            SearchWindowEvent::HistoryLoaded(entries) => {
                self.history.clear();
                for entry in entries {
                    if !self.history.contains(&entry) && !entry.trim().is_empty() {
                        self.history.push(entry);
                    }
                }
                self.history.truncate(self.history_limit);
            }
            SearchWindowEvent::HistoryLimitChanged(limit) => {
                self.history_limit = limit as usize;
                if self.history.len() > self.history_limit {
                    self.history.truncate(self.history_limit);
                    self.commands.push(SearchWindowCommand::StoreHistory {
                        entries: self.history.clone(),
                    });
                }
            }
            SearchWindowEvent::HistoryRequested => {
                if !self.history_open {
                    self.history_highlight = None;
                }
                self.history_open = self.history_requestable();
            }
            SearchWindowEvent::HistoryPauseElapsed { generation } => {
                let has_hits = self.hits_generation == Some(generation)
                    && self.sources.iter().any(|s| s.checked && !s.hits.is_empty());
                if generation == self.generation
                    && self.query_error.is_none()
                    && self.typed == self.query
                    && has_hits
                {
                    self.record_history();
                }
            }
            SearchWindowEvent::HistoryDismissed => self.history_open = false,
            SearchWindowEvent::HistoryItemChosen(text) => {
                if !self.history.contains(&text) {
                    return;
                }
                let end = text.chars().count();
                self.replace_query(text, end);
                self.handle(SearchWindowEvent::EnterPressed);
            }
            SearchWindowEvent::LocalHitsReceived {
                generation,
                source,
                hits,
                capped,
            } => {
                if self.awaits_local(&source)
                    && let Some(pos) = self.accept_result(generation, &source)
                {
                    self.note_hits(!hits.is_empty());
                    self.carry_source(pos);
                    self.hits_replaced();
                    let state = &mut self.sources[pos];
                    state.total = hits.len() as u64;
                    let old = state.replace_hits(hits.into());
                    state.capped = capped;
                    state.local_in_flight = false;
                    state.narrow.settle_answer(state.refresh_pending);
                    self.discard(old);
                    self.rerun_if_refresh_pending(pos);
                }
            }
            SearchWindowEvent::SearchTimed {
                generation,
                source,
                elapsed_ms,
            } => {
                // Not an answer: it must not discard the previous Hits.
                if self.is_current(generation)
                    && let Some(pos) = self.position_of(&source)
                {
                    self.sources[pos].elapsed = Some((generation, elapsed_ms));
                }
            }
        }
    }

    /// Takes the side effects queued since the last call.
    pub fn drain_commands(&mut self) -> Vec<SearchWindowCommand> {
        std::mem::take(&mut self.commands)
    }

    /// Hits were replaced or removed: the display order starts again.
    fn hits_replaced(&mut self) {
        self.hits_revision += 1;
        self.new_epoch();
    }

    /// The Hits' indexes mean other Hits from now on: a Select all (which names Hits by index,
    /// not by key) does not outlive them.
    fn new_epoch(&mut self) {
        self.order_epoch += 1;
    }

    fn carry_all_sources(&mut self) {
        for pos in 0..self.sources.len() {
            self.carry_source(pos);
        }
    }

    /// The Source position and index of the Hit `key` names, if held.
    fn find_hit(&self, key: &HitKey) -> Option<(usize, usize)> {
        let pos = self.position_of(&key.source)?;
        let hits = &self.sources[pos].hits;
        let mut index = self.hit_index.lock().unwrap_or_else(|e| e.into_inner());
        if index.epoch != self.order_epoch || index.sources.len() != self.sources.len() {
            index.epoch = self.order_epoch;
            index.sources = self.sources.iter().map(|_| (0, HashMap::new())).collect();
        }
        let (indexed, by_hash) = &mut index.sources[pos];
        if *indexed > hits.len() {
            *indexed = 0;
            by_hash.clear();
        }
        for (i, hit) in hits
            .iter_from(*indexed)
            .enumerate()
            .map(|(k, h)| (*indexed + k, h))
        {
            by_hash
                .entry(path_hash(hit.published_path()))
                .or_insert(i as u32);
        }
        *indexed = hits.len();
        // An absent hash is an absent Hit; only a hash the index holds for another path (two
        // paths sharing a hash) needs the scan.
        let i = match by_hash.get(&path_hash(&key.published_path)) {
            None => return None,
            Some(&i) if hits[i as usize].published_path() == key.published_path => i as usize,
            Some(_) => {
                count(&self.work.hits_scanned, hits.len());
                hits.iter()
                    .position(|h| h.published_path() == key.published_path)?
            }
        };
        Some((pos, i))
    }

    /// Where the Hit `key` is in `order`, if it is shown.
    fn row_position(&self, order: &RowOrder, key: &HitKey) -> Option<usize> {
        let (pos, i) = self.find_hit(key)?;
        if !self.sources[pos].checked {
            return None;
        }
        let sort = order.key.sort;
        let hit = &self.sources[pos].hits[i];
        let fold = hit_fold_key(sort, hit);
        let mut other_fold = String::new();
        let at = order.rows.partition_point(|&(p, j)| {
            let other = &self.sources[p as usize].hits[j as usize];
            hit_fold_key_into(&mut other_fold, sort, other);
            compare_hits(sort, other, &other_fold, hit, &fold)
                .then(p.cmp(&(pos as u32)))
                .then(j.cmp(&(i as u32)))
                .is_lt()
        });
        (order.rows.get(at) == Some(&(pos as u32, i as u32))).then_some(at)
    }

    /// The key of the Hit at row `at` of `order`.
    fn row_key(&self, order: &RowOrder, at: usize) -> HitKey {
        let (pos, i) = order.rows[at];
        let state = &self.sources[pos as usize];
        HitKey::new(
            state.source.id.clone(),
            state.hits[i as usize].published_path(),
        )
    }

    /// The selected rows, in display order.
    fn selected_picks(&self, order: &RowOrder) -> Vec<Pick> {
        let sel = &self.selection;
        if sel.is_empty() {
            return Vec::new();
        }
        if sel.all.is_none() && sel.carried.is_empty() && sel.keys.len() <= FEW_SELECTED {
            count(&self.work.picks_walked, sel.keys.len());
            let mut at: Vec<usize> = sel
                .keys
                .iter()
                .filter_map(|k| self.row_position(order, k))
                .collect();
            at.sort_unstable();
            return at.into_iter().map(|at| order.rows[at]).collect();
        }
        // Many: one pass over the rows against the Hits named, with no key made per row.
        count(&self.work.picks_walked, order.rows.len());
        let picks_of = |keys: &HashSet<HitKey>| -> HashSet<Pick> {
            keys.iter()
                .filter_map(|k| self.find_hit(k))
                .map(|(pos, i)| (pos as u32, i as u32))
                .collect()
        };
        let named = picks_of(&sel.keys);
        let except = sel
            .all
            .as_ref()
            .map(|a| picks_of(&a.except))
            .unwrap_or_default();
        order
            .rows
            .iter()
            .copied()
            .filter(|&pick| {
                if sel.covers(pick.0 as usize, pick.1 as usize) {
                    !except.contains(&pick)
                } else {
                    named.contains(&pick) || self.carried_has(pick.0 as usize, pick.1 as usize)
                }
            })
            .collect()
    }

    /// The row of Hit `i` of the Source at `pos`.
    fn row_data(&self, pos: usize, i: usize) -> RowData {
        count(&self.work.rows_built, 1);
        let state = &self.sources[pos];
        let hit = &state.hits[i];
        let (path, prefix) = self.remapped(state, hit);
        let path_ranges = hit
            .path_match_ranges()
            .iter()
            .filter_map(|r| match prefix {
                None => Some(r.clone()),
                Some(p) => {
                    // Text the rule replaced is no longer shown.
                    let start = r.start.max(p.published_len);
                    (start < r.end).then(|| {
                        start - p.published_len + p.target_len
                            ..r.end - p.published_len + p.target_len
                    })
                }
            })
            .collect();
        RowData {
            row: Row {
                source: state.source.id.clone(),
                hit: hit.clone(),
                path,
                source_kind: state.source.kind,
                remapped: prefix.is_some(),
                path_ranges,
                source_name: state.column_name.clone(),
                has_web_link: hit.web_link().is_some(),
                has_web_folder_link: hit.web_folder_link().is_some(),
                content_allowed: self.content_allowed(&state.source, hit),
                selected: self.is_selected_hit(pos, i),
            },
        }
    }

    /// The path shown for a Hit and the Remap prefix that produced it.
    fn remapped(&self, state: &SourceState, hit: &Hit) -> (String, Option<RemappedPrefix>) {
        match (&state.source.server, state.source.kind) {
            (Some(server), SourceKind::Server) => self.remap_rules.get(&server_key(server)),
            _ => None,
        }
        .map_or_else(
            || (hit.published_path().to_string(), None),
            |rules| remap_path(rules, hit.published_path()),
        )
    }

    /// The Hit and the Source of a selected row.
    fn pick(&self, (pos, i): Pick) -> (&SourceState, &Hit) {
        let state = &self.sources[pos as usize];
        (state, &state.hits[i as usize])
    }

    /// The path of a Hit as the host opens it (the Published path where no Remap rule applies),
    /// and whether the host can reach it.
    fn pick_path<'a>(&'a self, state: &'a SourceState, hit: &'a Hit) -> (Cow<'a, str>, bool) {
        path_with(&self.remap_rules, state, hit)
    }

    /// The selected rows' action targets, with whether each is reachable.
    fn selected_targets<'a>(
        &'a self,
        picks: &'a [Pick],
    ) -> impl Iterator<Item = (ActionTarget, bool)> + 'a {
        picks.iter().map(|&p| {
            let (state, hit) = self.pick(p);
            let (path, reachable) = self.pick_path(state, hit);
            (
                ActionTarget {
                    source: state.source.id.clone(),
                    published_path: hit.published_path().to_string(),
                    server: state.source.server.clone(),
                    path: path.into_owned(),
                },
                reachable,
            )
        })
    }

    /// The distinct Web folder links of the selected Hits that have one, in
    /// display order.
    fn web_folder_links_of(&self, picks: &[Pick]) -> Vec<String> {
        let mut links: Vec<String> = Vec::new();
        for link in picks
            .iter()
            .filter_map(|&p| self.pick(p).1.web_folder_link())
        {
            if !links.iter().any(|l| l == link) {
                links.push(link.to_string());
            }
        }
        links
    }

    /// The Web links of the selected Hits that have one, in display order.
    fn web_links_of(&self, picks: &[Pick]) -> Vec<String> {
        picks
            .iter()
            .filter_map(|&p| self.pick(p).1.web_link().map(str::to_string))
            .collect()
    }

    /// Opens the Hit the Preview pane shows.
    fn open_preview_target(&mut self) {
        if self.platform.web || !self.preview_shown() {
            return;
        }
        let Some(focused) = self.focused_hit.clone() else {
            return;
        };
        let order = self.row_order();
        let Some((pos, i)) = self.row_position(&order, &focused).map(|at| order.rows[at]) else {
            return;
        };
        let Some((target, true)) = self.selected_targets(&[(pos, i)]).next() else {
            return;
        };
        let targets = vec![target];
        self.record_history();
        self.commands.push(SearchWindowCommand::Open { targets });
    }

    /// A user's own change of Query or Sources ends what a followed Hit link
    /// was waiting for, and takes its message down.
    fn forget_hit_link(&mut self) {
        self.awaited = None;
        self.link_query = None;
        self.link_unchecked.clear();
        self.hit_link_gone = false;
    }

    /// Checks the Sources in `keep` and unchecks all others (the Sources
    /// that go first, so they are not searched).
    fn check_only(&mut self, keep: &[SourceId]) {
        let ids: Vec<SourceId> = self.sources.iter().map(|s| s.source.id.clone()).collect();
        for id in ids.iter().filter(|id| !keep.contains(id)) {
            self.handle(SearchWindowEvent::SourceToggled {
                source: id.clone(),
                checked: false,
            });
        }
        for id in keep {
            self.handle(SearchWindowEvent::SourceToggled {
                source: id.clone(),
                checked: true,
            });
        }
    }

    /// Runs the Query now, without Enter: the History is for what people typed.
    fn search_now(&mut self) {
        self.start_local();
        self.start_server();
    }

    /// Waits for `key` to show; `settle_awaited_hit` takes it from there.
    fn await_hit(&mut self, key: HitKey, kind: AwaitedKind) {
        self.awaited = Some(AwaitedHit {
            key,
            kind,
            checked_revision: None,
        });
    }

    /// The Window state of the window as it is now.
    fn window_state_fragment(&self, hit_shown: bool) -> String {
        let all_checked = self.sources.iter().all(|s| s.checked);
        let sources = (!all_checked).then(|| self.checked_source_ids());
        // a restored Hit still on its way stays in the state
        let restored = self
            .awaited
            .as_ref()
            .filter(|a| matches!(a.kind, AwaitedKind::Restored { .. }));
        let hit = if hit_shown {
            self.focused_hit.clone()
        } else {
            restored.map(|a| a.key.clone())
        };
        // `viewer=1` only beside a Hit the Viewer can show, or a restored one
        // still on its way
        let viewer_open = self.window_viewer_open(hit_shown);
        WindowState {
            query: self.typed.clone(),
            sources,
            hit: hit.map(|k| crate::HitLink::new(k.source.as_str(), k.published_path)),
            view_settings: self.settings.clone(),
            viewer_open,
            category: None,
            sheet: self.sheet,
        }
        .to_fragment()
    }

    /// Whether the Window state has `viewer=1`: only beside a Hit the Viewer
    /// can show, or a restored one still on its way.
    fn window_viewer_open(&self, hit_shown: bool) -> bool {
        (self.viewer_open && self.focused_hit_viewable())
            || (!hit_shown
                && self
                    .awaited
                    .as_ref()
                    .is_some_and(|a| a.kind == AwaitedKind::Restored { viewer_open: true }))
    }

    /// See `ViewState::navigation_depth`.
    fn navigation_depth(&self, hit_shown: bool) -> u32 {
        u32::from(!self.is_start_panel())
            + u32::from(self.window_viewer_open(hit_shown))
            + u32::from(self.sheet.is_some())
    }

    /// Restores a Window state after `Opened`; see `WindowStateRestored`.
    fn restore_window_state(&mut self, fragment: &str) {
        let state = WindowState::from_fragment(fragment);
        // the settings first: the Source toggles below ask for the stored ones
        self.apply_view_settings(state.view_settings.clone());
        self.change_is_not_an_edit = true;
        self.restored_settings = Some(state.view_settings.clone());
        self.restore_sources_query_and_hit(&state);
    }

    /// Goes to the Window state of a Navigation history entry in a window
    /// that is already open; see `WindowStateNavigated`.
    fn navigate_window_state(&mut self, fragment: &str) {
        let state = WindowState::from_fragment(fragment);
        self.forget_hit_link();
        let visible = state
            .sources
            .as_deref()
            .map(|names| self.visible_sources(names))
            .unwrap_or_default();
        // the Sources the entry shows; none when it names only gone ones
        // (a restore's business: it says so)
        let wanted = match &state.sources {
            Some(_) if visible.is_empty() => None,
            Some(_) => Some(visible),
            None => Some(self.all_source_ids()),
        };
        let same_sources = wanted.is_some_and(|wanted| {
            let checked = self.checked_source_ids();
            wanted.len() == checked.len() && wanted.iter().all(|w| checked.contains(w))
        });
        if state.query == self.typed && same_sources {
            self.navigate_within_results(&state);
            return;
        }
        // the view settings stay as they are, and what the Source toggles
        // below ask to load must not change them
        self.change_is_not_an_edit = true;
        let load_before = self.pending_load.clone();
        self.viewer_open = false;
        if state.sources.is_none() {
            let all = self.all_source_ids();
            self.check_only(&all);
        }
        self.restore_sources_query_and_hit(&state);
        // a load this navigation starts (the event's end asks for it) must not
        // win over the layout shown; one that carries on keeps what it holds,
        // and the edits made meanwhile
        let carries_on = load_before.is_some() && self.current_scope() == load_before;
        if !carries_on && self.restored_settings.is_none() {
            self.restored_settings = Some(self.settings.clone());
        }
    }

    /// The Query and the checked Sources are those shown: only the focused
    /// Hit, the Viewer and the sheet change (the Hit is settled with the
    /// rest of the event, as a restored one is).
    fn navigate_within_results(&mut self, state: &WindowState) {
        self.match_sheet(state);
        self.viewer_open = false;
        self.focused_hit = None;
        self.selection = SelectedSet::default();
        self.range_anchor = None;
        self.await_restored_hit(state);
    }

    /// Opens or closes the phone sheet to the one the Window state names.
    fn match_sheet(&mut self, state: &WindowState) {
        let wanted = if self.platform.phone {
            state.sheet
        } else {
            None
        };
        if self.sheet != wanted {
            self.close_sheet();
            if let Some(sheet) = wanted {
                self.toggle_sheet(sheet);
            }
        }
    }

    /// Every Source's id, in order.
    fn all_source_ids(&self) -> Vec<SourceId> {
        self.sources.iter().map(|s| s.source.id.clone()).collect()
    }

    /// The checked Sources' ids, in order.
    fn checked_source_ids(&self) -> Vec<SourceId> {
        self.sources
            .iter()
            .filter(|s| s.checked)
            .map(|s| s.source.id.clone())
            .collect()
    }

    /// The Sources among `names` this window has, in the order named.
    fn visible_sources(&self, names: &[SourceId]) -> Vec<SourceId> {
        names
            .iter()
            .filter(|n| self.position_of(n).is_some())
            .cloned()
            .collect()
    }

    /// The Sources, the Query and the Hit of a Window state, as a reload
    /// restores them (no History entry); the view settings are the caller's.
    fn restore_sources_query_and_hit(&mut self, state: &WindowState) {
        let mut missing = Vec::new();
        if let Some(names) = &state.sources {
            let visible = self.visible_sources(names);
            if visible.is_empty() {
                missing = names.iter().map(|n| n.as_str().to_string()).collect();
            } else {
                self.check_only(&visible);
            }
        }
        // (not `QueryChanged`: a phone's keyboard stays down on a reload)
        self.replace_query(state.query.clone(), usize::MAX);
        if !missing.is_empty() {
            self.source_gone_names = missing;
            self.source_gone = Some(source_gone_message(self.source_gone_names.clone()));
        }
        self.match_sheet(state);
        if state.query.trim().is_empty() || self.query_error.is_some() {
            return;
        }
        self.search_now();
        // what a reload runs is not "used": the History pause stays unscheduled
        self.history_pause_scheduled = Some(self.generation);
        self.await_restored_hit(state);
    }

    /// Waits for the Hit a Window state names, if its Database is there.
    fn await_restored_hit(&mut self, state: &WindowState) {
        if let Some(hit) = &state.hit {
            let source = SourceId::new(hit.database());
            if self.position_of(&source).is_some() {
                let key = HitKey::new(source, hit.published_path());
                self.await_hit(
                    key,
                    AwaitedKind::Restored {
                        viewer_open: state.viewer_open,
                    },
                );
            }
        }
    }

    /// Opens on a Hit link: only its Database, its exact Query, searched at once.
    fn follow_hit_link(&mut self, link: crate::HitLink) {
        let database = SourceId::new(link.database());
        if self.position_of(&database).is_none() {
            self.hit_link_gone = true;
            return;
        }
        let was_checked: Vec<SourceId> = self
            .sources
            .iter()
            .filter(|s| s.checked && s.source.id != database)
            .map(|s| s.source.id.clone())
            .collect();
        self.check_only(std::slice::from_ref(&database));
        let query = link.exact_query();
        self.handle(SearchWindowEvent::QueryChanged(query.clone()));
        self.search_now();
        self.await_hit(
            HitKey::new(database, link.published_path()),
            AwaitedKind::Link,
        );
        self.link_query = Some(query);
        // after the toggles above: they end what a link was waiting for
        self.link_unchecked = was_checked;
    }

    /// Once the awaited Hit (see `AwaitedHit`: a followed link's or a restored
    /// Window state's) is shown it is selected, and a link's is previewed;
    /// once the search has settled without it, a link leads nowhere (said) and
    /// a restored Hit is dropped (quietly).
    fn settle_awaited_hit(&mut self) {
        let Some(awaited) = self.awaited.as_mut() else {
            return;
        };
        let (key, kind) = (awaited.key.clone(), awaited.kind);
        // the rows only change with the Hits: look again only then
        let shown = if awaited.checked_revision == Some(self.hits_revision) {
            false
        } else {
            awaited.checked_revision = Some(self.hits_revision);
            let order = self.row_order();
            self.row_position(&order, &key).is_some()
        };
        if shown {
            self.awaited = None;
            self.select(key, ClickModifier::Plain);
            self.selection_touched = true;
            match kind {
                AwaitedKind::Restored { viewer_open } => {
                    // a restored sheet keeps the focus `select` just took
                    if self.sheet.is_some() {
                        self.focus = Focus::Panel;
                    }
                    // the restored Preview state stands
                    if viewer_open {
                        self.viewer_open = self.focused_hit_viewable();
                    }
                }
                AwaitedKind::Link => {
                    if self.platform.phone {
                        if self.sheet != Some(Sheet::Preview) {
                            self.toggle_sheet(Sheet::Preview);
                        }
                    } else if !self.preview_shown() {
                        self.link_preview = true;
                    }
                }
            }
        } else if self.hits_generation == Some(self.generation)
            && !self.pending()
            && self.position_of(&key.source).is_some_and(|pos| {
                // only an answer that came back counts: a failed or refused
                // search says nothing about the Hit
                let state = &self.sources[pos];
                state.health == SourceHealth::Reachable
                    && state.rate_limited.is_none()
                    && !state.unauthorized
            })
        {
            self.awaited = None;
            // nothing is said about a Hit the Window state remembered
            if kind == AwaitedKind::Link {
                if self.platform.viewer.is_guest() {
                    // what the Guest cannot see may be seen after signing in
                    self.commands.push(SearchWindowCommand::SignInForHitLink {});
                } else {
                    self.hit_link_gone = true;
                }
            }
        }
    }

    /// Where the focused Hit is among the shown rows: `None` on the start
    /// panel, without a focused Hit, or when it is not shown. Also the row
    /// order the position is in.
    fn focused_position(&self) -> Option<(Arc<RowOrder>, usize)> {
        if self.is_start_panel() {
            return None;
        }
        let key = self.focused_hit.as_ref()?;
        let order = self.row_order();
        let at = self.row_position(&order, key)?;
        Some((order, at))
    }

    /// Whether the focused Hit is shown and is one the Viewer can show: a
    /// picture or a video, a file whose content the signed-in User or Guest
    /// may see.
    fn focused_hit_viewable(&self) -> bool {
        let Some((order, at)) = self.focused_position() else {
            return false;
        };
        let (pos, i) = order.rows[at];
        let state = &self.sources[pos as usize];
        let hit = &state.hits[i as usize];
        hit.kind() == crate::EntryKind::File
            && viewer_shows(hit.name())
            && self.content_allowed(&state.source, hit)
    }

    /// The Viewer closes when there is nothing left to view: the results gave
    /// way to the start panel, or the focused Hit is no longer shown.
    fn settle_viewer(&mut self) {
        if self.viewer_open && self.focused_position().is_none() {
            self.viewer_open = false;
        }
    }

    fn click(&mut self, hit: HitKey, modifier: ClickModifier) {
        if self.select(hit, modifier) {
            self.record_history();
        }
    }

    /// Applies a click's effect on selection and focus; `false` if the Hit is not shown.
    fn select(&mut self, hit: HitKey, modifier: ClickModifier) -> bool {
        let order = self.row_order();
        let Some(clicked) = self.row_position(&order, &hit) else {
            return false;
        };
        self.selection_touched = true;
        self.focus = Focus::Results;
        self.focused_hit = Some(hit.clone());
        match modifier {
            ClickModifier::Toggle => {
                self.toggle_selected(&hit);
                self.range_anchor = Some(hit);
            }
            ClickModifier::Range => {
                let anchor = self
                    .range_anchor
                    .as_ref()
                    .and_then(|a| self.row_position(&order, a));
                match anchor {
                    Some(anchor) => {
                        let (lo, hi) = (anchor.min(clicked), anchor.max(clicked));
                        self.selection = SelectedSet::new(
                            (lo..=hi).map(|at| self.row_key(&order, at)).collect(),
                            None,
                        );
                    }
                    None => {
                        self.selection = SelectedSet::only(hit.clone());
                        self.range_anchor = Some(hit);
                    }
                }
            }
            ClickModifier::Plain => {
                self.selection = SelectedSet::only(hit.clone());
                self.range_anchor = Some(hit);
            }
        }
        true
    }

    /// Keeps only the selected Hits that are still shown, and forgets the
    /// range anchor if its Hit is gone.
    fn prune_selection(&mut self) {
        if self.selection.is_empty() && self.range_anchor.is_none() {
            return;
        }
        let before = (
            self.selection.keys.len(),
            self.selection.all.as_ref().map(|a| a.lens.clone()),
        );
        let shown: Vec<bool> = self.sources.iter().map(|s| s.checked).collect();
        let keys: HashSet<HitKey> = std::mem::take(&mut self.selection.keys)
            .into_iter()
            .filter(|k| self.is_shown(k))
            .collect();
        self.selection.keys = keys;
        if let Some(all) = &mut self.selection.all {
            // a Source that is not shown any more takes its selected Hits with it
            for (n, shown) in all.lens.iter_mut().zip(&shown) {
                if !shown {
                    *n = 0;
                }
            }
        }
        if self
            .range_anchor
            .as_ref()
            .is_some_and(|a| !self.is_shown(a))
        {
            self.range_anchor = None;
        }
        let after = (
            self.selection.keys.len(),
            self.selection.all.as_ref().map(|a| a.lens.clone()),
        );
        if before != after {
            self.selection_gen += 1;
        }
        self.prune_carried();
    }

    /// Whether the Hit `key` names is in a checked Source (so it has a row).
    fn is_shown(&self, key: &HitKey) -> bool {
        self.find_hit(key)
            .is_some_and(|(pos, _)| self.sources[pos].checked)
    }

    /// Whether Hit `i` of the Source at `pos` is selected.
    fn is_selected_hit(&self, pos: usize, i: usize) -> bool {
        let sel = &self.selection;
        if sel.is_empty() {
            return false;
        }
        let covered = sel.covers(pos, i);
        let named = !sel.keys.is_empty() || sel.all.as_ref().is_some_and(|a| !a.except.is_empty());
        if !named {
            return covered || self.carried_has(pos, i);
        }
        let state = &self.sources[pos];
        let key = HitKey::new(state.source.id.clone(), state.hits[i].published_path());
        if covered {
            !sel.all.as_ref().is_some_and(|a| a.except.contains(&key))
        } else {
            sel.keys.contains(&key) || self.carried_has(pos, i)
        }
    }

    /// Whether the Hit `key` names is selected (a key that names no held Hit only if named).
    fn is_selected(&self, key: &HitKey) -> bool {
        match self.find_hit(key) {
            Some((pos, i)) => self.is_selected_hit(pos, i),
            None => {
                self.selection.keys.contains(key)
                    || self
                        .selection
                        .carried
                        .get(&key.source)
                        .is_some_and(|c| c.contains(&path_hash(&key.published_path)))
            }
        }
    }

    /// A Ctrl+click: selects the Hit if it is not selected, else leaves it out.
    fn toggle_selected(&mut self, key: &HitKey) {
        let found = self.find_hit(key);
        let selected = self.is_selected(key);
        let covered = found.is_some_and(|(pos, i)| self.selection.covers(pos, i));
        match (selected, covered) {
            (true, true) => {
                if let Some(all) = &mut self.selection.all {
                    all.except.insert(key.clone());
                }
            }
            (true, false) => {
                self.selection.keys.remove(key);
                if let Some(carried) = self.selection.carried.get_mut(&key.source) {
                    carried.remove(&path_hash(&key.published_path));
                }
            }
            (false, true) => {
                if let Some(all) = &mut self.selection.all {
                    all.except.remove(key);
                }
            }
            (false, false) => {
                self.selection.keys.insert(key.clone());
            }
        }
    }

    /// A selection event retries paths without a confirmed answer (still
    /// requested, missing or unreachable), so the User can fix the file and
    /// try again.
    fn forget_missing_paths(&mut self) {
        self.known.retain_exists();
    }

    /// Asks the host about the local paths of the selected Hits it has not answered yet (native
    /// only; the web cannot open local files), and forgets answers for paths no longer selected:
    /// the next walk of the selection does (`facts`), a slice at a time. The host may cache
    /// briefly; the model keeps answers only for the current search and selection.
    fn refresh_existence(&mut self, selection_event: bool) {
        if selection_event {
            self.forget_missing_paths();
        }
        if !self.platform.web {
            self.facts_check = true;
        }
    }

    /// Why file actions (and dragging out) cannot run on the selected `picks`, if they cannot:
    /// unmapped, missing, unreachable or not yet checked paths.
    fn file_reason_of(&self, picks: &[Pick]) -> Option<Message> {
        self.tally_of(picks).file_reason()
    }

    fn action_items(&self, picks: &[Pick]) -> Vec<ActionItem> {
        self.actions_of(&self.tally_of(picks))
    }

    /// Shift+right-click on the selection: the OS menu now when every path is
    /// known to exist; later (`pending_shell_menu`) while they are being
    /// checked; otherwise our own menu, which says why it cannot.
    fn show_shell_menu_or_ours(&mut self) {
        let picks = self.selected_picks(&self.row_order());
        let item = self
            .action_items(&picks)
            .into_iter()
            .find(|i| i.action == Action::ExplorerMenu);
        let Some(item) = item else {
            self.context_menu_open = true;
            return;
        };
        let checking = item
            .disabled_reason
            .as_ref()
            .is_some_and(|r| r.id == "action-checking-path");
        if item.enabled {
            self.context_menu_open = false;
            let targets = self.selected_targets(&picks).map(|(t, _)| t).collect();
            self.commands.push(SearchWindowCommand::ShellMenu {
                targets,
                extended: true,
            });
        } else if checking {
            self.context_menu_open = false;
            self.pending_shell_menu = true;
        } else {
            self.context_menu_open = true;
        }
    }

    /// Whether `action` is in the Action bar and enabled.
    fn action_enabled(&self, picks: &[Pick], action: Action) -> bool {
        self.action_items(picks)
            .iter()
            .any(|i| i.action == action && i.enabled)
    }

    /// Dragging out needs the host's drag capability and the same paths as
    /// the file actions (mapped, existing); not the clipboard capability.
    fn drag_out(&mut self) {
        if self.platform.web || !self.platform.can_drag_out {
            return;
        }
        let picks = self.selected_picks(&self.row_order());
        if picks.is_empty() || self.file_reason_of(&picks).is_some() {
            return;
        }
        let targets = self.selected_targets(&picks).map(|(t, _)| t).collect();
        self.commands.push(SearchWindowCommand::DragOut { targets });
    }

    fn invoke(&mut self, action: Action) {
        let picks = self.selected_picks(&self.row_order());
        if !self.action_enabled(&picks, action) {
            return;
        }
        let targets: Vec<ActionTarget> = self.selected_targets(&picks).map(|(t, _)| t).collect();
        if matches!(action, Action::Open | Action::OpenFolder | Action::OpenWith) {
            self.record_history();
        }
        self.commands.push(match action {
            Action::Open => SearchWindowCommand::Open { targets },
            Action::OpenFolder => SearchWindowCommand::OpenFolder { targets },
            Action::OpenWith => SearchWindowCommand::OpenWith { targets },
            Action::CopyAsFile => SearchWindowCommand::CopyAsFile { targets },
            Action::ExplorerMenu => SearchWindowCommand::ShellMenu {
                targets,
                extended: false,
            },
            Action::Download => SearchWindowCommand::Download { targets },
            Action::CopyLink if self.platform.web => SearchWindowCommand::CopyLink { targets },
            Action::CopyLink => SearchWindowCommand::CopyHitLinks {
                links: picks
                    .iter()
                    .map(|&p| {
                        let (state, hit) = self.pick(p);
                        ServerHitLink {
                            server: state.source.server.clone().expect("a Server Hit"),
                            link: crate::HitLink::new(
                                state.source.display_name.clone(),
                                hit.published_path(),
                            ),
                        }
                    })
                    .collect(),
            },
            Action::OpenWebLink => SearchWindowCommand::OpenUrl {
                url: self.web_links_of(&picks).remove(0),
            },
            Action::CopyWebLink => SearchWindowCommand::CopyToClipboard {
                text: self.web_links_of(&picks).join("\n"),
            },
            Action::OpenWebFolderLink => SearchWindowCommand::OpenUrl {
                url: self.web_folder_links_of(&picks).remove(0),
            },
            Action::CopyWebFolderLink => SearchWindowCommand::CopyToClipboard {
                text: self.web_folder_links_of(&picks).join("\n"),
            },
            Action::AddWebLink => SearchWindowCommand::AddWebLink {
                server: targets[0].server.clone().expect("a Server folder"),
                published_path: targets[0].published_path.clone(),
            },
            Action::CopyPath => SearchWindowCommand::CopyToClipboard {
                text: targets
                    .iter()
                    .map(|t| t.path.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            },
        });
    }

    /// The row at `at` among all the rows, as `view().rows[at]` has it: for a host that
    /// holds only the rows of [`SearchWindow::view_window`] and is asked for another.
    pub fn row_at(&self, at: usize) -> Option<Row> {
        let order = self.row_order();
        let &(pos, i) = order.rows.get(at)?;
        Some(self.row_data(pos as usize, i as usize).row)
    }

    /// What the window has done for its rows so far.
    pub fn work(&self) -> Work {
        use std::sync::atomic::Ordering::Relaxed;
        Work {
            rows_built: self.work.rows_built.load(Relaxed),
            orders_sorted: self.work.orders_sorted.load(Relaxed),
            orders_merged: self.work.orders_merged.load(Relaxed),
            hits_ordered: self.work.hits_ordered.load(Relaxed),
            hits_scanned: self.work.hits_scanned.load(Relaxed),
            picks_walked: self.work.picks_walked.load(Relaxed),
        }
    }

    /// The language in use.
    pub fn language(&self) -> Language {
        self.platform.language
    }

    /// What the selection comes to: the status bar's count and size, and the Actions, as last
    /// made (`facts`): a million selected Hits cost nothing per scroll or batch.
    fn selection_facts(&self) -> (Selection, Vec<ActionItem>) {
        (self.facts.selection.clone(), self.facts.actions.clone())
    }

    /// The current view state, with every row.
    pub fn view(&self) -> ViewState {
        self.view_rows(None)
    }

    /// The current view state with only the rows around the scroll position
    /// (the visible ones and [`VIEW_WINDOW_MARGIN`] screens' worth plus
    /// [`VIEW_WINDOW_MIN_MARGIN`] rows on either side): for a host that has
    /// to copy the view, such as the web page. `rows_start` and `row_count`
    /// say where they are.
    pub fn view_window(&self) -> ViewState {
        self.view_rows(Some(
            self.visible_rows * VIEW_WINDOW_MARGIN + VIEW_WINDOW_MIN_MARGIN,
        ))
    }

    /// The view state with the rows within `margin` of the visible ones, or all of them.
    fn view_rows(&self, margin: Option<usize>) -> ViewState {
        let start = self.is_start_panel();
        let order = self.row_order();
        let rows_len = order.rows.len();
        let (selection, actions) = self.selection_facts();
        let scroll_top = self.scroll_top.min(rows_len.saturating_sub(1));
        let window = match margin {
            None => 0..rows_len,
            Some(margin) => {
                scroll_top.saturating_sub(margin)
                    ..(scroll_top + self.visible_rows + margin).min(rows_len)
            }
        };
        let rows_start = window.start;
        let rows: Vec<Row> = order.rows[window]
            .iter()
            .map(|&(pos, i)| self.row_data(pos as usize, i as usize).row)
            .collect();
        let checked = || self.sources.iter().filter(|s| s.checked);
        let capped = checked().any(|s| s.capped);
        // The largest cap among capped Sources: the local limit, or the Server's total.
        let cap = checked()
            .filter(|s| s.capped)
            .map(|s| match s.held_path {
                SearchPath::Local => LOCAL_HIT_LIMIT as u64,
                SearchPath::Server => s.total,
            })
            .max();
        // Local Sources count their Hits; Servers report their own total.
        let count: u64 = checked()
            .map(|s| match s.held_path {
                SearchPath::Local => s.hits.len() as u64,
                SearchPath::Server => s.total,
            })
            .sum();
        let incomplete = checked().any(|s| s.incomplete);
        let status = (!start && self.hits_generation == Some(self.generation) && !self.pending())
            .then(|| Message {
                id: if capped {
                    "status-hit-count-capped"
                } else if incomplete {
                    "status-hit-count-incomplete"
                } else {
                    "status-hit-count"
                },
                args: vec![match cap {
                    Some(cap) => ("cap", MessageArg::Number(cap)),
                    None => ("count", MessageArg::Number(count)),
                }],
            });
        let preview_target = self
            .preview_shown()
            .then(|| {
                let focused = self.focused_hit.as_ref()?;
                let (pos, i) = order.rows[self.row_position(&order, focused)?];
                Some(self.row_data(pos as usize, i as usize).row)
            })
            .flatten();
        // Hits not yet ordered are not shown yet, but they are there
        let rows_empty = checked().all(|s| s.hits.is_empty());
        let focused_row = self
            .focused_hit
            .as_ref()
            .and_then(|k| self.row_position(&order, k));
        let streaming = (self.hits_generation == Some(self.generation))
            .then(|| {
                let streams: Vec<&SourceState> = checked().filter(|s| s.streaming).collect();
                (!streams.is_empty()).then(|| {
                    let received = streams.iter().map(|s| s.hits.len() as u64).sum();
                    Streaming {
                        progress: Message {
                            id: "status-streaming",
                            args: vec![("count", MessageArg::Number(received))],
                        },
                    }
                })
            })
            .flatten();
        let searching = !start && self.searching();
        ViewState {
            searching,
            streaming,
            scroll_top,
            searches_begun: self.searches_begun,
            new_above: self.new_above,
            selection_status: (selection.count > 0).then(|| Message {
                id: "status-selection",
                args: vec![
                    ("count", MessageArg::Number(selection.count)),
                    ("size", MessageArg::Number(selection.total_size)),
                ],
            }),
            selection,
            context_menu: actions.clone(),
            actions: actions
                .into_iter()
                .filter(|i| !matches!(i.action, Action::ExplorerMenu | Action::AddWebLink))
                .collect(),
            query: self.typed.clone(),
            mode: if start {
                Mode::StartPanel
            } else {
                Mode::Results
            },
            sort: self.settings.sort,
            columns: self.shown_columns(),
            show_source_column: checked().count() > 1,
            rows,
            rows_start,
            row_count: rows_len,
            notice: self.notice(start, rows_empty, status.is_some()),
            complete: status.is_some() && !capped && !incomplete,
            elapsed_ms: if status.is_some() {
                checked()
                    .filter_map(|s| s.elapsed.filter(|(g, _)| *g == self.generation))
                    .map(|(_, ms)| ms)
                    .max()
            } else {
                None
            },
            query_error: self.query_error.clone(),
            cursor: self.cursor,
            chips: self.shown_chips(),
            filter_menu: Chip::ALL
                .into_iter()
                .filter(|c| !self.chip_is_shown(*c))
                .collect(),
            chip_notice: self.chip_notice.clone(),
            status,
            warning: self.warning(),
            rate_limited: self.rate_limited(),
            sign_in_again: self.sign_in_again(),
            source_gone: self.source_gone.clone(),
            sidebar: self.sidebar(),
            suggestions: self.suggestions(),
            history: self.history_open.then(|| self.history.clone()),
            history_highlight: self.history_highlight(),
            history_requestable: self.history_requestable(),
            hit_link_gone: self.hit_link_gone,
            viewer_open: self.viewer_open,
            window_state: self.window_state_fragment(focused_row.is_some()),
            navigation_depth: self.navigation_depth(focused_row.is_some()),
            context_menu_open: self.context_menu_open,
            focus: self.focus,
            focused_hit: focused_row.and(self.focused_hit.clone()),
            focused_row,
            view_mode: self.shown_view_mode(),
            preview_open: self.preview_shown(),
            preview_width: self.settings.preview_width,
            preview_lock: preview_target.as_ref().and_then(|r| self.preview_lock(r)),
            preview_target,
            thumbnail_size: (self.settings.view == ViewMode::Thumbnails)
                .then_some(self.settings.thumbnail_size),
            saved_search_notice: self.saved_search_notice.clone(),
            active_saved_search: self.in_use.as_ref().map(|u| u.key.clone()),
            save_targets: self.save_targets(),
            can_save: self.can_save(),
            start_panel: self.start_panel(),
            header: self.header(),
            search_locally_storage: self.search_locally_storage.clone(),
            phone: self.platform.phone,
            sheet: self.sheet,
            view_modes: self.view_modes(),
        }
    }

    /// Cancels every running stream, keeping the Hits received so far.
    fn cancel_streams(&mut self) {
        for pos in 0..self.sources.len() {
            if !self.sources[pos].streaming {
                continue;
            }
            self.cancel_in_flight(pos);
            self.end_stream_incomplete(pos);
        }
    }

    /// See the free [`command_modifier`], for this window's platform.
    fn command_modifier(&self, modifiers: Modifiers) -> bool {
        command_modifier(modifiers, self.platform.macos)
    }

    /// Whether the viewer may see the content of `hit` (see `Row::content_allowed`).
    fn content_allowed(&self, source: &Source, hit: &Hit) -> bool {
        if source.kind == SourceKind::Local {
            return true;
        }
        let held = !self.platform.web || self.platform.content_permission;
        held && (self.content_refused.is_empty()
            || !self
                .content_refused
                .contains(&HitKey::new(source.id.clone(), hit.published_path())))
    }

    /// Why the Preview of `row` is locked, when it is.
    fn preview_lock(&self, row: &Row) -> Option<PreviewLock> {
        // a folder's summary is the Hit's own figures, not content
        if row.content_allowed || row.hit.kind() == crate::EntryKind::Dir {
            return None;
        }
        let guest = self.platform.viewer.is_guest()
            || self
                .sources
                .iter()
                .any(|s| s.source.id == row.source && s.source.guest);
        Some(PreviewLock {
            reason: Message::plain(if guest {
                "preview-locked-guest"
            } else {
                "preview-locked-user"
            }),
            sign_in: guest,
        })
    }

    /// Whether the Preview shows: the sheet on a phone, the stored setting
    /// of the Database elsewhere.
    fn preview_shown(&self) -> bool {
        if self.platform.phone {
            self.sheet == Some(Sheet::Preview)
        } else {
            (self.settings.preview_open && !self.preview_start_closed) || self.link_preview
        }
    }

    /// Opens `sheet` (or closes it, when it is the open one). The open sheet
    /// has the focus (not the Query: that would raise a phone's keyboard);
    /// where the focus was is given back on close.
    fn toggle_sheet(&mut self, sheet: Sheet) {
        if self.sheet == Some(sheet) {
            self.close_sheet();
            return;
        }
        if self.sheet.is_none() {
            self.sheet_opener = Some(self.focus);
        }
        self.sheet = Some(sheet);
        self.context_menu_open = false;
        self.focus = Focus::Panel;
    }

    /// Closes the open sheet and gives the focus back, never leaving it in the
    /// panel that just went away.
    fn close_sheet(&mut self) {
        if self.sheet.take().is_none() {
            return;
        }
        let back = self.sheet_opener.take().unwrap_or(Focus::Query);
        // never into the Query on a phone: that raises the soft keyboard
        self.focus = if self.platform.phone && back != Focus::Results {
            Focus::Results
        } else {
            back
        };
        self.leave_panel();
    }

    /// Where the focus rests when nothing else has it: the Query, except on a
    /// phone, where the Query has it only when asked (the keyboard).
    fn rest_focus(&self) -> Focus {
        if self.platform.phone {
            Focus::Results
        } else {
            Focus::Query
        }
    }

    /// The panel went away (collapsed, closed): the focus goes to its rest.
    fn leave_panel(&mut self) {
        if self.focus == Focus::Panel {
            self.focus = self.rest_focus();
        }
    }

    /// The view modes on offer.
    fn view_modes(&self) -> Vec<ViewMode> {
        if self.platform.phone {
            vec![ViewMode::List, ViewMode::Thumbnails]
        } else {
            vec![ViewMode::Details, ViewMode::List, ViewMode::Thumbnails]
        }
    }

    /// The view mode the window shows: a phone has no Details table.
    fn shown_view_mode(&self) -> ViewMode {
        match self.settings.view {
            ViewMode::Details if self.platform.phone => ViewMode::List,
            view => view,
        }
    }

    /// Carries out a key press. `in_field` is false when the host's text field
    /// did not hold the keyboard: the Query then gets the typed characters itself.
    fn press_key(&mut self, key: Key, modifiers: Modifiers, in_field: bool) {
        let Some(action) = self.key_action(key, modifiers, in_field) else {
            return;
        };
        match action {
            KeyAction::Cancel => {
                if self.context_menu_open {
                    self.context_menu_open = false;
                } else if self.sheet.is_some() {
                    self.close_sheet();
                } else if self.history_open {
                    self.history_open = false;
                } else if self.sources.iter().any(|s| s.streaming) {
                    self.cancel_streams();
                } else if self.focus == Focus::Query && !self.typed.is_empty() {
                    // nothing else to dismiss: Escape in the field starts the Query over
                    self.handle(SearchWindowEvent::QueryChanged(String::new()));
                } else {
                    self.focus = self.rest_focus();
                }
            }
            KeyAction::QueryDown => {
                if self.history_open {
                    return; // with a modifier held the dropdown still keeps the key
                }
                if self.typed.trim().is_empty() {
                    self.handle(SearchWindowEvent::HistoryRequested);
                } else if !self.is_start_panel() && !self.row_order().rows.is_empty() {
                    self.focus = Focus::Results;
                    self.move_focus_hit(0, false);
                }
            }
            KeyAction::MoveFocus { step, extend } => self.move_focus_hit(step, extend),
            KeyAction::MoveFocusRow { down, extend } => self.move_focus_row(down, extend),
            KeyAction::SubmitQuery => self.handle(SearchWindowEvent::EnterPressed),
            KeyAction::Invoke(action) => self.invoke(action),
            KeyAction::TogglePreview => self.handle(SearchWindowEvent::PreviewToggled),
            KeyAction::ContextMenu { plain_f10 } => {
                if !plain_f10 && let Some(hit) = self.focused_hit.clone() {
                    self.handle(SearchWindowEvent::ContextMenuRequested { hit });
                }
            }
            KeyAction::Shortcut(c) => self.shortcut(c),
            KeyAction::Type(c) => self.type_char(c),
            KeyAction::HistoryDown => {
                let last = self.history.len().saturating_sub(1);
                self.history_highlight =
                    Some(self.history_highlight().map_or(0, |i| (i + 1).min(last)));
            }
            KeyAction::HistoryUp => {
                self.history_highlight = self.history_highlight().map(|i| i.saturating_sub(1));
            }
            KeyAction::ChooseHistory(entry) => {
                self.handle(SearchWindowEvent::HistoryItemChosen(entry))
            }
            KeyAction::AcceptSuggestion(text) => {
                self.handle(SearchWindowEvent::SuggestionAccepted(text))
            }
        }
    }

    /// What a key press does now, or `None` when the model leaves it alone
    /// (text editing in the Query field: Ctrl+V, Ctrl+A, arrows, typing). The
    /// one place that decides it: `press_key` carries the action out and
    /// `claims_key` reports whether there is one. `in_field` is false when the
    /// host's text field did not get the key (`KeyPressedOutsideQueryField`):
    /// a character then goes to the Query even while the Query has focus.
    fn key_action(&self, key: Key, modifiers: Modifiers, in_field: bool) -> Option<KeyAction> {
        let command = self.command_modifier(modifiers);
        let results = self.focus == Focus::Results;
        let query = self.focus == Focus::Query;
        if self.history_open && !self.history.is_empty() && modifiers == Modifiers::default() {
            match key {
                Key::Down => return Some(KeyAction::HistoryDown),
                Key::Up => return Some(KeyAction::HistoryUp),
                Key::Enter => {
                    if let Some(entry) = self.history_highlight().and_then(|i| self.history.get(i))
                    {
                        return Some(KeyAction::ChooseHistory(entry.clone()));
                    }
                }
                _ => {}
            }
        }
        match key {
            // Tab completes the first suggestion; without one it moves focus.
            Key::Tab if query && modifiers == Modifiers::default() => self
                .suggestions()
                .into_iter()
                .next()
                .map(KeyAction::AcceptSuggestion),
            Key::Escape => Some(KeyAction::Cancel),
            Key::Down if query && !modifiers.shift => Some(KeyAction::QueryDown),
            // In the grid the arrows go as the tiles are laid out; elsewhere Left and Right are
            // left alone (in the Query field they move the caret).
            Key::Down | Key::Up if results && self.settings.view == ViewMode::Thumbnails => {
                Some(KeyAction::MoveFocusRow {
                    down: key == Key::Down,
                    extend: modifiers.shift,
                })
            }
            Key::Left | Key::Right if results && self.settings.view == ViewMode::Thumbnails => {
                Some(KeyAction::MoveFocus {
                    step: if key == Key::Right { 1 } else { -1 },
                    extend: modifiers.shift,
                })
            }
            Key::Down | Key::Up if results => Some(KeyAction::MoveFocus {
                step: if key == Key::Down { 1 } else { -1 },
                extend: modifiers.shift,
            }),
            // a page is the rows in view; Home and End go to the first and last Hit. Only with the
            // results focused: in the Query field they move the caret.
            Key::PageUp | Key::PageDown | Key::Home | Key::End
                if results && !command && !modifiers.alt =>
            {
                let page = self.visible_rows.max(1).min(isize::MAX as usize) as isize;
                Some(KeyAction::MoveFocus {
                    step: match key {
                        Key::PageUp => -page,
                        Key::PageDown => page,
                        Key::Home => isize::MIN,
                        _ => isize::MAX,
                    },
                    extend: modifiers.shift,
                })
            }
            Key::Enter if query && !command => Some(KeyAction::SubmitQuery),
            Key::Enter if results && command => Some(KeyAction::Invoke(Action::OpenFolder)),
            Key::Enter if results => Some(KeyAction::Invoke(Action::Open)),
            Key::Space if results && !command => Some(KeyAction::TogglePreview),
            Key::Menu | Key::F10 if results => Some(KeyAction::ContextMenu {
                plain_f10: key == Key::F10 && !modifiers.shift,
            }),
            Key::Char(c) if command => {
                let c = c.to_ascii_lowercase();
                match c {
                    // the focus would leave the open sheet, behind the page's inert backdrop
                    'l' if self.sheet.is_some() => None,
                    'l' | 'b' | 's' | '1' | '2' | '3' | ',' => Some(KeyAction::Shortcut(c)),
                    'h' if query => Some(KeyAction::Shortcut(c)),
                    // In the Query field these belong to the text field.
                    'c' | 'a' if results => Some(KeyAction::Shortcut(c)),
                    // Open in browser / Copy web link: only while the selection has one,
                    // so the browser's own Ctrl+O and Ctrl+K stay otherwise.
                    'o' if results
                        && !modifiers.shift
                        && self.web_link_key_ready(Action::OpenWebLink) =>
                    {
                        Some(KeyAction::Invoke(Action::OpenWebLink))
                    }
                    'k' if results
                        && !modifiers.shift
                        && self.web_link_key_ready(Action::CopyWebLink) =>
                    {
                        Some(KeyAction::Invoke(Action::CopyWebLink))
                    }
                    // The same keys with Shift: the Web folder link.
                    'o' if results
                        && modifiers.shift
                        && self.web_link_key_ready(Action::OpenWebFolderLink) =>
                    {
                        Some(KeyAction::Invoke(Action::OpenWebFolderLink))
                    }
                    'k' if results
                        && modifiers.shift
                        && self.web_link_key_ready(Action::CopyWebFolderLink) =>
                    {
                        Some(KeyAction::Invoke(Action::CopyWebFolderLink))
                    }
                    _ => None,
                }
            }
            Key::Char(c)
                if (!query || !in_field)
                    && self.sheet.is_none()
                    && !modifiers.meta
                    // neither Ctrl nor Alt, or both (AltGr); a lone one is a shortcut or
                    // a menu mnemonic, left to the host
                    && modifiers.ctrl == modifiers.alt =>
            {
                Some(KeyAction::Type(c))
            }
            _ => None,
        }
    }

    /// Whether the model acts on a key press now: the keys a host must stop
    /// from also doing their own thing (a browser's Ctrl+L, the character the
    /// model moves to the Query). Everything else is left to the text field.
    pub fn claims_key(&self, key: Key, modifiers: Modifiers) -> bool {
        self.key_action(key, modifiers, true).is_some()
    }

    /// Appends `c` to the Query (the User typed it) and focuses the Query.
    fn type_char(&mut self, c: char) {
        let mut text = self.typed.clone();
        text.push(c);
        let end = text.chars().count();
        self.replace_query(text, end);
        self.focus = Focus::Query;
    }

    /// The highlighted History entry while the dropdown is open, kept inside
    /// the entries History has now.
    fn history_highlight(&self) -> Option<usize> {
        if !self.history_open || self.history.is_empty() {
            return None;
        }
        self.history_highlight
            .map(|i| i.min(self.history.len() - 1))
    }

    /// `claims_key` for a key that reached the window while the host's text field
    /// did not hold the keyboard (`KeyPressedOutsideQueryField`).
    pub fn claims_key_outside_query_field(&self, key: Key, modifiers: Modifiers) -> bool {
        self.key_action(key, modifiers, false).is_some()
    }

    /// Whether `action` is enabled, as the selection's facts say (none while they are made).
    fn web_link_key_ready(&self, action: Action) -> bool {
        self.made_facts()
            .is_some_and(|f| f.actions.iter().any(|i| i.action == action && i.enabled))
    }

    /// A Ctrl+letter/digit shortcut (Cmd on macOS).
    ///
    /// `key_action` has already decided which letters are shortcuts in which
    /// focus (`c` and `a` belong to the text field in the Query field).
    fn shortcut(&mut self, c: char) {
        match c {
            'l' => self.focus = Focus::Query,
            'b' => self.handle(SearchWindowEvent::SidebarToggled),
            'h' => self.handle(SearchWindowEvent::HistoryRequested),
            ',' => self.handle(SearchWindowEvent::MenuAction(MenuAction::Settings)),
            's' => self.save_search(None, SavedSearchStore::Local),
            '1' => self.handle(SearchWindowEvent::ViewSwitched(ViewMode::Details)),
            '2' => self.handle(SearchWindowEvent::ViewSwitched(ViewMode::List)),
            '3' => self.handle(SearchWindowEvent::ViewSwitched(ViewMode::Thumbnails)),
            'c' => self.invoke(Action::CopyPath),
            'a' => self.handle(SearchWindowEvent::SelectAll),
            _ => {}
        }
    }

    /// Moves the focused Hit by `step` rows (0 picks the first when there is
    /// none) and selects it, or extends the selection from the range anchor.
    fn move_focus_hit(&mut self, step: isize, extend: bool) {
        self.move_focus_to(extend, |current, len| match current {
            Some(i) => i.saturating_add_signed(step).min(len - 1),
            None if step == isize::MAX => len - 1,
            None => 0,
        });
    }

    /// Moves the focus to the tile above or below in the Thumbnails grid. In the top row Up
    /// stays; Down onto a shorter last row goes to its last tile, and in the last row stays.
    fn move_focus_row(&mut self, down: bool, extend: bool) {
        let per_row = self.grid_columns;
        self.move_focus_to(extend, |current, len| match current {
            None => 0,
            Some(i) if !down => i.checked_sub(per_row).unwrap_or(i),
            Some(i) if i / per_row < (len - 1) / per_row => (i + per_row).min(len - 1),
            Some(i) => i,
        });
    }

    /// Moves the focus to the row `target` picks from the focused row's position (if any) and
    /// the number of rows; with `extend` the selection reaches it.
    fn move_focus_to(&mut self, extend: bool, target: impl FnOnce(Option<usize>, usize) -> usize) {
        let order = self.row_order();
        if order.rows.is_empty() {
            return;
        }
        let current = self
            .focused_hit
            .as_ref()
            .and_then(|k| self.row_position(&order, k));
        let target = target(current, order.rows.len());
        let key = self.row_key(&order, target);
        let modifier = if extend {
            ClickModifier::Range
        } else {
            ClickModifier::Plain
        };
        self.select(key, modifier);
    }

    /// The partial modifier being typed: its start (in characters) and text.
    /// A word ends at the cursor, which must also end it in the text.
    fn completion(&self) -> Option<(usize, String)> {
        let chars: Vec<char> = self.typed.chars().collect();
        let cursor = self.cursor.min(chars.len());
        if chars
            .get(cursor)
            .is_some_and(|c| !c.is_whitespace() && *c != ')')
        {
            return None;
        }
        let (mut start, mut in_quote) = (0, false);
        for (i, c) in chars[..cursor].iter().enumerate() {
            match c {
                '"' => in_quote = !in_quote,
                c if !in_quote && (c.is_whitespace() || *c == '(') => start = i + 1,
                _ => {}
            }
        }
        if in_quote {
            return None;
        }
        if chars.get(start) == Some(&'-') {
            start += 1;
        }
        (start < cursor).then(|| (start, chars[start..cursor].iter().collect()))
    }

    /// What is offered: nothing while Autocomplete is closed by the Query losing the focus.
    fn suggestions(&self) -> Vec<String> {
        if self.suggestions_dismissed {
            return Vec::new();
        }
        self.completions()
    }

    /// What the partial modifier at the cursor can become, offered or not (a tap on a suggestion
    /// may come after the field lost the focus).
    fn completions(&self) -> Vec<String> {
        let Some((_, word)) = self.completion() else {
            return Vec::new();
        };
        if word.contains(':') {
            return Vec::new();
        }
        let word = word.to_ascii_lowercase();
        ModifierName::all()
            .map(|m| format!("{}:", m.as_str()))
            .filter(|name| name.starts_with(&word))
            .collect()
    }

    /// Replaces the Query text and puts the cursor at `cursor` (characters).
    ///
    /// Not the User typing: on a phone the focus stays where it is (the Query
    /// would raise the keyboard).
    fn replace_query(&mut self, text: String, cursor: usize) {
        let focus = self.focus;
        self.handle(SearchWindowEvent::QueryChanged(text));
        if self.platform.phone {
            self.focus = focus;
        }
        self.cursor = cursor;
        self.clamp_cursor();
    }

    /// A result arrived for the current search. With Hits, starts the History
    /// pause (once per search): the Query counts as used only if it stands.
    fn note_hits(&mut self, has_hits: bool) {
        if has_hits && self.history_pause_scheduled != Some(self.generation) {
            self.history_pause_scheduled = Some(self.generation);
            self.commands
                .push(SearchWindowCommand::ScheduleHistoryPause {
                    generation: self.generation,
                    delay_ms: HISTORY_PAUSE_MS,
                });
        }
    }

    /// Adds the current Query to History, once per search and only if used.
    fn record_history(&mut self) {
        let query = self.query.trim().to_string();
        if query.is_empty() || self.history_recorded == Some(self.generation) {
            return;
        }
        self.history_recorded = Some(self.generation);
        if self.history.first() == Some(&query) {
            return;
        }
        self.history.retain(|q| *q != query);
        self.history.insert(0, query.clone());
        self.history.truncate(self.history_limit);
        self.commands
            .push(SearchWindowCommand::AppendHistory { query });
        self.commands.push(SearchWindowCommand::StoreHistory {
            entries: self.history.clone(),
        });
    }

    fn chip_state(&self, chip: Chip) -> ChipState {
        chips::project(&self.parsed, chip)
    }

    fn chip_is_shown(&self, chip: Chip) -> bool {
        chip.is_always_shown()
            || self.added_chips.contains(&chip)
            || self.chip_state(chip) != ChipState::Unset
    }

    fn shown_chips(&self) -> Vec<ChipView> {
        Chip::ALL
            .into_iter()
            .filter(|c| self.chip_is_shown(*c))
            .map(|chip| ChipView {
                chip,
                state: self.chip_state(chip),
            })
            .collect()
    }

    fn clamp_cursor(&mut self) {
        self.cursor = self.cursor.min(self.typed.chars().count());
    }

    /// Runs a chip edit on the last good Query and sends the result as if
    /// typed. Refused while the text is malformed (the chips show the last
    /// good Query, not the text), for "custom" chips and when the edit would
    /// make the Query malformed. Returns whether the edit was applied or
    /// there was nothing to change.
    fn edit_chip(
        &mut self,
        chip: Chip,
        value: &str,
        edit: impl FnOnce(&str, &Query, usize) -> chips::Outcome,
    ) -> bool {
        if self.query_error.is_some() {
            return false;
        }
        let notice = |id, value: Option<&str>| Message {
            id,
            args: [("chip", chip.as_str())]
                .into_iter()
                .chain(value.map(|v| ("value", v)))
                .map(|(k, v)| (k, MessageArg::Text(v.to_string())))
                .collect(),
        };
        match edit(&self.query, &self.parsed, self.cursor) {
            chips::Outcome::Applied { text, cursor } => {
                self.replace_query(text, cursor);
                true
            }
            chips::Outcome::Unchanged => true,
            chips::Outcome::Custom => {
                self.chip_notice = Some(notice("chip-custom-edit-in-query", None));
                false
            }
            chips::Outcome::Invalid => {
                self.chip_notice = Some(notice("chip-invalid-value", Some(value)));
                false
            }
        }
    }

    fn shown_columns(&self) -> Vec<Column> {
        DEFAULT_COLUMNS
            .into_iter()
            .chain(self.settings.optional_columns.iter().copied())
            .collect()
    }

    /// Changes the order. A capped result holds only the Hits the search
    /// returned in the old order, and a search still running would answer in
    /// it, so both are searched again in the new one, starting at once like
    /// Enter; a complete result is just re-sorted when the view is built.
    /// The exception is a stream (ADR-0005): its Hits come unsorted, so a
    /// running or capped stream is only re-sorted here, never searched again.
    /// While one is held, the search keeps its generation and only the Sources
    /// that need it are searched again.
    fn set_sort(&mut self, sort: Order) {
        if sort == self.settings.sort {
            return;
        }
        self.settings.sort = sort;
        self.scroll_top = 0;
        self.searches_begun += 1;
        self.new_above = 0;
        if self.is_start_panel() || !self.sources.iter().any(|s| s.needs_search_on_resort()) {
            return;
        }
        let keeps_stream = self
            .sources
            .iter()
            .any(|s| s.checked && (s.streaming || s.streamed));
        if !keeps_stream {
            self.generation += 1;
            self.content_refused.clear();
            self.server_pause_scheduled = false;
            for pos in 0..self.sources.len() {
                self.cancel_in_flight(pos);
                self.sources[pos].local_in_flight = false;
            }
            // Previous rows stay until the new search answers.
            self.local_started = false;
            self.server_started = false;
            self.start_local();
            self.start_server();
            return;
        }
        for pos in 0..self.sources.len() {
            if !self.sources[pos].needs_search_on_resort() {
                continue;
            }
            self.cancel_in_flight(pos);
            self.sources[pos].local_in_flight = false;
            match self.sources[pos].search_path() {
                SearchPath::Local => self.run_local(pos),
                SearchPath::Server => self.run_server(pos),
            }
        }
    }

    /// The message that replaces the list, if any.
    fn notice(&self, start: bool, no_rows: bool, answered: bool) -> Option<Message> {
        if start {
            return None;
        }
        if self.sources.is_empty() {
            return Some(Message::plain("notice-no-databases"));
        }
        let names: Vec<&SourceState> = self.sources.iter().filter(|s| s.checked).collect();
        if names.is_empty() {
            return Some(Message::plain("notice-no-source-selected"));
        }
        // a refused Source has no answer to report on
        let names: Vec<&SourceState> = names
            .into_iter()
            .filter(|s| s.rate_limited.is_none() && !s.unauthorized)
            .collect();
        if names.is_empty() {
            return None;
        }
        // Sources that failed to answer are left out; one served from its
        // Synced index did answer.
        let answered_names: Vec<String> = names
            .iter()
            .filter(|s| s.health == SourceHealth::Reachable || s.last_synced_age_secs.is_some())
            .map(|s| s.column_name.to_string())
            .collect();
        (no_rows && answered).then(|| Message {
            id: "notice-no-hits",
            args: vec![("sources", MessageArg::List(answered_names))],
        })
    }

    fn sidebar(&self) -> Sidebar {
        let rows: Vec<SourceRow> = self
            .sources
            .iter()
            .map(|s| SourceRow {
                source: s.source.id.clone(),
                kind: s.source.kind,
                checked: s.checked,
                health: s.health,
                last_synced: s.last_synced_age_secs.map(|secs| Message {
                    id: "sidebar-last-synced",
                    args: age_args(secs).into(),
                }),
                server: s.source.server.clone(),
                display_name: s.source.display_name.clone(),
                update: s.update.row_view(),
                sync_progress: s.sync_progress,
                storage_warning: self.storage_warning_of(s),
                sync_line: if self.platform.web {
                    None
                } else if let Some(percent) = s.sync_progress {
                    Some(Message {
                        id: "sidebar-syncing",
                        args: vec![("percent", MessageArg::Number(percent.into()))],
                    })
                } else if s.local_sync.view.sync_failed {
                    Some(Message::plain("sidebar-sync-failed"))
                } else {
                    None
                },
                can_sync_now: !self.platform.web && s.source.can_sync_now(),
                search_locally: self.search_locally_view(s),
            })
            .collect();
        let mut groups: Vec<SidebarGroup> = vec![SidebarGroup {
            server: None,
            rows: Vec::new(),
            user_menu: Vec::new(),
            unreachable: false,
        }];
        for row in &rows {
            let at = match groups.iter().position(|g| g.server == row.server) {
                Some(at) => at,
                None => {
                    groups.push(SidebarGroup {
                        server: row.server.clone(),
                        rows: Vec::new(),
                        user_menu: self.server_user_menu(row.server.as_deref()),
                        unreachable: false,
                    });
                    groups.len() - 1
                }
            };
            groups[at].rows.push(row.clone());
        }
        for g in groups.iter_mut().filter(|g| g.server.is_some()) {
            g.unreachable = g.rows.iter().all(|r| r.health == SourceHealth::Unreachable);
        }
        for down in &self.down_servers {
            groups.push(SidebarGroup {
                server: Some(down.server.clone()),
                rows: Vec::new(),
                user_menu: self.server_user_menu(Some(&down.server)),
                unreachable: true,
            });
        }
        if groups[0].rows.is_empty() {
            groups.remove(0);
        }
        Sidebar {
            collapsed: if self.platform.phone {
                self.sheet != Some(Sheet::Sources)
            } else {
                self.sidebar_collapsed
            },
            can_update_all: self
                .sources
                .iter()
                .any(|s| s.source.kind == SourceKind::Local && s.update.can_start()),
            rows,
            groups,
            saved_searches: self.saved_searches.clone(),
        }
    }

    fn history_requestable(&self) -> bool {
        self.typed.trim().is_empty() && !self.history.is_empty()
    }

    /// The storage warning of one Source, if its toggle shows.
    fn storage_warning_of(&self, state: &SourceState) -> Option<Message> {
        if !self.has_toggle(state) {
            return None;
        }
        state.storage_problem.map(|p| Message {
            id: p.message_id(),
            args: vec![("count", MessageArg::Number(1))],
        })
    }

    /// The storage warning for the status bar: the most serious problem of
    /// the checked Sources (eviction, then damage, then no storage, then a refusal), with
    /// how many Sources have it.
    fn storage_warning(&self) -> Option<Message> {
        let worst = [
            StorageProblem::Evicted,
            StorageProblem::Damaged,
            StorageProblem::Unavailable,
            StorageProblem::Refused,
        ]
        .into_iter()
        .find(|p| {
            self.sources
                .iter()
                .any(|s| s.checked && self.has_toggle(s) && s.storage_problem == Some(*p))
        })?;
        let count = self
            .sources
            .iter()
            .filter(|s| s.checked && self.has_toggle(s) && s.storage_problem == Some(worst))
            .count();
        Some(Message {
            id: worst.message_id(),
            args: vec![("count", MessageArg::Number(count as u64))],
        })
    }

    /// The warning for the checked Sources that are unreachable, if any; else
    /// for the Servers that do not answer and have no Sources; else the
    /// storage warning.
    fn warning(&self) -> Option<Message> {
        self.unreachable_warning()
            .or_else(|| self.down_servers_warning())
            .or_else(|| self.storage_warning())
    }

    fn down_servers_warning(&self) -> Option<Message> {
        let names: Vec<String> = self.down_servers.iter().map(|d| d.server.clone()).collect();
        (!names.is_empty()).then(|| Message {
            id: "warning-servers-unreachable",
            args: vec![
                ("count", MessageArg::Number(names.len() as u64)),
                ("servers", MessageArg::List(names)),
            ],
        })
    }

    fn unreachable_warning(&self) -> Option<Message> {
        let down: Vec<&SourceState> = self
            .sources
            .iter()
            .filter(|s| s.checked && s.health == SourceHealth::Unreachable)
            .collect();
        if down.is_empty() {
            return None;
        }
        let mut args = vec![("count", MessageArg::Number(down.len() as u64))];
        let ages: Option<Vec<u64>> = down.iter().map(|s| s.last_synced_age_secs).collect();
        Some(match ages.and_then(|ages| ages.into_iter().max()) {
            Some(age) => {
                args.extend(age_args(age));
                Message {
                    id: "warning-sources-unreachable-synced",
                    args,
                }
            }
            None => Message {
                id: "warning-sources-unreachable",
                args,
            },
        })
    }

    /// The 429 message of the checked Sources, with the longest retry time.
    fn rate_limited(&self) -> Option<Message> {
        let seconds = self
            .sources
            .iter()
            .filter(|s| s.checked)
            .filter_map(|s| s.rate_limited)
            .max()?;
        Some(Message {
            id: "status-rate-limited",
            args: vec![("seconds", MessageArg::Number(seconds))],
        })
    }

    /// The 401 message of the checked Sources.
    fn sign_in_again(&self) -> Option<Message> {
        self.sources
            .iter()
            .any(|s| s.checked && s.unauthorized)
            .then(|| Message::plain("settings-admin-error-not-signed-in"))
    }

    /// Whether the viewer of this Server (`None`: the web's own Server) is the
    /// Guest.
    pub(crate) fn is_guest_server(&self, server: Option<&str>) -> bool {
        self.platform.viewer.is_guest()
            || self
                .sources
                .iter()
                .any(|s| s.source.guest && s.source.server.as_deref() == server)
            || self
                .down_servers
                .iter()
                .any(|d| d.guest && Some(d.server.as_str()) == server)
    }

    /// A Server search was refused although the Server answered (429 or 401):
    /// the Source keeps its Hits, is reachable, and `mark` records why.
    fn server_search_refused(
        &mut self,
        generation: u64,
        source: &SourceId,
        mark: impl FnOnce(&mut SourceState),
    ) {
        if self.awaits_server(generation, source)
            && let Some(pos) = self.accept_result(generation, source)
        {
            self.finish_in_flight(pos, generation);
            let state = &mut self.sources[pos];
            state.refresh_pending = false;
            state.narrow.forget();
            state.incomplete = true;
            mark(state);
            // the Server answered
            state.health = SourceHealth::Reachable;
            self.hits_revision += 1;
        }
    }

    /// Enter searches the checked Server Sources again that a 429 or a 401
    /// refused.
    fn retry_refused(&mut self) {
        let again: Vec<_> = self
            .active(SearchPath::Server)
            .filter(|(_, s)| (s.rate_limited.is_some() || s.unauthorized) && !s.is_searching())
            .map(|(pos, _)| pos)
            .collect();
        for pos in again {
            self.run_server(pos);
        }
    }

    /// Checked Sources of one kind, as (position, state).
    fn active(&self, path: SearchPath) -> impl Iterator<Item = (usize, &SourceState)> {
        self.sources
            .iter()
            .enumerate()
            .filter(move |(_, s)| s.search_path() == path && s.checked)
    }

    /// The local Databases are now `databases` (names, config order).
    fn local_databases_changed(&mut self, databases: Vec<String>) {
        let wanted: Vec<SourceId> = databases.iter().map(SourceId::new).collect();
        // the local Sources lead the sidebar
        self.replace_sources(
            |s| s.source.kind == SourceKind::Local,
            wanted,
            true,
            |id| SourceState::new(Source::local(id.as_str())),
        );
    }

    /// The Databases of `server` are now `databases` (in the Server's order).
    fn server_databases_changed(
        &mut self,
        server: &str,
        guest: bool,
        databases: Vec<ListedDatabase>,
    ) {
        // it answered, or is gone
        self.down_servers.retain(|d| d.server != server);
        let admin = self.admin_servers.contains(server);
        let wanted: Vec<SourceId> = databases.iter().map(|d| d.id.clone()).collect();
        self.replace_sources(
            |s| s.source.server.as_deref() == Some(server),
            wanted,
            false,
            |id| {
                let name = databases
                    .iter()
                    .find(|d| d.id == *id)
                    .map(|d| d.display_name.clone())
                    .unwrap_or_default();
                let mut source = Source::server(id.as_str(), server, name);
                source.guest = guest;
                source.marked_for_sync = databases.iter().any(|d| d.id == *id && d.marked_for_sync);
                let mut state = SourceState::new(source);
                if admin && !guest {
                    state.update.set_access(UpdateAccess::ServerAdmin);
                }
                state
            },
        );
        // a Source that stays follows the config's mark
        for state in &mut self.sources {
            if state.source.server.as_deref() == Some(server)
                && let Some(db) = databases.iter().find(|d| d.id == state.source.id)
            {
                state.source.marked_for_sync = db.marked_for_sync;
            }
        }
    }

    /// The Sources that `belongs` picks are now `wanted`, in that order: gone
    /// ones stop searching and are removed (the status bar says so), staying
    /// ones keep their state, new ones (from `make`) join checked and are
    /// searched at once while a search shows. The group takes the place of its
    /// first Source, or the start (`first_if_none`) or end of the list when it
    /// had none.
    fn replace_sources(
        &mut self,
        belongs: impl Fn(&SourceState) -> bool,
        wanted: Vec<SourceId>,
        first_if_none: bool,
        mut make: impl FnMut(&SourceId) -> SourceState,
    ) {
        // Select all's lengths are per position: they follow their Sources
        let lens_by_id: Vec<(SourceId, usize)> = match &self.selection.all {
            Some(all) => self
                .sources
                .iter()
                .zip(&all.lens)
                .map(|(s, &n)| (s.source.id.clone(), n))
                .collect(),
            None => Vec::new(),
        };
        let gone: Vec<usize> = (0..self.sources.len())
            .rev()
            .filter(|&pos| {
                belongs(&self.sources[pos]) && !wanted.contains(&self.sources[pos].source.id)
            })
            .collect();
        let mut names = Vec::new();
        for pos in gone {
            self.abandon_search(pos, true);
            names.insert(0, self.sources[pos].source.display_name.clone());
            self.sources.remove(pos);
        }
        if !names.is_empty() {
            self.source_gone_names = names;
            self.source_gone = Some(source_gone_message(self.source_gone_names.clone()));
        }
        let first = self.sources.iter().position(&belongs);
        let (mut kept, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.sources)
            .into_iter()
            .partition(|s| belongs(s));
        let mut ordered = Vec::new();
        let mut added = Vec::new();
        for id in wanted {
            match kept.iter().position(|s| s.source.id == id) {
                Some(i) => ordered.push(kept.remove(i)),
                None => {
                    ordered.push(make(&id));
                    added.push(id);
                }
            }
        }
        let none_at = if first_if_none { 0 } else { rest.len() };
        let at = first.unwrap_or(none_at).min(rest.len());
        let mut sources = rest;
        sources.splice(at..at, ordered);
        self.sources = sources;
        if let Some(all) = &mut self.selection.all {
            all.lens = self
                .sources
                .iter()
                .map(|s| {
                    lens_by_id
                        .iter()
                        .find(|(id, _)| *id == s.source.id)
                        .map_or(0, |&(_, n)| n)
                })
                .collect();
            if all.lens.iter().all(|&n| n == 0) {
                self.selection.all = None;
            }
        }
        self.hits_replaced();
        for id in added {
            if let Some(pos) = self.position_of(&id) {
                // a Database that is back is no longer unavailable
                let name = self.sources[pos].source.display_name.clone();
                if self.source_gone_names.contains(&name) {
                    self.source_gone_names.retain(|n| *n != name);
                    self.source_gone = (!self.source_gone_names.is_empty())
                        .then(|| source_gone_message(self.source_gone_names.clone()));
                }
                self.start_checked_source(pos);
            }
        }
        // selected Hits of removed Sources are dropped
        self.prune_selection();
    }

    /// A Source that is checked now joins the search that shows, and a
    /// Server one waits for the Server pause when none has elapsed yet.
    fn start_checked_source(&mut self, pos: usize) {
        self.search_source_if_started(pos);
        let is_server = self.sources[pos].search_path() == SearchPath::Server;
        if is_server && !self.is_start_panel() && !self.server_started {
            self.schedule_server_pause();
        }
    }

    fn position_of(&self, id: &SourceId) -> Option<usize> {
        self.sources.iter().position(|s| &s.source.id == id)
    }

    /// Whether `generation` is the current, non-empty search.
    fn is_current(&self, generation: u64) -> bool {
        generation == self.generation && !self.is_start_panel()
    }

    /// Whether a local search of the Source is running: a late answer of one
    /// the Source's path switch abandoned is not.
    fn awaits_local(&self, source: &SourceId) -> bool {
        self.position_of(source)
            .is_some_and(|pos| self.sources[pos].local_in_flight)
    }

    /// Whether the Source's Server search of `generation` is running.
    fn awaits_server(&self, generation: u64, source: &SourceId) -> bool {
        self.position_of(source)
            .is_some_and(|pos| self.sources[pos].in_flight_generation == Some(generation))
    }

    /// The single guard for incoming results: the position of a known Source,
    /// provided the result belongs to the current search. Adopts the generation.
    fn accept_result(&mut self, generation: u64, source: &SourceId) -> Option<usize> {
        if !self.is_current(generation) {
            return None;
        }
        let pos = self.position_of(source)?;
        // Discard Hits of an older search when the first answer of a new one arrives.
        self.adopt_generation();
        Some(pos)
    }

    /// Starts showing the current search's results: Hits of an older search
    /// are discarded, except those already narrowed to the current Query.
    fn adopt_generation(&mut self) {
        let generation = self.generation;
        if self.hits_generation != Some(generation) {
            for pos in 0..self.sources.len() {
                if self.sources[pos].narrow.narrowed_in != Some(generation) {
                    self.carry_source(pos);
                    let old = self.sources[pos].clear_result();
                    self.discard(old);
                }
            }
            self.hits_replaced();
            self.hits_generation = Some(generation);
            self.scroll_top = 0;
            self.searches_begun += 1;
            self.new_above = 0;
        }
    }

    /// Like `accept_result`, for a Source whose stream is still running.
    fn accept_stream(&mut self, generation: u64, source: &SourceId) -> Option<usize> {
        let pos = self.accept_result(generation, source)?;
        let state = &self.sources[pos];
        (state.streaming && state.in_flight_generation == Some(generation)).then_some(pos)
    }

    /// Ends a Source's stream with what it has, marked incomplete.
    fn end_stream_incomplete(&mut self, pos: usize) {
        let state = &mut self.sources[pos];
        state.total = state.hits.len() as u64;
        state.incomplete = true;
        state.streaming = false;
        state.refresh_pending = false;
    }

    /// A Server search for the current Query is waiting to start or still running.
    fn pending(&self) -> bool {
        // A Source that already searched for this Query is not waiting, whatever path it would take now.
        let waiting = !self.server_started
            && self
                .active(SearchPath::Server)
                .any(|(_, s)| s.searched_for_generation != Some(self.generation));
        // Unchecking clears both in-flight markers, so no `checked` test is needed.
        waiting
            || self
                .sources
                .iter()
                .any(|s| s.in_flight_generation.is_some() || s.local_in_flight)
    }

    /// A search for the current Query is under way: a Server search is waiting
    /// or running, or a local search is still in its debounce or running.
    /// Counts from the keystroke (debounce included) to the last answer, the
    /// end of a stream, a failure or a cancel. The caller excludes the Start panel.
    fn searching(&self) -> bool {
        self.pending()
            || (!self.local_started
                && self
                    .active(SearchPath::Local)
                    .any(|(_, s)| s.searched_for_generation != Some(self.generation)))
    }

    /// Abandons a Source's search: the running one is cancelled (a late answer
    /// is dropped), nothing counts as searched for this Query, and the held
    /// Hits are cleared when `clear_hits`.
    fn abandon_search(&mut self, pos: usize, clear_hits: bool) {
        self.cancel_in_flight(pos);
        let state = &mut self.sources[pos];
        state.local_in_flight = false;
        state.searched_for_generation = None;
        state.abandoned_local = None;
        state.refresh_pending = false;
        state.narrow.forget();
        if clear_hits {
            self.carry_source(pos);
            let old = self.sources[pos].clear_result();
            self.discard(old);
            self.hits_replaced();
        }
    }

    fn cancel_in_flight(&mut self, pos: usize) {
        self.sources[pos].streaming = false;
        if let Some(generation) = self.sources[pos].in_flight_generation.take() {
            self.commands.push(SearchWindowCommand::CancelServerSearch {
                generation,
                source: self.sources[pos].source.id.clone(),
            });
        }
    }

    fn start_local(&mut self) {
        if self.local_started {
            return;
        }
        self.local_started = true;
        let started: Vec<_> = self.active(SearchPath::Local).map(|(pos, _)| pos).collect();
        for pos in started {
            self.run_local(pos);
        }
    }

    fn start_server(&mut self) {
        if self.server_started {
            return;
        }
        self.server_started = true;
        // A Source that already searched for this Query (locally, before the engine got busy) is not searched again.
        let started: Vec<_> = self
            .active(SearchPath::Server)
            .filter(|(_, s)| s.searched_for_generation != Some(self.generation))
            .map(|(pos, _)| pos)
            .collect();
        for pos in started {
            self.run_server(pos);
        }
    }

    fn run_local(&mut self, pos: usize) {
        self.sources[pos].searched_for_generation = Some(self.generation);
        if self.narrowed_or_start_search(pos) {
            return;
        }
        self.sources[pos].held_path = SearchPath::Local;
        self.sources[pos].abandoned_local = None;
        self.sources[pos].local_in_flight = true;
        self.commands.push(SearchWindowCommand::RunLocalSearch {
            generation: self.generation,
            source: self.sources[pos].source.id.clone(),
            query: self.query.clone(),
            parsed: self.parsed.clone(),
            order: self.settings.sort,
        });
    }

    fn run_server(&mut self, pos: usize) {
        if self.sources[pos].falls_back_to_synced() {
            // Fall back to the Synced index while the Server stays unreachable.
            return self.run_local(pos);
        }
        self.sources[pos].searched_for_generation = Some(self.generation);
        if self.narrowed_or_start_search(pos) {
            return;
        }
        self.sources[pos].held_path = SearchPath::Server;
        self.sources[pos].abandoned_local = None;
        self.sources[pos].in_flight_generation = Some(self.generation);
        self.sources[pos].streamed = false;
        // a re-run starts clean: neither a 429 nor a 401 of the last one
        // stays. What the held Hits lack (`incomplete`) stays until an answer
        // replaces them: a re-run that fails leaves them as partial as before.
        self.sources[pos].rate_limited = None;
        self.sources[pos].unauthorized = false;
        self.commands.push(SearchWindowCommand::StartServerSearch {
            generation: self.generation,
            source: self.sources[pos].source.id.clone(),
            query: self.query.clone(),
            order: self.settings.sort,
            time_zone: self.platform.time_zone.clone(),
        });
    }

    /// Searches one checked Source for the current Query, if searches of its
    /// kind have already started (otherwise the pending timer covers it) and
    /// it is not already being searched.
    fn search_source_if_started(&mut self, pos: usize) {
        if self.is_start_panel() {
            return;
        }
        let state = &self.sources[pos];
        if state.is_searching() {
            return;
        }
        match state.search_path() {
            SearchPath::Local if self.local_started => self.run_local(pos),
            SearchPath::Server if self.server_started => self.run_server(pos),
            _ => {}
        }
    }

    fn schedule_server_pause(&mut self) {
        if !self.server_pause_scheduled {
            self.server_pause_scheduled = true;
            self.commands
                .push(SearchWindowCommand::ScheduleServerPause {
                    generation: self.generation,
                    delay_ms: SERVER_PAUSE_MS,
                });
        }
    }

    /// Marks the Server search of `generation` as no longer running.
    fn finish_in_flight(&mut self, pos: usize, generation: u64) {
        let state = &mut self.sources[pos];
        if state.in_flight_generation == Some(generation) {
            state.in_flight_generation = None;
            state.streaming = false;
        }
    }

    /// Searches a checked Source again for the current Query: now, or once its
    /// running search has answered.
    fn refresh_source(&mut self, pos: usize) {
        if !self.sources[pos].checked {
            return;
        }
        if self.sources[pos].is_searching() {
            self.sources[pos].refresh_pending = true;
        } else {
            self.search_source_if_started(pos);
        }
    }

    fn rerun_if_refresh_pending(&mut self, pos: usize) {
        if std::mem::take(&mut self.sources[pos].refresh_pending) {
            self.search_source_if_started(pos);
        }
    }

    fn is_start_panel(&self) -> bool {
        self.query.trim().is_empty()
    }
}

/// Whether the Viewer can show a file with this `name`, by its extension: a
/// picture (SVG included) or a video.
fn viewer_shows(name: &str) -> bool {
    use crate::content_kind::{ContentKind, by_extension};
    matches!(
        by_extension(name),
        ContentKind::Image | ContentKind::Svg | ContentKind::Video
    )
}

/// "Database '<name>' is no longer available" for the removed Sources; with
/// several, `name` holds them joined by `', '` so that "Databases '{name}' are
/// no longer available" reads `'a', 'b'`.
fn source_gone_message(names: Vec<String>) -> Message {
    Message {
        id: "status-source-gone",
        args: vec![
            ("count", MessageArg::Number(names.len() as u64)),
            ("name", MessageArg::Text(names.join("', '"))),
        ],
    }
}
