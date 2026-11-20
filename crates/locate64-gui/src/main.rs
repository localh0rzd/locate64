use clap::Parser;
use locate64_core::Config;
use locate64_core::search_window::{
    Platform, SearchWindow, SearchWindowCommand, SearchWindowEvent,
};
use locate64_core::search_window::{Source, SourceId};
use locate64_gui::LocalSearcher;
use locate64_gui::exists::{Checks, ExistenceChecker};
use locate64_gui::format::message_text;
use locate64_gui::render::{
    QuerySync, byte_to_char, chip_by_name, chip_toggle_event, click_modifier,
};
use locate64_gui::secrets::{SecretStore, system_keychain};
use locate64_gui::server::{HttpTransport, ServerSearcher};
use present::{Shown, at, cursor_byte, hit_key};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;
use worker::WorkerMsg;

slint::include_modules!();

mod present;
mod settings_app;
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
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// The main window, while the app exists.
fn current_ui() -> Option<MainWindow> {
    APP.with(|app| app.borrow().as_ref().and_then(|a| a.ui.upgrade()))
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
    let notice = APP.with(|app| {
        let mut app = app.borrow_mut();
        let app = app.as_mut().expect("app is initialised");
        app.window.send(SearchWindowEvent::CursorMoved(chars));
        app.query_sync.adopt(text.as_str(), chars);
        debug_assert!(
            app.window.drain_commands().is_empty(),
            "a cursor move emits no commands"
        );
        app.window.view().chip_notice
    });
    ui.set_chip_notice(notice.as_ref().map(message_text).unwrap_or_default().into());
}

/// Feeds one event to the model, renders, and executes the commands it emits.
/// Must run on the UI thread.
fn dispatch(event: SearchWindowEvent) {
    dispatch_with(event, false);
}

/// Like `dispatch`, for events the Query field itself reports: the field
/// already holds the newest text and cursor, so they are not written back.
fn dispatch_from_field(event: SearchWindowEvent) {
    dispatch_with(event, true);
}

