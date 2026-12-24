// Windows subsystem: the Start-menu entry and `locate64://` links open no console
// window. A terminal launch gets its output back from `console::attach_parent`.
// Unconditional (debug builds too) so the tests see what ships.
#![cfg_attr(windows, windows_subsystem = "windows")]

use clap::Parser;
use locate64_core::Config;
use locate64_core::search_window::{
    Focus, HitKey, Platform, SearchWindow, SearchWindowCommand, SearchWindowEvent,
};
use locate64_core::search_window::{Source, SourceId};
use locate64_core::settings_window::{SettingsCategory, history_limit_from_text};
use locate64_gui::LocalSearcher;
use locate64_gui::config_watch::{ConfigPoller, watch};
use locate64_gui::desktop::{
    ClientPoint, DesktopPlatform, HostEvent, NativePlatform, PlatformError, ShellMenuRequest,
    native_locale, native_window_handle, show_shell_menu,
};
use locate64_gui::exists::{Checks, ExistenceChecker};
use locate64_gui::format::message_text;
use locate64_gui::history::HistoryFile;
use locate64_gui::inbox::Inbox;
use locate64_gui::input::{
    ContextMenuSync, FocusSync, KeyInput, Keyboard, MenuChange, ROW_HEIGHT_PX, ScrollSync,
    reveal_offset, reveal_tile_line,
};
use locate64_gui::latest::Latest;
use locate64_gui::live_config::LiveConfig;
use locate64_gui::logging::Origin;
use locate64_gui::preview::{
    Limits, MediaExecutor, body_of, media_executor, media_thumbnail, target_of,
};
use locate64_gui::render::{
    QuerySync, byte_to_char, chip_by_name, chip_toggle_event, click_modifier,
};
use locate64_gui::row_window::RowWindow;
use locate64_gui::secrets::{SecretStore, system_keychain};
use locate64_gui::server::{HttpTransport, ServerSearcher};
use locate64_gui::startup_config::{StartupConfig, startup_config};
use locate64_gui::storage::{
    Storage, StorageJob, StorageQueue, UserMenuResult, job_for, user_menu_action,
};
use locate64_gui::tile_thumbs::{TileThumbnails, make_tile, tile_jobs};
use locate64_gui::views::{
    StopStep, confirmed_stop_event, preview_content, preview_width_px, sync_now_event,
    thumbnail_drag_size, thumbnail_size_px, update_all_event, update_start_event, update_stop_step,
    user_menu_event, visible_tiles,
};
use present::{Shown, area_of, at, cursor_byte, focus_of, hit_key, mode_of};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;
use worker::WorkerMsg;

/// Whether this is macOS, where the model uses Cmd instead of Ctrl.
const MACOS: bool = cfg!(target_os = "macos");

slint::include_modules!();

mod appearance_app;
mod error_list_app;
mod first_run_app;
mod link_app;
mod present;
mod settings_app;
mod stop_app;
mod worker;

struct App {
    window: SearchWindow,
    searcher: Arc<LocalSearcher>,
    servers: Arc<ServerSearcher>,
    /// Feeds the worker thread that executes file commands in order.
    actions: mpsc::Sender<WorkerMsg>,
    /// Feeds the thread that checks whether paths exist.
    checks: Rc<Checks>,
    ui: slint::Weak<MainWindow>,
    shown: Shown,
    /// The Query text and cursor last written to, or taken from, the field.
    query_sync: QuerySync,
    /// Runs storage jobs (view settings, Saved searches, History) off the UI thread.
    storage: Arc<StorageQueue>,
    keyboard: Keyboard,
    focus: FocusSync,
    scroll: ScrollSync,
    context_menu: ContextMenuSync,
    /// Where a right-click asked for the context menu; keyboard requests open
    /// it at the focused row instead.
    context_anchor: Option<(f32, f32)>,
    /// Where a Shift+right-click was: the OS menu it asks for may start later
    /// (after the existence check), when `context_anchor` is long cleared.
    /// Replaced by the next right-click, dropped once the menu is shown.
    shell_anchor: Option<(f32, f32)>,
    /// The Hit whose content the Preview pane shows (or is loading).
    preview_shown: Option<(HitKey, locate64_gui::preview::Target)>,
    /// Loads the Preview pane's content, one Hit at a time, newest first.
    preview: Latest<PreviewJob>,
    /// Makes the Thumbnails view's tile thumbnails, for the tiles in view.
    tile_thumbs: TileThumbnails,
}

/// A Preview pane content load to start.
struct PreviewJob {
    key: HitKey,
    target: locate64_gui::preview::Target,
}

/// How long the focus must rest on a Hit before its content is loaded.
const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(120);

/// How long the tiles in view rest before their thumbnails are asked for
/// (a fast scroll asks for the tiles it stops on).
const TILE_THUMBNAIL_DEBOUNCE: Duration = Duration::from_millis(60);

/// Starts the thread that makes the Thumbnails view's thumbnails; each answer
/// lands on its tile. Like the Preview pane, a Server Hit is asked of its
/// Server first, and a Hit the Server refuses or cannot answer, that a Remap
/// rule matches, is read from its file through the thumbnail Executor.
fn spawn_tile_thumbnails(
    servers: Arc<ServerSearcher>,
    media: Arc<MediaExecutor>,
) -> TileThumbnails {
    TileThumbnails::spawn(
        TILE_THUMBNAIL_DEBOUNCE,
        move |job, server_down| {
            let server = servers.content(&job.id.hit.source);
            make_tile(job, server.as_ref(), server_down, &|target, bucket| {
                media_thumbnail(&media, target, bucket)
            })
        },
        |result| {
            let _ = slint::invoke_from_event_loop(move || present::store_tile_thumb(result));
        },
    )
}

/// Asks for the thumbnails of the tiles now in view (and for none when the
/// Thumbnails view is not shown). UI thread.
fn ask_for_visible_tile_thumbnails(ui: &MainWindow) {
    let jobs = if ui.get_view_mode() == ViewKind::Thumbnails {
        let rows = shown(|s| s.rows.clone());
        let visible = visible_tiles(
            -ui.get_tiles_content_y(),
            ui.get_tiles_visible_height(),
            ui.get_tile_size() as u32,
            ui.get_tile_columns() as usize,
            rows.total(),
        );
        // Tell the model where the grid is, so that it holds the rows around it, and how many
        // tiles a row holds, so that Up and Down go to the tile above and below.
        let columns = (ui.get_tile_columns() as usize).max(1);
        if GRID_COLUMNS.replace(columns) != columns {
            let _ = slint::invoke_from_event_loop(move || {
                dispatch(SearchWindowEvent::GridColumnsChanged { per_row: columns })
            });
        }
        let event = APP.with(|app| {
            app.borrow_mut().as_mut().and_then(|app| {
                // a page of the grid is whole rows of tiles
                let page = (visible.len() / columns).max(1) * columns;
                app.scroll.report_tiles(visible.start, page)
            })
        });
        let held = rows.within(visible);
        let jobs = tile_jobs(
            held,
            0..held.len(),
            present::tile_thumbs_bucket(),
            &present::tile_thumb_known,
        );
        if let Some(event) = event {
            // after this render, not inside it
            let _ = slint::invoke_from_event_loop(move || dispatch(event));
        }
        jobs
    } else {
        Vec::new()
    };
    APP.with(|app| {
        if let Some(app) = app.borrow().as_ref() {
            app.tile_thumbs.want(jobs);
        }
    });
}

/// Starts the thread that loads the Preview pane's content: local files, or
/// the Server's preview and thumbnail endpoints.
fn spawn_preview_loader(
    servers: Arc<ServerSearcher>,
    media: Arc<MediaExecutor>,
) -> Latest<PreviewJob> {
    Latest::spawn(PREVIEW_DEBOUNCE, move |job, current| {
        let PreviewJob { key, target } = job;
        let shown_as = (key.clone(), target.clone());
        let server = servers.content(&key.source);
        let body = body_of(&target, server.as_ref(), &Limits::default(), &|bucket| {
            current()
                .then(|| media_thumbnail(&media, &target, bucket))
                .flatten()
        });
        if !current() {
            return;
        }
        let cell = preview_content(&target.name, &body, target.local_path.is_some());
        let _ = slint::invoke_from_event_loop(move || {
            let shown = APP.with(|app| {
                app.borrow()
                    .as_ref()
                    .is_some_and(|a| a.preview_shown.as_ref() == Some(&shown_as))
            });
            if let (true, Some(ui)) = (shown, current_ui()) {
                present::show_preview_content(&ui, Some(cell));
            }
        });
    })
}

/// What `dispatch_with` takes out of the app while it is borrowed.
struct Step {
    commands: Vec<SearchWindowCommand>,
    searcher: Arc<LocalSearcher>,
    servers: Arc<ServerSearcher>,
    actions: mpsc::Sender<WorkerMsg>,
    checks: Rc<Checks>,
    storage: Arc<StorageQueue>,
    rendered: Option<Rendered>,
    /// The Preview pane's Hit changed: its content is loading.
    preview_changed: bool,
}

/// A render to do once the app is no longer borrowed.
struct Rendered {
    ui: MainWindow,
    view: locate64_core::search_window::ViewState,
    shown: Shown,
    push: Option<locate64_gui::render::QueryFieldUpdate>,
    chips_changed: bool,
    effects: Effects,
}

/// What a render asks of the window beyond properties.
struct Effects {
    focus: Option<Focus>,
    scroll_to: Option<f32>,
    /// A new search's Hits came in while the grid is shown: it starts at the top.
    grid_to_top: bool,
    /// The tile the grid is to show whole (the focused Hit moved while the grid is shown).
    reveal_tile: Option<usize>,
    menu: MenuChange,
    menu_row: Option<usize>,
    highlight: Option<usize>,
    /// The History entry to scroll into view (once per highlight change).
    reveal_highlight: Option<usize>,
    /// The History dropdown just opened: it starts at the top.
    history_opened: bool,
}

/// Moves the Thumbnails grid to `content_y`.
fn scroll_tiles_to(ui: &MainWindow, content_y: f32) {
    ui.set_tiles_scroll_target(content_y);
    ui.set_tiles_scroll_gen(ui.get_tiles_scroll_gen().wrapping_add(1));
}