fn dispatch_with(event: SearchWindowEvent, from_field: bool) {
    let (commands, searcher, servers, actions, checks, rendered) = APP.with(|app| {
        let mut app = app.borrow_mut();
        let app = app.as_mut().expect("app is initialised");
        app.window.send(event);
        let view = app.window.view();
        let now = Shown::of(&view);
        let chips_changed = now.chips != app.shown.chips;
        app.shown = now.clone();
        let push = if from_field {
            app.query_sync.adopt(&view.query, view.cursor);
            None
        } else {
            app.query_sync.push(&view.query, view.cursor)
        };
        let rendered = app
            .ui
            .upgrade()
            .map(|ui| (ui, view, now, push, chips_changed));
        (
            app.window.drain_commands(),
            app.searcher.clone(),
            app.servers.clone(),
            app.actions.clone(),
            app.checks.clone(),
            rendered,
        )
    });
    // Rendering runs outside the borrow: setting properties can call back.
    if let Some((ui, view, shown, push, chips_changed)) = rendered {
        present::render(&ui, view, &shown, push, chips_changed);
    }
    for command in commands {
        match command {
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
            } => {
                let servers = servers.clone();
                std::thread::spawn(move || {
                    servers.run(generation, &source, &query, order, &mut |event| {
                        let _ = slint::invoke_from_event_loop(move || dispatch(event));
                    });
                });
            }
            SearchWindowCommand::CancelServerSearch { generation, source } => {
                servers.cancel(generation, &source);
            }
            SearchWindowCommand::CheckPathsExist { paths } => {
                // Probing can hang on a dead mount: a thread of its own
                // answers with `PathsChecked`, never the UI or action thread.
                checks.check(paths);
            }
            command @ (SearchWindowCommand::Open { .. }
            | SearchWindowCommand::OpenFolder { .. }
            | SearchWindowCommand::CopyToClipboard { .. }) => {
                // Platform calls can block (D-Bus, a stale network mount), so
                // the action worker runs them off the UI thread, in order.
                let _ = actions.send(WorkerMsg::Command(Box::new(command)));
            }
            SearchWindowCommand::OpenWith { .. } => {
                // TODO(desktop-integration/04): the handler submenu.
                if let Some(ui) = current_ui() {
                    ui.set_notice(
                        message_text(&locate64_core::search_window::Message::plain(
                            "action-open-with-unavailable",
                        ))
                        .into(),
                    );
                }
            }
            SearchWindowCommand::Download { .. } | SearchWindowCommand::CopyLink { .. } => {}
            // Web-only commands (search-window/17 renders them in the browser);
            // the native GUI never receives them, as its Platform is not web.
            // TODO(search-window/16): native sync/Export size host commands
            // come with export-sync/09.
            SearchWindowCommand::LookUpExportSize { .. }
            | SearchWindowCommand::SyncSource { .. }
            | SearchWindowCommand::CancelSync { .. }
            | SearchWindowCommand::DiscardSyncedIndex { .. }
            | SearchWindowCommand::SetLanguage { .. }
            | SearchWindowCommand::UserMenuAction { .. } => {}
            // TODO(search-window/16 pass 4): persist History.
            SearchWindowCommand::AppendHistory { .. }
            | SearchWindowCommand::ScheduleHistoryPause { .. }
            | SearchWindowCommand::SaveSearch { .. } => {}
            // TODO(search-window/16): store PersistViewSettings per Database,
            // answer LoadViewSettings with ViewSettingsLoaded, and send
            // `Opened` once after constructing the window.
            SearchWindowCommand::LoadViewSettings { .. }
            | SearchWindowCommand::PersistViewSettings { .. } => {}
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
}

fn load(args: Args) -> Result<(Config, PathBuf, PathBuf, PathBuf), String> {
    let config_path = args
        .config
        .or_else(locate64_core::default_config_path)
        .ok_or("cannot determine the config directory; use --config")?;
    let config = Config::load(&config_path).map_err(|e| e.to_string())?;
    let data_dir = args
        .data_dir
        .or_else(locate64_core::default_data_dir)
        .ok_or("cannot determine the data directory; use --data-dir")?;
    let config_dir = config_path
        .parent()
        .map(PathBuf::from)
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("."));
    Ok((config, data_dir, config_dir, config_path))
}

fn main() -> Result<(), slint::PlatformError> {
    let args = Args::parse();
    let ui = MainWindow::new()?;
    match load(args) {
        Ok((config, data_dir, config_dir, config_path)) => {
            let secrets = Arc::new(SecretStore::new(config_dir, system_keychain()));
            let searcher = Arc::new(LocalSearcher::open(&data_dir, &config));
            let servers = Arc::new(ServerSearcher::discover(
                &config,
                &*secrets,
                Box::new(HttpTransport::new()),
            ));
            let sources: Vec<Source> = searcher
                .sources()
                .into_iter()
                .chain(servers.sources())
                .collect();
            let window = SearchWindow::new(sources, Platform::default());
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
                })
            });
            ui.on_source_toggled(|source, checked| {
                dispatch(SearchWindowEvent::SourceToggled {
                    source: SourceId::new(source.as_str()),
                    checked,
                })
            });
            // Servers added in Settings appear in the sidebar after a restart.
            let notify_ui = ui.as_weak();
            let env = settings_app::Environment {
                config_path,
                data_dir: data_dir.clone(),
                secrets,
                notify: Box::new(move |message| {
                    if let Some(ui) = notify_ui.upgrade() {
                        ui.set_notice(message.into());
                    }
                }),
            };
            ui.on_open_settings(move || settings_app::open(&env));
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
            ui.on_row_context(|source, path| {
                dispatch(SearchWindowEvent::ContextMenuRequested {
                    hit: hit_key(&source, &path),
                });
            });
            ui.on_context_key(|| {
                if let Some(hit) = shown(|s| s.first_selected.clone()) {
                    dispatch(SearchWindowEvent::ContextMenuRequested { hit });
                }
            });
            ui.on_select_all(|| dispatch(SearchWindowEvent::SelectAll));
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
        }
        Err(message) => {
            ui.set_show_message(true);
            ui.set_message(message.into());
        }
    }
    ui.run()
}