/// Applies what the model asked of the window itself: focus, scroll
/// position and the context menu. Runs outside the `APP` borrow.
fn apply_effects(ui: &MainWindow, fx: Effects) {
    if let Some(focus) = fx.focus {
        ui.invoke_focus_area(area_of(focus));
    }
    if let Some(offset) = fx.scroll_to {
        ui.set_list_content_y(-offset);
    }
    if fx.grid_to_top && ui.get_view_mode() == ViewKind::Thumbnails {
        scroll_tiles_to(ui, 0.0);
    }
    if let Some(tile) = fx.reveal_tile
        && ui.get_view_mode() == ViewKind::Thumbnails
        && let Some(offset) = reveal_tile_line(
            -ui.get_tiles_content_y(),
            ui.get_tiles_visible_height(),
            tile,
            ui.get_tile_columns() as usize,
            ui.get_tile_row_height(),
        )
    {
        scroll_tiles_to(ui, -offset);
    }
    if fx.history_opened {
        ui.set_history_content_y(0.0);
    }
    if let Some(row) = fx.reveal_highlight {
        // Keep the History entry the arrow keys are on in view.
        let viewport = ui.get_history_height();
        if let Some(offset) = reveal_offset(-ui.get_history_content_y(), viewport, row) {
            ui.set_history_content_y(-offset);
        }
    }
    match fx.menu {
        MenuChange::Open => {
            let (x, y) = APP
                .with(|app| {
                    app.borrow_mut()
                        .as_mut()
                        .and_then(|a| a.context_anchor.take())
                })
                .unwrap_or_else(|| {
                    // The keyboard opens it under the focused row.
                    let row = fx.menu_row.unwrap_or(0) as f32;
                    let y =
                        ui.get_list_abs_y() + ui.get_list_content_y() + (row + 1.0) * ROW_HEIGHT_PX;
                    (ui.get_list_abs_x() + 24.0, y.max(ui.get_list_abs_y()))
                });
            // Not now: Slint closes a menu after its item's event, and this can be that event
            // (an action that opens a menu again). Like `open_menu_bar_later`.
            let ui = ui.as_weak();
            locate64_gui::input::defer_to_next_turn(move || {
                let wanted = APP.with(|app| {
                    app.borrow()
                        .as_ref()
                        .is_some_and(|a| a.context_menu.is_open())
                });
                if let (Some(ui), true) = (ui.upgrade(), wanted) {
                    ui.set_ctx_x(x);
                    ui.set_ctx_y(y);
                    ui.invoke_show_context();
                }
            });
        }
        MenuChange::Close => ui.invoke_close_context(),
        MenuChange::None => {}
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// What the Settings window needs; the User menu opens it too.
    static SETTINGS: RefCell<Option<Rc<settings_app::Environment>>> = const { RefCell::new(None) };
    /// What the open window follows in the config file, and the thumbnail
    /// Executor that takes its thumbnail settings.
    static LIVE: RefCell<Option<(LiveConfig, Arc<MediaExecutor>)>> =
        const { RefCell::new(None) };
}

/// The config file changed (Settings wrote it, or a hand edit settled): the
/// theme, the window's Remap rules and language, the next thumbnail's
/// settings, the local Databases (searcher, icons, sidebar) and the Databases
/// marked synced follow. Reads the file now, so a late report of an older text can
/// not undo a newer write. UI thread; the window part does nothing while the
/// window is not running (an unloaded config).
// TODO(fluent): re-localise the Slint texts here once the catalogs exist; the
// model already follows the language (`SearchWindowEvent::LanguageChanged`).
fn config_file_changed(path: &std::path::Path) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    // half-edited text keeps the current theme
    if let Some(theme) = locate64_core::settings_window::try_theme_from_text(&text) {
        appearance_app::theme_changed(theme);
    }
    let searcher = APP.with(|app| app.borrow().as_ref().map(|app| app.searcher.clone()));
    let followed = LIVE.with(|live| {
        live.borrow_mut().as_mut().map(|(live, media)| {
            let changes = live.changed(&text, native_locale().as_deref());
            if let Some(settings) = changes.thumbnails.clone() {
                media.set_settings(settings);
            }
            // the next request, of any service, trusts the new pins
            if let Some(pins) = changes.pins.clone() {
                FOLLOW.with(|f| {
                    if let Some(follow) = f.borrow().as_ref() {
                        follow.transport.set_pins(pins);
                    }
                });
            }
            // the searcher, the sync services and the icon lookups know the new
            // Databases before the window asks them to search one
            if let Some(searcher) = &searcher {
                let syncs = locate64_gui::sync_host::services();
                if changes.apply_to_host(searcher, &syncs) {
                    present::set_local_sources(searcher.source_ids());
                }
            }
            (changes.events, changes.follow)
        })
    });
    let Some((events, follow)) = followed else {
        return;
    };
    for event in events {
        dispatch(event);
    }
    follow_changes(follow);
}

/// The Servers, update host and sync coordinators follow a changed config.
fn follow_changes(follow: locate64_gui::live_config::Follow) {
    use locate64_gui::live_config::Follow;
    match follow {
        Follow::Nothing => {}
        Follow::Servers(config) => follow_servers(config),
        Follow::Syncs(config) => {
            // a first mark under a Server that has no sync coordinator yet
            follow_syncs(&config);
            // the kept Servers take the marks into their Sources (off the UI
            // thread, in the order of the probes): "Sync now" follows at once
            follow_servers(config);
        }
    }
}

/// What following the Servers of the config needs.
struct ServerFollow {
    secrets: Arc<SecretStore>,
    /// The one transport of the searcher, the sync services and the update
    /// watchers: a changed TLS pin reaches all of them.
    transport: Arc<HttpTransport>,
    /// Where the Synced indexes live; none when there is no sync directory.
    sync_storage: Option<locate64_core::SyncedStorage>,
}

thread_local! {
    /// Keeps the timer that reads the Servers' Databases again alive.
    static SERVERS_TICK: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    static FOLLOW: RefCell<Option<ServerFollow>> = const { RefCell::new(None) };
}

/// The probes of the Servers: each applies the newest config, one at a time.
static PROBES: std::sync::LazyLock<locate64_gui::live_config::Probes> =
    std::sync::LazyLock::new(Default::default);

/// What the following of the Servers reaches: the searcher, the storage
/// queue and the one-time setup of the host. UI thread; none before the app
/// runs.
struct Host {
    servers: Arc<ServerSearcher>,
    searcher: Arc<LocalSearcher>,
    storage: Arc<StorageQueue>,
    secrets: Arc<SecretStore>,
    transport: Arc<HttpTransport>,
    sync_storage: Option<locate64_core::SyncedStorage>,
}

fn host() -> Option<Host> {
    let (servers, searcher, storage) = APP.with(|app| {
        let app = app.borrow();
        let app = app.as_ref()?;
        Some((
            app.servers.clone(),
            app.searcher.clone(),
            app.storage.clone(),
        ))
    })?;
    FOLLOW.with(|f| {
        let f = f.borrow();
        let f = f.as_ref()?;
        Some(Host {
            servers,
            searcher,
            storage,
            secrets: f.secrets.clone(),
            transport: f.transport.clone(),
            sync_storage: f.sync_storage.clone(),
        })
    })
}

/// A Server was signed in to, removed, signed out or signed in again: it is
/// asked for its Databases (off the UI thread), then its Sources, update
/// host, sync coordinator and account Saved searches follow. Each probe
/// applies the newest config, and its result reaches the window in the order
/// the probes ran.
fn follow_servers(config: Config) {
    PROBES.set_latest(config);
    let Some(Host {
        servers, secrets, ..
    }) = host()
    else {
        return;
    };
    std::thread::spawn(move || {
        PROBES.run(|config| {
            let change = servers.apply_config(config, &*secrets);
            // queued while the probes' lock is held: the queue keeps their order
            let _ = slint::invoke_from_event_loop(move || servers_followed(change));
        });
    });
}

/// The window's account Saved searches of `server` are read again (the
/// answer is dropped on arrival if that sign-in is gone), or, with `None`,
/// emptied: the Server is gone or continued as guest.
fn reload_account_searches(storage: &StorageQueue, server: &str, signed_in: bool) {
    let store = locate64_core::search_window::SavedSearchStore::Account {
        server: server.to_string(),
    };
    if signed_in {
        submit(storage, StorageJob::LoadSavedSearches(store));
    } else {
        dispatch(SearchWindowEvent::SavedSearchesLoaded {
            store,
            searches: Vec::new(),
            skipped: 0,
        });
    }
}

fn servers_followed(change: locate64_gui::server::ServersChange) {
    let Some(Host {
        servers, storage, ..
    }) = host()
    else {
        return;
    };
    if let Some(config) = PROBES.latest() {
        follow_syncs(&config);
    }
    if let Some(service) = locate64_gui::update_host::service() {
        service.set_servers(update_links(&servers), servers.update_targets());
    }
    for server in change.removed {
        reload_account_searches(&storage, &server, false);
        dispatch(SearchWindowEvent::ServerDatabasesChanged {
            server,
            guest: false,
            databases: Vec::new(),
        });
    }
    for listed in change.listed {
        // the previous account's list goes first (the Guest has none), so a
        // failed load leaves no one else's searches showing
        reload_account_searches(&storage, &listed.server, false);
        if !listed.guest {
            reload_account_searches(&storage, &listed.server, true);
        }
        dispatch(SearchWindowEvent::ServerDatabasesChanged {
            server: listed.server,
            guest: listed.guest,
            databases: listed.databases,
        });
    }
    // a Database marked or unmarked for syncing: "Sync now" follows at once
    for listed in change.marked {
        dispatch(SearchWindowEvent::ServerDatabasesChanged {
            server: listed.server,
            guest: listed.guest,
            databases: listed.databases,
        });
    }
    for event in change.unreachable {
        dispatch(event);
    }
}

fn update_links(servers: &ServerSearcher) -> Vec<locate64_gui::update_host::ServerLink> {
    servers
        .connections()
        .into_iter()
        .map(|c| locate64_gui::update_host::ServerLink {
            url: c.url,
            token: c.token,
        })
        .collect()
}

/// The sync coordinators follow the config and the kept Servers: a Server
/// with a first mark gets one, a gone one's is retired.
fn follow_syncs(config: &Config) {
    let Some(Host {
        servers,
        searcher,
        sync_storage: Some(storage),
        transport,
        ..
    }) = host()
    else {
        return;
    };
    let current = locate64_gui::sync_host::services();
    let next = locate64_gui::sync_host::follow_servers(
        &locate64_gui::sync_host::SyncStart {
            config,
            servers: &servers,
            searcher: &searcher,
            storage: &storage,
            transport,
            sink: Arc::new(|event| {
                let _ = slint::invoke_from_event_loop(move || dispatch(event));
            }),
            clock: None,
            runner: None,
        },
        &current,
    );
    locate64_gui::sync_host::install(Arc::new(next));
}

/// Reads `server`'s Databases again, off the UI thread: the sidebar gets the
/// list as it is now, and a Server that was down comes back with all of them
/// and its sync services start. One read at a time, so an older list never
/// lands after a newer one.
fn refresh_server_databases(servers: Arc<ServerSearcher>, server: String) {
    static REFRESHING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // the Servers waiting for or in a read: another request for one is dropped
    static QUEUED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let wanted = locate64_core::normal_url(&server);
    {
        let mut queued = QUEUED.lock().unwrap();
        if queued.contains(&wanted) {
            return;
        }
        queued.push(wanted.clone());
    }
    std::thread::spawn(move || {
        // held across the read, the Sources' change and the hand-over
        let _one_at_a_time = REFRESHING.lock().unwrap();
        let was_down = servers.is_unreachable(&server);
        let read = servers.refresh_databases(&server);
        QUEUED.lock().unwrap().retain(|s| *s != wanted);
        if let Some((guest, databases)) = read {
            if let Some(service) = locate64_gui::update_host::service() {
                service.set_server_sources(servers.update_targets());
            }
            if was_down {
                for sync in locate64_gui::sync_host::services()
                    .iter()
                    .filter(|s| s.serves(&server))
                {
                    sync.start_up();
                }
            }
            let _ = slint::invoke_from_event_loop(move || {
                // signed out or removed since the read: nothing to list again
                let kept = servers
                    .connections()
                    .iter()
                    .any(|c| locate64_core::normal_url(&c.url) == wanted);
                if !kept {
                    return;
                }
                dispatch(SearchWindowEvent::ServerDatabasesChanged {
                    server: wanted.clone(),
                    guest,
                    databases,
                });
                // the Server was down: its account's Saved searches are read now
                if was_down && let Some(Host { storage, .. }) = host() {
                    reload_account_searches(&storage, &wanted, !guest);
                }
            });
        }
    });
}

/// Every Server's Databases are read again: on window focus and every 60 s,
/// for a change the Server's event stream did not report.
fn refresh_all_servers() {
    let Some(servers) = APP.with(|app| app.borrow().as_ref().map(|app| app.servers.clone())) else {
        return;
    };
    for kept in servers.connections() {
        refresh_server_databases(servers.clone(), kept.url);
    }
}

/// Starts the OS file-type icon lookups; rows and tiles show the bundled icon
/// until an icon arrives, then redraw.
fn install_icons(local_sources: Vec<SourceId>) {
    // One redraw per burst of finished lookups.
    static QUEUED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    present::install_icons(local_sources, || {
        if !QUEUED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let queued = slint::invoke_from_event_loop(|| {
                QUEUED.store(false, std::sync::atomic::Ordering::SeqCst);
                present::refresh_icons();
            });
            if queued.is_err() {
                QUEUED.store(false, std::sync::atomic::Ordering::SeqCst);
            }
        }
    });
}

/// Opens the Settings window on `category` (the first when `None`), for Tools
/// ▸ Settings, the gear, Ctrl+, and the User menu.
fn open_settings_at(category: Option<SettingsCategory>) {
    if let Some(env) = SETTINGS.with(|s| s.borrow().clone()) {
        settings_app::open_at(&env, category);
    }
}

/// Opens the Settings window on Indexed folders with the add-folder wizard of
/// `server` open (Tools ▸ Add a folder…).
fn open_settings_add_folder(server: String) {
    if let Some(env) = SETTINGS.with(|s| s.borrow().clone()) {
        settings_app::open_add_folder(&env, server);
    }
}

/// Opens the Settings window at the Remap rules with a rule for `prefix` on
/// `server` half-filled.
fn open_settings_at_remap(server: String, prefix: String) {
    if let Some(env) = SETTINGS.with(|s| s.borrow().clone()) {
        settings_app::open_at_remap(&env, server, prefix);
    }
}

/// Opens the Settings window at the Web links with an own link for `prefix` on
/// `server` added (a folder row's "Add a web link for me…").
fn open_settings_at_web_links(server: String, prefix: String) {
    if let Some(env) = SETTINGS.with(|s| s.borrow().clone()) {
        settings_app::open_at_web_links(&env, server, prefix);
    }
}

/// Starts the storage threads; the answers are fed to the model on the UI thread.
fn spawn_storage(storage: Storage) -> Arc<StorageQueue> {
    Arc::new(StorageQueue::spawn_with_origin(
        storage,
        |events, origin| {
            let _ = slint::invoke_from_event_loop(move || {
                // an account's answer through a connection that was replaced,
                // removed or made a Guest meanwhile is of an account no longer there
                if let Some(origin) = origin {
                    let kept = APP.with(|app| {
                        app.borrow()
                            .as_ref()
                            .is_none_or(|app| app.servers.keeps_account(&origin))
                    });
                    if !kept {
                        return;
                    }
                }
                events.into_iter().for_each(dispatch);
            });
        },
    ))
}

/// Feeds `events` to the model on the UI thread, later.
fn deliver_later(events: Vec<SearchWindowEvent>) {
    let _ = slint::invoke_from_event_loop(move || events.into_iter().for_each(dispatch));
}

/// Queues a storage job. If it cannot run, the answers the model waits for
/// are delivered as failures, later on the UI thread.
fn submit(queue: &StorageQueue, job: StorageJob) {
    if let Err(events) = queue.submit(job) {
        deliver_later(events);
    }
}

/// The item at the Slint list position `i`.
fn nth<T: Clone>(list: &[T], i: i32) -> Option<T> {
    usize::try_from(i).ok().and_then(|i| list.get(i)).cloned()
}

/// The main window, while the app exists.
fn current_ui() -> Option<MainWindow> {
    APP.with(|app| app.borrow().as_ref().and_then(|a| a.ui.upgrade()))
}

/// Shows the OS's file menu for `paths` at `at`, in the window's logical
/// coordinates. It runs a modal loop, so it starts after the current event
/// (the popup of ours that asked for it has closed by then).
fn request_shell_menu(paths: Vec<PathBuf>, at: (f32, f32), extended: bool) {
    slint::Timer::single_shot(Duration::ZERO, move || {
        let Some(ui) = current_ui() else { return };
        let scale = ui.window().scale_factor();
        let request = ShellMenuRequest {
            paths: &paths,
            window: native_window_handle(ui.window()),
            at: ClientPoint {
                x: (at.0 * scale).round() as i32,
                y: (at.1 * scale).round() as i32,
            },
            extended,
        };
        let events = show_shell_menu(&NativePlatform::default(), &request);
        let error = events.into_iter().find_map(|event| match event {
            HostEvent::Error(message) => Some(message_text(&message)),
            _ => None,
        });
        ui.set_notice(error.unwrap_or_default().into());
    });
}

/// Where the OS file menu opens: at the right-click, else beside the
/// "Explorer menu" item of our popup (the layout is the window's `ctx-*` properties).
fn shell_menu_position(ui: &MainWindow, extended: bool) -> (f32, f32) {
    let anchor = APP.with(|app| {
        let mut app = app.borrow_mut();
        let app = app.as_mut()?;
        if extended {
            app.shell_anchor.take()
        } else {
            app.context_anchor
        }
    });
    anchor.unwrap_or_else(|| {
        let item = shown(|s| {
            s.context_actions
                .iter()
                .position(|a| *a == locate64_core::search_window::Action::ExplorerMenu)
        })
        .unwrap_or(0);
        (
            ui.get_ctx_x() + ui.get_ctx_estimate_width(),
            ui.get_ctx_y()
                + ui.get_ctx_estimate_padding()
                + ui.get_ctx_estimate_item_height() * item as f32,
        )
    })
}

/// Reads what the last render showed.
fn shown<R>(f: impl FnOnce(&Shown) -> R) -> R {
    APP.with(|app| f(&app.borrow().as_ref().expect("app is initialised").shown))
}

/// The Query field's cursor moved: tell the model and show its chip notice,
/// without rebuilding the rest of the window (a cursor move changes nothing else).
fn field_cursor_moved(ui: &MainWindow) {
    let text = ui.get_query_text();
    let chars = byte_to_char(text.as_str(), cursor_byte(ui));
    let users = ui.get_query_caret_is_users();
    let notice = APP.with(|app| {
        let mut app = app.borrow_mut();
        let app = app.as_mut().expect("app is initialised");
        // the User's caret, or one that moved by itself (Tab selecting all, a Query the program
        // rewrote): only the first brings Autocomplete back
        app.window.send(if users {
            SearchWindowEvent::CursorMoved(chars)
        } else {
            SearchWindowEvent::CursorSynced(chars)
        });
        app.query_sync.adopt(text.as_str(), chars);
        debug_assert!(
            app.window.drain_commands().is_empty(),
            "a cursor move emits no commands"
        );
        // a caret the User moved reopens Autocomplete in the model: the window shows what it says
        let view = app.window.view_window();
        app.shown.keys.suggestions = view.suggestions.clone();
        (view.chip_notice, view.suggestions)
    });
    let (notice, suggestions) = notice;
    ui.set_suggestions(locate64_gui::rows::strings(
        suggestions.iter().map(String::as_str),
    ));
    ui.set_chip_notice(notice.as_ref().map(message_text).unwrap_or_default().into());
}

/// Opens the menu bar once the key event in progress is done (a pointer event cannot nest in
/// it), after closing any popup menu that is open. `if_focused`: not when the window has lost
/// the keyboard by then (on X11 the Alt release of an Alt+Tab arrives before the focus loss).
fn open_menu_bar_later(ui: &slint::Weak<MainWindow>, if_focused: bool) {
    let ui = ui.clone();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(ui) = ui.upgrade() {
            if if_focused && !ui.invoke_window_focused() {
                return;
            }
            ui.invoke_close_popups();
            locate64_gui::input::open_menu_bar(ui.window());
        }
    });
}

/// Focus moved: a release of Alt no longer opens the menu bar.
fn interrupt_alt() {
    APP.with(|app| {
        if let Some(app) = app.borrow_mut().as_mut() {
            app.keyboard.interrupted();
        }
    });
}

/// Feeds one event to the model, renders, and executes the commands it emits.
/// Must run on the UI thread.
fn dispatch(event: SearchWindowEvent) {
    dispatch_with(event, false);
}

/// Server events that wait for the UI thread.
static INBOX: std::sync::LazyLock<Inbox> = std::sync::LazyLock::new(Inbox::default);

/// How long the first Server event that waits holds back the UI thread's look at the `INBOX`,
/// when the last look was within that time.
const INBOX_PACE: Duration = Duration::from_millis(60);

thread_local! {
    /// The tiles a row of the Thumbnails grid holds, as last told to the model (0: not yet).
    static GRID_COLUMNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// When the UI thread last looked at the `INBOX`.
    static LAST_DRAIN: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// Dispatches what waits in the `INBOX`. UI thread.
fn drain_inbox() {
    LAST_DRAIN.with(|last| last.set(Some(std::time::Instant::now())));
    for event in INBOX.take() {
        dispatch(event);
    }
}

/// Like `dispatch`, for events the Query field itself reports: the field
/// already holds the newest text and cursor, so they are not written back.
fn dispatch_from_field(event: SearchWindowEvent) {
    dispatch_with(event, true);
}

fn dispatch_with(event: SearchWindowEvent, from_field: bool) {
    let tick = matches!(event, SearchWindowEvent::WorkTick);
    let Step {
        commands,
        searcher,
        servers,
        actions,
        checks,
        storage,
        rendered,
        preview_changed,
    } = APP.with(|app| {
        let mut app = app.borrow_mut();
        let app = app.as_mut().expect("app is initialised");
        app.window.send(event);
        if tick && !app.window.work_changed_view() {
            // a slice of work that left the view as it was: nothing to draw
            return Step {
                commands: app.window.drain_commands(),
                searcher: app.searcher.clone(),
                servers: app.servers.clone(),
                actions: app.actions.clone(),
                checks: app.checks.clone(),
                storage: app.storage.clone(),
                rendered: None,
                preview_changed: false,
            };
        }
        let mut view = app.window.view_window();
        let mut now = Shown::of(&view);
        let chips_changed = now.chips != app.shown.chips;
        let focus_hit_moved = now.focused != app.shown.focused;
        let history_opened = now.keys.history.is_some() && app.shown.keys.history.is_none();
        let focused_row = view.focused_row;
        // The rows held are shared by the list, the grid and later width changes.
        now.rows = Rc::new(RowWindow::new(
            view.rows_start,
            view.row_count,
            std::mem::take(&mut view.rows),
        ));
        app.shown = now.clone();
        // the list or grid that is shown comes up and reports where it is
        app.scroll
            .show_tiles(view.view_mode == locate64_core::search_window::ViewMode::Thumbnails);
        app.scroll.query_is(&view.query);
        let grid_to_top = app.scroll.searches_begun(view.searches_begun);
        let scroll_to = app.scroll.follow(view.scroll_top).or_else(|| {
            focused_row
                .filter(|_| focus_hit_moved)
                .and_then(|row| app.scroll.reveal(row))
        });
        let effects = Effects {
            focus: app.focus.to_apply(view.focus),
            scroll_to,
            grid_to_top,
            reveal_tile: focused_row.filter(|_| focus_hit_moved),
            menu: app.context_menu.apply(view.context_menu_open),
            menu_row: focused_row,
            highlight: view.history_highlight,
            reveal_highlight: app.keyboard.highlight_to_reveal(view.history_highlight),
            history_opened,
        };
        let push = if from_field {
            app.query_sync.adopt(&view.query, view.cursor);
            None
        } else {
            app.query_sync.push(&view.query, view.cursor)
        };
        let preview_changed = match &view.preview_target {
            Some(row) => {
                let shown = (row.key(), target_of(row));
                if app.preview_shown.as_ref() == Some(&shown) {
                    false
                } else {
                    app.preview.submit(PreviewJob {
                        key: shown.0.clone(),
                        target: shown.1.clone(),
                    });
                    app.preview_shown = Some(shown);
                    true
                }
            }
            None => {
                if app.preview_shown.take().is_some() {
                    app.preview.clear();
                }
                false
            }
        };
        let rendered = app.ui.upgrade().map(|ui| Rendered {
            ui,
            view,
            shown: now,
            push,
            chips_changed,
            effects,
        });
        Step {
            commands: app.window.drain_commands(),
            searcher: app.searcher.clone(),
            servers: app.servers.clone(),
            actions: app.actions.clone(),
            checks: app.checks.clone(),
            storage: app.storage.clone(),
            rendered,
            preview_changed,
        }
    });
    // Rendering runs outside the borrow: setting properties can call back.
    if let Some(Rendered {
        ui,
        view,
        shown,
        push,
        chips_changed,
        effects,
    }) = rendered
    {
        present::render(&ui, view, &shown, push, chips_changed, effects.highlight);
        ask_for_visible_tile_thumbnails(&ui);
        stop_app::dismiss_if_over(&shown.sidebar);
        apply_effects(&ui, effects);
        if preview_changed {
            // The new Hit's content is loading: show none of the last one's.
            present::show_preview_content(&ui, None);
        }
    }
    for command in commands {
        match command {
            SearchWindowCommand::ScheduleWork {} => {
                // after the input waiting: the model works in slices between events
                slint::Timer::single_shot(Duration::ZERO, || dispatch(SearchWindowEvent::WorkTick));
            }
            SearchWindowCommand::ScheduleDebounce {
                generation,
                delay_ms,
            } => {
                searcher.supersede_before(generation);
                slint::Timer::single_shot(Duration::from_millis(delay_ms.into()), move || {
                    dispatch(SearchWindowEvent::DebounceElapsed { generation });
                });
            }
            SearchWindowCommand::RunLocalSearch {
                generation,
                source,
                parsed,
                order,
                ..
            } => {
                let searcher = searcher.clone();
                searcher.supersede_before(generation);
                std::thread::spawn(move || {
                    let events = searcher.run(generation, &source, &parsed, order);
                    if !events.is_empty() {
                        let _ = slint::invoke_from_event_loop(move || {
                            events.into_iter().for_each(dispatch);
                        });
                    }
                });
            }
            SearchWindowCommand::ScheduleServerPause {
                generation,
                delay_ms,
            } => {
                slint::Timer::single_shot(Duration::from_millis(delay_ms.into()), move || {
                    dispatch(SearchWindowEvent::ServerPauseElapsed { generation });
                });
            }
            SearchWindowCommand::StartServerSearch {
                generation,
                source,
                query,
                order,
                time_zone,
            } => {
                let servers = servers.clone();
                std::thread::spawn(move || {
                    servers.run(
                        generation,
                        &source,
                        &query,
                        order,
                        time_zone.as_deref(),
                        &mut |event| {
                            // batches that wait for the UI thread are one batch when it comes
                            if INBOX.push(event) {
                                // Not at once: what arrives in the next moments is shown with
                                // it, so a fast stream costs the UI thread a few updates a
                                // second, not one per batch.
                                let _ = slint::invoke_from_event_loop(|| {
                                    let wait = locate64_gui::inbox::wait_before_drain(
                                        LAST_DRAIN.with(|last| last.get()),
                                        std::time::Instant::now(),
                                        INBOX_PACE,
                                    );
                                    if wait.is_zero() {
                                        // the first answer after a quiet time is shown at once
                                        drain_inbox();
                                    } else {
                                        slint::Timer::single_shot(wait, drain_inbox);
                                    }
                                });
                            }
                        },
                    );
                });
            }
            SearchWindowCommand::CancelServerSearch { generation, source } => {
                servers.cancel(generation, &source);
            }
            SearchWindowCommand::CheckPathsExist { batch, paths } => {
                // Probing can hang on a dead mount: a thread of its own
                // answers with `PathsChecked`, never the UI or action thread.
                checks.check(batch, paths);
            }
            command @ (SearchWindowCommand::Open { .. }
            | SearchWindowCommand::OpenFolder { .. }
            | SearchWindowCommand::OpenWith { .. }
            | SearchWindowCommand::CopyAsFile { .. }
            | SearchWindowCommand::OpenUrl { .. }
            | SearchWindowCommand::CopyToClipboard { .. }) => {
                // Platform calls can block (D-Bus, a stale network mount), so
                // the action worker runs them off the UI thread, in order.
                let _ = actions.send(WorkerMsg::Command(Box::new(command)));
            }
            SearchWindowCommand::DragOut { targets } => {
                // An OS drag must start on the UI thread, inside the pointer
                // handler that began the gesture (the platform needs the
                // triggering event), so it is not routed to the action
                // worker. Only Windows can start one so far (see
                // desktop-integration/07); the model only emits this when
                // `can_drag_out` is true.
                let paths: Vec<PathBuf> = targets.iter().map(|t| PathBuf::from(&t.path)).collect();
                for event in locate64_gui::desktop::drag_out(&NativePlatform::default(), &paths) {
                    if let (HostEvent::Error(message), Some(ui)) = (event, current_ui()) {
                        ui.set_notice(message_text(&message).into());
                    }
                }
            }
            SearchWindowCommand::ShellMenu { targets, extended } => {
                // The OS menu is a modal loop on the UI thread; the platform
                // runs it with the position the model's request came from.
                if let Some(ui) = current_ui() {
                    let paths: Vec<PathBuf> =
                        targets.iter().map(|t| PathBuf::from(&t.path)).collect();
                    request_shell_menu(paths, shell_menu_position(&ui, extended), extended);
                }
            }
            SearchWindowCommand::AddWebLink {
                server,
                published_path,
            } => {
                open_settings_at_web_links(server, published_path);
            }
            SearchWindowCommand::CopyHitLinks { links } => {
                // Asking each Server for its Public URL is a network call: off
                // the UI thread; the copy then goes through the action worker.
                let servers = servers.clone();
                let actions = actions.clone();
                std::thread::spawn(move || {
                    // A copy a newer one overtook is dropped, not copied late.
                    static ORDER: locate64_gui::server::CopyOrder =
                        locate64_gui::server::CopyOrder::new();
                    if let Some(text) = ORDER.run(|| servers.hit_links_text(&links)) {
                        let command = SearchWindowCommand::CopyToClipboard { text };
                        let _ = actions.send(WorkerMsg::Command(Box::new(command)));
                    }
                });
            }
            SearchWindowCommand::Download { .. } | SearchWindowCommand::CopyLink { .. } => {}
            SearchWindowCommand::OpenAddFolder { server } => open_settings_add_folder(server),
            SearchWindowCommand::StartUpdate { source } => {
                if let Some(service) = locate64_gui::update_host::service() {
                    // A Server's Update is an HTTP call: off the UI thread.
                    std::thread::spawn(move || service.start_source(&source));
                }
            }
            SearchWindowCommand::StopUpdate { source } => {
                if let Some(service) = locate64_gui::update_host::service() {
                    std::thread::spawn(move || service.stop_source(&source));
                }
            }
            SearchWindowCommand::SyncNow { source } => {
                // The service starts the sync on a thread of its own, or
                // lets the running one run once more. With no service for
                // the Source the row says the sync failed.
                let services = locate64_gui::sync_host::services();
                if let Some(event) = locate64_gui::sync_host::sync_now_or_failed(&services, &source)
                {
                    // after this render, not inside it
                    let _ = slint::invoke_from_event_loop(move || dispatch(event));
                }
            }
            SearchWindowCommand::NotifyUpdate {
                source,
                server,
                outcome,
            } => {
                if let Some(service) = locate64_gui::update_host::service() {
                    service.notify_source(&source, server.as_deref(), outcome);
                }
            }
            // Web-only commands (search-window/17 renders them in the browser);
            // the native GUI never receives them, as its Platform is not web.
            // Native syncs run by themselves (`SyncService`, export-sync/09);
            // the sidebar ⋯ "Sync now" is `SyncNow`, handled above.
            SearchWindowCommand::EstimateStorage { .. }
            | SearchWindowCommand::LookUpExportSize { .. }
            | SearchWindowCommand::SyncSource { .. }
            | SearchWindowCommand::CancelSync { .. }
            | SearchWindowCommand::DiscardSyncedIndex { .. }
            | SearchWindowCommand::PersistSearchLocally { .. }
            | SearchWindowCommand::SignInForHitLink {}
            | SearchWindowCommand::SetLanguage { .. } => {}
            SearchWindowCommand::OpenSettings { category } => open_settings_at(category),
            SearchWindowCommand::UserMenuAction { item, server } => {
                match user_menu_action(item, server.as_deref()) {
                    UserMenuResult::OpenSettings => {
                        open_settings_at(Some(SettingsCategory::Account))
                    }
                    UserMenuResult::Job(job) => {
                        submit(&storage, job);
                    }
                    UserMenuResult::Nothing => {}
                }
            }
            SearchWindowCommand::ScheduleHistoryPause {
                generation,
                delay_ms,
            } => {
                slint::Timer::single_shot(Duration::from_millis(delay_ms.into()), move || {
                    dispatch(SearchWindowEvent::HistoryPauseElapsed { generation });
                });
            }
            // The whole History list is stored (`StoreHistory`), also after a lowered limit;
            // `AppendHistory` is ignored here, as on the web: only `StoreHistory` writes.
            SearchWindowCommand::AppendHistory { .. } => {}
            command @ SearchWindowCommand::StoreHistory { .. } => {
                if let Some(job) = job_for(&command) {
                    submit(&storage, job);
                }
            }
            // Every SaveSearch is answered with SaveSearchStored or SaveSearchFailed.
            command @ (SearchWindowCommand::SaveSearch { .. }
            | SearchWindowCommand::LoadViewSettings { .. }
            | SearchWindowCommand::LoadAccountSavedSearches { .. }
            | SearchWindowCommand::PersistViewSettings { .. }) => {
                if let Some(job) = job_for(&command) {
                    submit(&storage, job);
                }
            }
        }
    }
}

/// Local search window over the Databases in the config.
#[derive(Parser)]
#[command(name = "locate64-gui", version)]
struct Args {
    /// Config file (default: <config dir>/locate64/config.toml)
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Directory holding the Index files (default: <data dir>/locate64)
    #[arg(long, value_name = "DIR")]
    data_dir: Option<PathBuf>,
    /// Show debug events (twice: trace, with the dependencies' own)
    #[arg(short = 'v', long, action = clap::ArgAction::Count, conflicts_with = "quiet")]
    verbose: u8,
    /// Show only warnings and errors
    #[arg(short = 'q', long)]
    quiet: bool,
    /// Make this program the handler of locate64:// links for the current
    /// user, then exit
    #[arg(long, conflicts_with_all = ["unregister_protocol", "link"])]
    register_protocol: bool,
    /// Remove the locate64:// link handler of the current user, then exit
    #[arg(long, conflicts_with = "link")]
    unregister_protocol: bool,
    /// A locate64:// link to handle (the OS passes it when one is clicked)
    #[arg(value_name = "LINK")]
    link: Option<String>,
}

/// `--register-protocol` / `--unregister-protocol`: do it and say how it went.
fn change_protocol_registration(register: bool) -> std::process::ExitCode {
    let platform = NativePlatform::default();
    let result = if register {
        locate64_gui::protocol::this_program()
            .map_err(|_| PlatformError::Failed)
            .and_then(|exe| platform.register_protocol(&exe))
    } else {
        platform.unregister_protocol()
    };
    match result {
        Ok(()) => {
            println!(
                "locate64:// links {}",
                if register {
                    "registered"
                } else {
                    "unregistered"
                }
            );
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            tracing::error!("could not change the locate64:// registration: {e:?}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// What this launch is, as far as the single-instance guard can tell.
#[cfg(unix)]
enum Instance {
    /// The first launch: the guard's listener is up.
    Primary,
    /// Another instance took the link: exit.
    Forwarded,
    /// The guard could not be set up (no runtime directory): run alone.
    Unguarded,
    /// Another instance holds the lock but did not take the link: do not
    /// start a second GUI.
    Refused(String),
}

thread_local! {
    /// Keeps the timer that refreshes the "last synced" ages alive.
    static SYNC_TICK: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
}

/// The sync coordinators of the signed-in Servers that have Databases marked
/// for syncing (also one that is down at start-up): their stored Synced
/// indexes show their age on the Sources' rows, and those marked "sync
/// automatically" of a reachable Server sync now (export-sync/09, 13).
fn start_sync_hosts(
    config: &Config,
    servers: &ServerSearcher,
    searcher: &Arc<LocalSearcher>,
    storage: Option<&locate64_core::SyncedStorage>,
    transport: Arc<HttpTransport>,
) {
    use locate64_gui::sync_host::{SyncStart, start_sync_services};
    let Some(storage) = storage else {
        return;
    };
    let services = start_sync_services(SyncStart {
        config,
        servers,
        searcher,
        storage,
        transport,
        sink: Arc::new(|event| {
            let _ = slint::invoke_from_event_loop(move || dispatch(event));
        }),
        clock: None,
        runner: None,
    });
    // "last synced" ages grow while the window stays open
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(60),
        move || {
            for service in locate64_gui::sync_host::services().iter() {
                service.restored_events().into_iter().for_each(dispatch);
            }
        },
    );
    SYNC_TICK.with(|t| *t.borrow_mut() = Some(timer));
    locate64_gui::sync_host::install(Arc::new(services));
}

/// Starts the host that runs local Updates as `locate64 update` processes,
/// watches them and the Servers' event streams, and feeds both windows.
fn start_update_service(
    config_path: &std::path::Path,
    data_dir: &std::path::Path,
    servers: &Arc<ServerSearcher>,
    searcher: Arc<LocalSearcher>,
    transport: Arc<HttpTransport>,
) {
    use locate64_gui::update_host::{
        Announcement, DesktopNotifier, ExeRunner, UpdateHost, UpdateService, install,
    };
    let Ok(gui_exe) = std::env::current_exe() else {
        return;
    };
    let runtime_dir = locate64_core::default_runtime_dir(data_dir);
    let host = UpdateHost::new(
        Box::new(ExeRunner::new(
            ExeRunner::cli_next_to(&gui_exe),
            config_path.to_path_buf(),
            data_dir.to_path_buf(),
        )),
        runtime_dir,
        data_dir.to_path_buf(),
        Box::new(std::time::SystemTime::now),
    );
    let watched = searcher.clone();
    let links = update_links(servers);
    let for_sink = servers.clone();
    let sink = Box::new(move |news: Vec<Announcement>| {
        // "Index updated" starts the sync of a Database marked to sync by itself
        for n in &news {
            if let Announcement::IndexUpdated { server, database } = n {
                for sync in locate64_gui::sync_host::services()
                    .iter()
                    .filter(|s| s.serves(server))
                {
                    sync.index_updated(database);
                }
            }
        }
        // the searcher opens a replaced local Index before the model searches it
        for n in &news {
            if let Some(database) = n.replaced_local_index() {
                searcher.reopen_if_changed(&SourceId::new(database));
            }
        }
        // A Server's Databases changed, events were missed, or a Server that
        // was down at start-up answers: its Sources are read again, off the
        // stream's thread, and the sidebar gets the list as it is now.
        for n in &news {
            let server = match n {
                Announcement::ConfigChanged {
                    server,
                    part: locate64_core::settings_window::ServerConfigPart::Databases,
                    ..
                }
                | Announcement::Resync { server, .. } => server.clone(),
                Announcement::Answered { server } if for_sink.is_unreachable(server) => {
                    server.clone()
                }
                _ => continue,
            };
            refresh_server_databases(for_sink.clone(), server);
        }
        // a Server that answered: its Sources are reachable again
        let targets = for_sink.update_targets();
        let health: Vec<_> = news.iter().map(|n| n.health_events(&targets)).collect();
        let _ = slint::invoke_from_event_loop(move || {
            // what the window shows now, before any of this renders it again
            let health: Vec<_> = health
                .into_iter()
                .map(|h| shown(|s| locate64_gui::views::needed_health_events(h, &s.sidebar)))
                .collect();
            for (n, health) in news.iter().zip(health) {
                for event in n.search_events().into_iter().chain(health) {
                    dispatch(event);
                }
                for event in n.settings_events() {
                    settings_app::deliver_update_event(event);
                }
            }
        });
    });
    let service = Arc::new(
        UpdateService::new(
            host,
            Box::new(DesktopNotifier),
            transport,
            links,
            servers.update_targets(),
            sink,
        )
        .with_local_index_watch(Arc::new(move || {
            watched
                .reopen_changed()
                .into_iter()
                .map(|id| id.as_str().to_string())
                .collect()
        })),
    );
    install(service.clone());
    service.spawn_watchers();
}

/// Becomes the one instance, or hands the link to the running one. The
/// listener starts at once, so later launches never wait for the window;
/// what it receives goes to `received` until the window is ready for it.
#[cfg(unix)]
fn single_instance(link: &str, received: mpsc::Sender<String>) -> Instance {
    use locate64_gui::single_instance::{AcquireError, Launch, acquire, runtime_dir};
    let dir = match runtime_dir() {
        Ok(dir) => dir,
        Err(e) => {
            tracing::error!("no single-instance guard: {e}");
            return Instance::Unguarded;
        }
    };
    match acquire(&dir, link) {
        Ok(Launch::Primary(primary)) => {
            primary.listen(move |text| {
                let _ = received.send(text);
            });
            Instance::Primary
        }
        Ok(Launch::Forwarded) => Instance::Forwarded,
        Err(AcquireError::Setup(e)) => {
            tracing::error!("no single-instance guard: {e}");
            Instance::Unguarded
        }
        Err(e @ AcquireError::Forward(_)) => Instance::Refused(e.to_string()),
    }
}

/// Where the config and the data live.
struct Paths {
    data_dir: PathBuf,
    config_dir: PathBuf,
    config_path: PathBuf,
}

fn load(args: Args) -> Result<(Paths, StartupConfig), String> {
    let config_path = args
        .config
        .or_else(locate64_core::default_config_path)
        .ok_or("cannot determine the config directory; use --config")?;
    let data_dir = args
        .data_dir
        .or_else(locate64_core::default_data_dir)
        .ok_or("cannot determine the data directory; use --data-dir")?;
    let config_dir = config_path
        .parent()
        .map(PathBuf::from)
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("."));
    let startup = startup_config(&config_path);
    Ok((
        Paths {
            data_dir,
            config_dir,
            config_path,
        },
        startup,
    ))
}

/// Makes Settings reachable from the gear: it opens on the config file, or
/// says why it cannot.
fn install_settings(ui: &MainWindow, paths: &Paths, secrets: Arc<SecretStore>) {
    let notify_ui = ui.as_weak();
    let env = Rc::new(settings_app::Environment {
        config_path: paths.config_path.clone(),
        data_dir: paths.data_dir.clone(),
        config_dir: paths.config_dir.clone(),
        secrets,
        notify: Rc::new(move |message| {
            if let Some(ui) = notify_ui.upgrade() {
                ui.set_notice(message.into());
            }
        }),
        // the History file is cleared: the search window forgets its copy of History too
        history_cleared: Rc::new(|| dispatch(SearchWindowEvent::HistoryLoaded(Vec::new()))),
        // a config write set the History limit: the search window takes it at once
        history_limit_changed: Rc::new(|limit| {
            dispatch(SearchWindowEvent::HistoryLimitChanged(limit))
        }),
        // a config write: Remap rules, language, thumbnail settings, local Databases
        // and Databases marked synced are followed
        config_written: {
            let path = paths.config_path.clone();
            Rc::new(move || config_file_changed(&path))
        },
        main: ui.as_weak(),
    });
    SETTINGS.with(|s| *s.borrow_mut() = Some(env));
    ui.on_open_settings(|| open_settings_at(None));
}

/// The main window for a config that did not load: the message, Settings
/// when it can open the file, otherwise a button to open the file.
fn show_unloaded(
    ui: &MainWindow,
    paths: &Paths,
    secrets: Arc<SecretStore>,
    message: String,
    settings_can_open: bool,
) {
    tracing::error!("{message}");
    let config_text = std::fs::read_to_string(&paths.config_path).unwrap_or_default();
    appearance_app::start(ui, config_text);
    install_settings(ui, paths, secrets);
    let config_path = paths.config_path.clone();
    ui.on_open_config_file(move || {
        let platform = NativePlatform::default();
        if let Err(e) = platform.open(std::slice::from_ref(&config_path)) {
            tracing::error!("cannot open {}: {e:?}", config_path.display());
        }
    });
    ui.set_show_open_config(!settings_can_open);
    ui.set_show_message(true);
    ui.set_message(message.into());
}

fn main() -> Result<std::process::ExitCode, slint::PlatformError> {
    #[cfg(windows)]
    locate64_gui::console::attach_parent();
    locate64_client::install_default_crypto_provider();
    let args = Args::parse();
    // a bad LOCATE64_LOG is ignored with a warning, never a refusal to start
    locate64_gui::logging::init(
        locate64_gui::logging::Verbosity {
            verbose: args.verbose,
            quiet: args.quiet,
        },
        locate64_gui::logging::configured_from_env().as_deref(),
    );
    if args.register_protocol || args.unregister_protocol {
        return Ok(change_protocol_registration(args.register_protocol));
    }
    let link = args.link.clone().unwrap_or_default();
    // TODO(desktop-integration/09): Windows (named pipe) has no single-instance
    // guard yet; macOS has the socket guard but not the Apple Event.
    let (received_tx, received_rx) = mpsc::channel::<String>();
    #[cfg(unix)]
    match single_instance(&link, received_tx) {
        Instance::Primary | Instance::Unguarded => {}
        Instance::Forwarded => return Ok(std::process::ExitCode::SUCCESS),
        Instance::Refused(why) => {
            tracing::error!("{why}");
            return Ok(std::process::ExitCode::FAILURE);
        }
    }
    #[cfg(not(unix))]
    drop(received_tx);
    // before the first window, which the desktop names by it
    #[cfg(target_os = "linux")]
    locate64_gui::appimage_entry::install_for_this_process();
    let ui = MainWindow::new()?;
    locate64_gui::app_icon::set_app_id();
    appearance_app::start_mono_font(&ui);
    // Links the guard received since launch, and the later ones. They run on
    // the UI thread once the loop starts, by when the link worker is up; with
    // no worker (the config did not load) the window just comes forward.
    let link_ui = ui.as_weak();
    std::thread::spawn(move || {
        for text in received_rx {
            let link_ui = link_ui.clone();
            let _ = slint::invoke_from_event_loop(move || link_app::handle(text, &link_ui));
        }
    });
    // where the main window's size is remembered, once the config directory is known
    let mut remembered_in: Option<PathBuf> = None;
    let config_origin = Origin::of(args.config.is_some(), "--config");
    let data_dir_origin = Origin::of(args.data_dir.is_some(), "--data-dir");
    match load(args) {
        Ok((paths, startup)) => {
            locate64_gui::logging::log_startup(
                &paths.config_path,
                config_origin,
                &paths.data_dir,
                data_dir_origin,
                match &startup {
                    StartupConfig::Loaded(config) => Some(config),
                    _ => None,
                },
            );
            let secrets = Arc::new(SecretStore::new(
                paths.config_dir.clone(),
                system_keychain(),
            ));
            let config = match startup {
                StartupConfig::Loaded(config) => config,
                // First run: an empty config; the first change in Settings creates the file.
                StartupConfig::Missing => Config::parse("").expect("an empty config is valid"),
                StartupConfig::Invalid(message) => {
                    show_unloaded(&ui, &paths, secrets, message, true);
                    leave_terminal();
                    ui.run()?;
                    return Ok(std::process::ExitCode::SUCCESS);
                }
                StartupConfig::Unparseable(message) => {
                    show_unloaded(&ui, &paths, secrets, message, false);
                    leave_terminal();
                    ui.run()?;
                    return Ok(std::process::ExitCode::SUCCESS);
                }
            };
            let Paths {
                data_dir,
                config_dir,
                config_path,
            } = paths;
            // the size before the window shows; the cap to the monitor once the loop runs
            locate64_gui::window_size::MAIN_WINDOW.place(
                &ui,
                locate64_gui::window_bounds!(ui),
                &config_dir,
            );
            remembered_in = Some(config_dir.clone());
            // Linux has no installer: offer the link registration and a schedule once.
            if link.is_empty() {
                first_run_app::start(
                    first_run_app::Profile {
                        config_dir: config_dir.clone(),
                        config_path: config_path.clone(),
                        data_dir: data_dir.clone(),
                    },
                    &ui,
                );
            }
            // The system zone by name: the model sends it with Server searches
            // and narrows in it. Local searches use the zone the model reads
            // from that name (UTC when the system zone has none), so every
            // way of answering a Query agrees (ADR 0013).
            let time_zone = locate64_core::QueryZone::system()
                .name()
                .map(str::to_string);
            let query_zone = time_zone
                .as_deref()
                .and_then(locate64_core::QueryZone::from_name)
                .unwrap_or(locate64_core::QueryZone::UTC);
            let searcher = Arc::new(LocalSearcher::open(&data_dir, &config).in_zone(query_zone));
            // one transport for the searcher, the sync services and the update
            // watchers: a TLS pin changed in the config reaches all of them
            let transport = Arc::new(HttpTransport::for_config(&config));
            let servers = Arc::new(ServerSearcher::discover(
                &config,
                &*secrets,
                Box::new(transport.clone()),
            ));
            let sync_storage =
                locate64_core::default_sync_dir().map(locate64_core::SyncedStorage::new);
            let sources: Vec<Source> = searcher
                .sources()
                .into_iter()
                .chain(servers.sources())
                .collect();
            let config_text = std::fs::read_to_string(&config_path).unwrap_or_default();
            let native = NativePlatform::default();
            let history_limit = history_limit_from_text(&config_text);
            let (live_config, remap_events) =
                LiveConfig::start(&config_text, native_locale().as_deref());
            let mut window = SearchWindow::new(
                sources,
                Platform {
                    macos: MACOS,
                    // The Wayland data-control probe behind `can_copy_files`
                    // runs once, here at startup.
                    can_copy_files: native.can_copy_files(),
                    can_drag_out: native.can_drag_out(),
                    can_shell_menu: native.has_shell_context_menu(),
                    language: live_config.language(),
                    time_zone,
                    history_limit: Some(history_limit),
                    ..Platform::default()
                },
            );
            // slices of work (ordering a million rows, say) last a few milliseconds each
            let started = std::time::Instant::now();
            window.set_clock(move || started.elapsed().as_secs_f64() * 1000.0);
            // A Server that did not answer shows as unreachable, with its Synced Databases
            for event in servers.unreachable_events() {
                window.send(event);
            }
            for event in remap_events {
                window.send(event);
            }
            install_icons(searcher.source_ids());
            start_sync_hosts(
                &config,
                &servers,
                &searcher,
                sync_storage.as_ref(),
                transport.clone(),
            );
            FOLLOW.with(|f| {
                *f.borrow_mut() = Some(ServerFollow {
                    secrets: secrets.clone(),
                    transport: transport.clone(),
                    sync_storage,
                });
            });
            start_update_service(
                &config_path,
                &data_dir,
                &servers,
                searcher.clone(),
                transport,
            );
            let history = HistoryFile::in_dir(&config_dir);
            let stored_history = history.load();
            let storage = Storage::new(&config_dir, servers.clone());
            let startup_jobs = storage.startup_jobs();
            let storage_tx = spawn_storage(storage);
            let media = Arc::new(media_executor(
                live_config.thumbnails().clone(),
                locate64_core::default_thumbnail_cache_dir()
                    .unwrap_or_else(|| std::env::temp_dir().join("locate64-thumbnails")),
            ));
            LIVE.with(|live| *live.borrow_mut() = Some((live_config, media.clone())));
            // a hand edit of the config file (Settings' own writes come through
            // `config_written`)
            std::thread::spawn({
                let (path, text) = (config_path.clone(), config_text.clone());
                move || {
                    let file = path.clone();
                    watch(
                        ConfigPoller::new(path, text),
                        Duration::from_secs(1),
                        || true,
                        |_| {
                            let file = file.clone();
                            let _ =
                                slint::invoke_from_event_loop(move || config_file_changed(&file));
                        },
                    )
                }
            });
            let tile_thumbs = spawn_tile_thumbnails(servers.clone(), media.clone());
            let preview = spawn_preview_loader(servers.clone(), media);
            APP.with(|app| {
                *app.borrow_mut() = Some(App {
                    window,
                    searcher,
                    servers,
                    actions: worker::spawn(ui.as_weak()),
                    checks: Rc::new(Checks::spawn(ExistenceChecker::native(), |event| {
                        let _ = slint::invoke_from_event_loop(move || dispatch(event));
                    })),
                    ui: ui.as_weak(),
                    shown: Shown::default(),
                    query_sync: QuerySync::default(),
                    storage: storage_tx.clone(),
                    keyboard: Keyboard::new(MACOS).with_drawn_menu_bar(!cfg!(any(
                        target_os = "windows",
                        target_os = "macos"
                    ))),
                    focus: FocusSync::default(),
                    scroll: ScrollSync::default(),
                    context_menu: ContextMenuSync::default(),
                    context_anchor: None,
                    shell_anchor: None,
                    preview_shown: None,
                    preview,
                    tile_thumbs,
                })
            });
            ui.on_source_toggled(|source, checked| {
                dispatch(SearchWindowEvent::SourceToggled {
                    source: SourceId::new(source.as_str()),
                    checked,
                })
            });
            appearance_app::start(&ui, config_text.clone());
            // Servers added in Settings appear in the sidebar after a restart.
            install_settings(
                &ui,
                &Paths {
                    data_dir: data_dir.clone(),
                    config_dir: config_dir.clone(),
                    config_path: config_path.clone(),
                },
                secrets,
            );
            link_app::start(ui.as_weak(), config_path.clone());
            if !link.is_empty() {
                link_app::handle(link, &ui.as_weak());
            }
            ui.set_row_height(ROW_HEIGHT_PX);
            ui.on_sidebar_toggled(|| dispatch(SearchWindowEvent::SidebarToggled));
            let query_ui = ui.as_weak();
            ui.on_query_edited(move |text| {
                if let Some(ui) = query_ui.upgrade() {
                    ui.set_notice("".into());
                }
                dispatch_from_field(SearchWindowEvent::QueryChanged(text.into()));
                // The model's cursor is stale after an edit: take the field's.
                if let Some(ui) = query_ui.upgrade() {
                    field_cursor_moved(&ui);
                }
            });
            let cursor_ui = ui.as_weak();
            ui.on_query_cursor_moved(move |_| {
                if let Some(ui) = cursor_ui.upgrade() {
                    field_cursor_moved(&ui);
                }
            });
            present::set_dragged_widths(locate64_gui::column_widths::load(&config_dir));
            ui.on_column_dragged(|i, width| {
                if let Some(ui) = current_ui() {
                    present::column_dragged(&ui, i, width);
                }
            });
            ui.on_column_width_reset(|i| {
                if let Some(ui) = current_ui() {
                    present::column_width_reset(&ui, i);
                }
            });
            let widths_dir = config_dir.clone();
            ui.on_column_drag_done(move || {
                let widths = present::dragged_widths();
                if let Err(e) = locate64_gui::column_widths::store(&widths_dir, &widths) {
                    tracing::warn!("cannot remember the column widths: {e}");
                }
            });
            ui.on_header_clicked(|i| {
                if let Some(column) = shown(|s| at(&s.columns, i)) {
                    dispatch(SearchWindowEvent::ColumnClicked(column));
                }
            });
            ui.on_column_removed(|i| {
                if let Some(column) = shown(|s| at(&s.columns, i)) {
                    dispatch(SearchWindowEvent::ColumnRemoved(column));
                }
            });
            ui.on_column_added(|i| {
                if let Some(column) = shown(|s| at(&s.addable, i)) {
                    dispatch(SearchWindowEvent::ColumnAdded(column));
                }
            });
            ui.on_sort_reset(|| dispatch(SearchWindowEvent::SortReset));
            ui.on_chip_clicked(|name| {
                if let Some(cell) = shown(|s| s.chip(name.as_str()).cloned()) {
                    dispatch(chip_toggle_event(&cell));
                }
            });
            ui.on_chip_submitted(|name, value| {
                if let Some(chip) = chip_by_name(name.as_str()) {
                    dispatch(SearchWindowEvent::ChipSet {
                        chip,
                        value: value.into(),
                    });
                }
            });
            ui.on_chip_cleared(|name| {
                if let Some(chip) = chip_by_name(name.as_str()) {
                    dispatch(SearchWindowEvent::ChipCleared(chip));
                }
            });
            ui.on_filter_added(|name| {
                if let Some(chip) = chip_by_name(name.as_str()) {
                    dispatch(SearchWindowEvent::FilterChipAdded(chip));
                }
            });
            ui.on_row_clicked(|source, path, command, shift| {
                dispatch(SearchWindowEvent::HitClicked {
                    hit: hit_key(&source, &path),
                    modifier: click_modifier(command, shift),
                });
            });
            // A double-click opens the Hit with the system's default
            // application, as Enter does: it becomes the only selection
            // first, whatever a held Ctrl or Shift did to the two clicks.
            ui.on_row_double_clicked(|source, path| {
                use locate64_core::search_window::{Action, ClickModifier};
                dispatch(SearchWindowEvent::HitClicked {
                    hit: hit_key(&source, &path),
                    modifier: ClickModifier::Plain,
                });
                dispatch(SearchWindowEvent::ActionInvoked(Action::Open));
            });
            ui.on_row_context(|source, path, x, y, shift| {
                APP.with(|app| {
                    if let Some(app) = app.borrow_mut().as_mut() {
                        app.context_anchor = Some((x, y));
                        app.shell_anchor = shift.then_some((x, y));
                    }
                });
                let hit = hit_key(&source, &path);
                // Shift+right-click: the OS file menu at once, where there is one.
                dispatch(if shift {
                    SearchWindowEvent::ExplorerMenuRequested { hit }
                } else {
                    SearchWindowEvent::ContextMenuRequested { hit }
                });
                // Used or not, it belongs to this click only.
                APP.with(|app| {
                    if let Some(app) = app.borrow_mut().as_mut() {
                        app.context_anchor = None;
                    }
                });
            });
            // Every key goes to the model; Ctrl+A, Menu, Shift+F10, Ctrl+B, Tab,
            // the History arrows and the rest are its to interpret.
            let key_ui = ui.as_weak();
            ui.on_key_input(move |text, control, shift, alt, meta| {
                // The chip value editor is a text field of its own.
                let editing = key_ui.upgrade().is_some_and(|ui| {
                    ui.invoke_chip_editor_focused() || ui.get_editing_save_name()
                });
                let routed = APP.with(|app| {
                    let mut app = app.borrow_mut();
                    let app = app.as_mut().expect("app is initialised");
                    let input = KeyInput {
                        text: text.as_str(),
                        control,
                        shift,
                        alt,
                        meta,
                    };
                    app.keyboard.route(&input, &app.window, editing)
                });
                routed.events.into_iter().for_each(dispatch);
                if routed.open_menu_bar {
                    open_menu_bar_later(&key_ui, false);
                }
                routed.accept
            });
            let release_ui = ui.as_weak();
            ui.on_key_released(move |text| {
                let open = APP.with(|app| {
                    let mut app = app.borrow_mut();
                    app.as_mut()
                        .expect("app is initialised")
                        .keyboard
                        .released(text.as_str())
                });
                if open {
                    open_menu_bar_later(&release_ui, true);
                }
                open
            });
            ui.on_focus_moved(|area| {
                interrupt_alt();
                let event = APP.with(|app| {
                    let mut app = app.borrow_mut();
                    app.as_mut()
                        .expect("app is initialised")
                        .focus
                        .reported(focus_of(area))
                });
                event.into_iter().for_each(dispatch);
            });
            ui.on_query_blurred(|| {
                interrupt_alt();
                if shown(|s| s.keys.history.is_some()) {
                    dispatch(SearchWindowEvent::HistoryDismissed);
                }
                // Autocomplete closes in the model too, so that Tab agrees with what is painted
                dispatch(SearchWindowEvent::QueryBlurred);
            });
            ui.on_suggestion_chosen(|i| {
                if let Some(text) = shown(|s| {
                    usize::try_from(i)
                        .ok()
                        .and_then(|i| s.keys.suggestions.get(i).cloned())
                }) {
                    dispatch(SearchWindowEvent::SuggestionAccepted(text));
                }
            });
            ui.on_history_chosen(|i| {
                let entry = shown(|s| {
                    let history = s.keys.history.as_ref()?;
                    history.get(usize::try_from(i).ok()?).cloned()
                });
                if let Some(entry) = entry {
                    dispatch(SearchWindowEvent::HistoryItemChosen(entry));
                }
            });
            ui.on_history_requested(|| dispatch(SearchWindowEvent::HistoryRequested));
            ui.on_stream_cancelled(|| dispatch(SearchWindowEvent::StreamCancelRequested));
            ui.on_new_above_clicked(|| {
                dispatch(SearchWindowEvent::NewAboveActivated);
                // the grid keeps its own scroll position: take it to the top
                if let Some(ui) = current_ui()
                    && ui.get_view_mode() == ViewKind::Thumbnails
                {
                    scroll_tiles_to(&ui, 0.0);
                }
            });
            ui.on_view_switched(|kind| {
                dispatch(SearchWindowEvent::ViewSwitched(mode_of(kind)));
            });
            ui.on_preview_open_clicked(|| dispatch(SearchWindowEvent::PreviewOpenRequested));
            ui.on_preview_toggled(|| dispatch(SearchWindowEvent::PreviewToggled));
            ui.on_preview_resized(|width| {
                dispatch(SearchWindowEvent::PreviewWidthChanged(preview_width_px(
                    width,
                )));
            });
            ui.on_thumbnail_size_dragged(|value| {
                let Some(ui) = current_ui() else { return };
                let columns = ui.get_tile_columns() as usize;
                if let Some(size) = thumbnail_drag_size(ui.get_tiles_width(), columns, value) {
                    dispatch(SearchWindowEvent::ThumbnailSizeChanged(size));
                }
            });
            ui.on_thumbnail_size_released(|size| {
                dispatch(SearchWindowEvent::ThumbnailSizeChanged(thumbnail_size_px(
                    size,
                )));
            });
            ui.on_tiles_scrolled(|| {
                if let Some(ui) = current_ui() {
                    ask_for_visible_tile_thumbnails(&ui);
                }
            });
            ui.on_list_width_changed(|_| {
                if let Some(ui) = current_ui() {
                    present::set_column_widths(&ui);
                }
            });
            ui.on_tiles_width_changed(|_| {
                let Some(ui) = current_ui() else { return };
                if ui.get_view_mode() != ViewKind::Thumbnails {
                    return;
                }
                let (rows, focused) = shown(|s| (s.rows.clone(), s.focused.clone()));
                present::set_tiles(&ui, &rows, focused, ui.get_thumb_size() as u32);
                ask_for_visible_tile_thumbnails(&ui);
            });
            ui.on_saved_chosen(|i| {
                if let Some(key) = shown(|s| nth(&s.saved, i)) {
                    dispatch(SearchWindowEvent::SavedSearchChosen(key));
                }
            });
            ui.on_start_saved_chosen(|i| {
                if let Some(key) = shown(|s| nth(&s.start_saved, i)) {
                    dispatch(SearchWindowEvent::SavedSearchChosen(key));
                }
            });
            ui.on_start_history_chosen(|i| {
                if let Some(query) = shown(|s| nth(&s.start_history, i)) {
                    dispatch(SearchWindowEvent::HistoryItemChosen(query));
                }
            });
            ui.on_save_requested(|name, i| {
                if let Some(store) = shown(|s| nth(&s.save_targets, i)) {
                    let name = Some(name.to_string()).filter(|n| !n.trim().is_empty());
                    dispatch(SearchWindowEvent::SaveSearchRequested { name, store });
                }
            });
            ui.on_user_menu_chosen(|line, item| {
                let event = shown(|s| {
                    user_menu_event(
                        &s.sidebar,
                        usize::try_from(line).ok()?,
                        usize::try_from(item).ok()?,
                    )
                });
                event.into_iter().for_each(dispatch);
            });
            ui.on_update_start_chosen(|line| {
                let event = shown(|s| update_start_event(&s.sidebar, usize::try_from(line).ok()?));
                event.into_iter().for_each(dispatch);
            });
            ui.on_sync_now_chosen(|line| {
                let event = shown(|s| sync_now_event(&s.sidebar, usize::try_from(line).ok()?));
                event.into_iter().for_each(dispatch);
            });
            ui.on_update_all_chosen(|| {
                shown(|s| update_all_event(&s.sidebar))
                    .into_iter()
                    .for_each(dispatch);
            });
            ui.on_update_stop_chosen(|line| {
                let step =
                    shown(|s| Some(update_stop_step(&s.sidebar, usize::try_from(line).ok()?)));
                match step {
                    Some(StopStep::Now(event)) => dispatch(event),
                    Some(StopStep::Confirm {
                        target: source,
                        name,
                    }) => {
                        // Long Updates ask first: the answer is the same event.
                        let asked = source.clone();
                        if let Err(e) = stop_app::ask_stop(asked, &name, move || {
                            // Only while it is still the long Update that was asked about.
                            let event = shown(|s| confirmed_stop_event(&s.sidebar, &source));
                            event.into_iter().for_each(dispatch);
                        }) {
                            tracing::error!("cannot ask to stop: {e}");
                        }
                    }
                    Some(StopStep::Nothing) | None => {}
                }
            });
            let chip_ui = ui.as_weak();
            ui.on_chip_edit_ended(move || {
                // The editor is gone and took the focus with it: put it back.
                let focus = APP.with(|app| app.borrow().as_ref().map(|a| a.focus.reapply()));
                if let (Some(ui), Some(focus)) = (chip_ui.upgrade(), focus) {
                    ui.invoke_focus_area(area_of(focus));
                }
            });
            ui.on_scrolled(|offset, viewport| {
                let event = APP.with(|app| {
                    let mut app = app.borrow_mut();
                    app.as_mut()
                        .expect("app is initialised")
                        .scroll
                        .report(offset, viewport)
                });
                // a list that came up at its top after a visit to the grid is put back
                let put_back = APP.with(|app| {
                    app.borrow_mut()
                        .as_mut()
                        .and_then(|app| app.scroll.take_put_back())
                });
                if let (Some(px), Some(ui)) = (put_back, current_ui()) {
                    ui.set_list_content_y(-px);
                }
                event.into_iter().for_each(dispatch);
            });
            ui.on_context_dismissed(|| {
                let event = APP.with(|app| {
                    let mut app = app.borrow_mut();
                    app.as_mut()
                        .expect("app is initialised")
                        .context_menu
                        .dismissed()
                });
                event.into_iter().for_each(dispatch);
            });
            ui.on_action_invoked(|i| {
                if let Some(action) = shown(|s| at(&s.actions, i)) {
                    dispatch(SearchWindowEvent::ActionInvoked(action));
                }
            });
            ui.on_context_action_invoked(|i| {
                if let Some(action) = shown(|s| at(&s.context_actions, i)) {
                    dispatch(SearchWindowEvent::ActionInvoked(action));
                }
            });
            dispatch(SearchWindowEvent::QueryChanged(String::new()));
            dispatch(SearchWindowEvent::HistoryLoaded(stored_history));
            // The window is open: the model asks for the Database's view
            // settings; Saved searches load meanwhile.
            dispatch(SearchWindowEvent::Opened);
            // a change the Servers' event streams did not report: on window
            // focus and every 60 s the Databases are read again
            let last_focus_refresh = std::cell::Cell::new(std::time::Instant::now());
            ui.on_window_focus_gained(move || {
                // the keyboard moving inside the window is not a return to it
                if last_focus_refresh.get().elapsed() >= Duration::from_secs(10) {
                    last_focus_refresh.set(std::time::Instant::now());
                    refresh_all_servers();
                }
            });
            let timer = slint::Timer::default();
            timer.start(
                slint::TimerMode::Repeated,
                Duration::from_secs(60),
                refresh_all_servers,
            );
            SERVERS_TICK.with(|t| *t.borrow_mut() = Some(timer));
            for job in startup_jobs {
                submit(&storage_tx, job);
            }
        }
        Err(message) => {
            tracing::error!("{message}");
            ui.set_show_message(true);
            ui.set_message(message.into());
        }
    }
    leave_terminal();
    ui.run()?;
    if let Some(dir) = remembered_in {
        locate64_gui::window_size::MAIN_WINDOW.remember(ui.window(), &dir);
        settings_app::remember_sizes();
        error_list_app::remember_sizes();
    }
    // a Settings write or Index deletion still queued must not be lost
    settings_app::finish_queued_work(Duration::from_secs(5));
    Ok(std::process::ExitCode::SUCCESS)
}

/// The command-line paths are past: let go of the terminal (Windows) so Ctrl+C
/// or closing it does not take the window with it.
fn leave_terminal() {
    #[cfg(windows)]
    locate64_gui::console::detach();
}

/// Row `at` of the list as the model has it now: asked when a row outside the window held is
/// to be shown (a scrollbar jump, before the window the scroll reports arrives).
pub(crate) fn fetch_row(at: usize) -> present::Fetched<'static> {
    APP.with(|app| match app.try_borrow() {
        Ok(app) => app
            .as_ref()
            .and_then(|app| app.window.row_at(at))
            .map_or(present::Fetched::Missing, |row| {
                present::Fetched::Asked(Box::new(row))
            }),
        Err(_) => present::Fetched::Busy,
    })
}
