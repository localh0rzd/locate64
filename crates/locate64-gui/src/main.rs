use clap::Parser;
use locate64_core::Config;
use locate64_core::search_window::{
    Platform, Row, SearchWindow, SearchWindowCommand, SearchWindowEvent,
};
use locate64_core::search_window::{Source, SourceId};
use locate64_gui::LocalSearcher;
use locate64_gui::desktop::{ActionHost, HostEvent, NativePlatform, open_many_declined};
use locate64_gui::format::{empty_state_text, message_text, row_cells, sidebar_lines};
use locate64_gui::secrets::{SecretStore, system_keychain};
use locate64_gui::server::{HttpTransport, ServerSearcher};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

slint::include_modules!();

mod settings_app;

/// Rows are built on demand from the model's Hits, so the table is virtualised
/// by the ListView: only visible rows become widgets or `RowData`.
struct RowsModel(Vec<Row>);

impl slint::Model for RowsModel {
    type Data = RowData;

    fn row_count(&self) -> usize {
        self.0.len()
    }

    fn row_data(&self, i: usize) -> Option<RowData> {
        let cells = row_cells(self.0.get(i)?);
        Some(RowData {
            name: cells.name.into(),
            path: cells.path.into(),
            size: cells.size.into(),
            modified: cells.modified.into(),
            source: cells.source.into(),
        })
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

struct App {
    window: SearchWindow,
    searcher: Arc<LocalSearcher>,
    servers: Arc<ServerSearcher>,
    /// Feeds the worker thread that executes file commands in order.
    actions: mpsc::Sender<SearchWindowCommand>,
    ui: slint::Weak<MainWindow>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Feeds one event to the model, renders, and executes the commands it emits.
/// Must run on the UI thread.
fn dispatch(event: SearchWindowEvent) {
    let (commands, searcher, servers, actions) = APP.with(|app| {
        let mut app = app.borrow_mut();
        let app = app.as_mut().expect("app is initialised");
        app.window.send(event);
        let view = app.window.view();
        if let Some(ui) = app.ui.upgrade() {
            let message = empty_state_text(&view);
            ui.set_show_message(message.is_some());
            ui.set_message(message.unwrap_or_default().into());
            ui.set_show_source_column(view.show_source_column);
            ui.set_sidebar_collapsed(view.sidebar.collapsed);
            let lines: Vec<SidebarLineData> = sidebar_lines(&view.sidebar)
                .into_iter()
                .map(|l| SidebarLineData {
                    is_header: l.is_header,
                    text: l.text.into(),
                    source: l
                        .source
                        .map(|s| s.as_str().to_string())
                        .unwrap_or_default()
                        .into(),
                    checked: l.checked,
                    unreachable: l.unreachable,
                    detail: l.detail.into(),
                })
                .collect();
            ui.set_sidebar(slint::ModelRc::from(Rc::new(slint::VecModel::from(lines))));
            ui.set_warning(
                view.warning
                    .as_ref()
                    .map(message_text)
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_rows(slint::ModelRc::from(Rc::new(RowsModel(view.rows))));
        }
        (
            app.window.drain_commands(),
            app.searcher.clone(),
            app.servers.clone(),
            app.actions.clone(),
        )
    });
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
            // The GUI sends no selection events yet (search-window/16 pass 3);
            // the file commands are executed by the platform layer already.
            // The existence check is desktop-integration/03.
            SearchWindowCommand::CheckPathsExist { .. } => {}
            command @ (SearchWindowCommand::Open { .. }
            | SearchWindowCommand::OpenFolder { .. }
            | SearchWindowCommand::CopyToClipboard { .. }) => {
                // Platform calls can block (D-Bus, a stale network mount), so
                // the action worker runs them off the UI thread, in order.
                let _ = actions.send(command);
            }
            SearchWindowCommand::OpenWith { .. }
            | SearchWindowCommand::Download { .. }
            | SearchWindowCommand::CopyLink { .. } => {}
        }
    }
}

/// Starts the one thread that executes file commands first-in first-out and
/// posts what to show back to the UI thread.
fn spawn_action_worker(ui: slint::Weak<MainWindow>) -> mpsc::Sender<SearchWindowCommand> {
    let (sender, receiver) = mpsc::channel::<SearchWindowCommand>();
    std::thread::spawn(move || {
        let mut host = ActionHost::new(NativePlatform::default());
        for command in receiver {
            let mut events = host.execute(command);
            // The "open many" dialog has no UI yet (search-window/16
            // pass 3), so such an open is declined.
            for event in &mut events {
                if let HostEvent::ConfirmOpen { count } = *event {
                    host.cancel_open();
                    *event = HostEvent::Error(open_many_declined(count));
                }
            }
            let ui = ui.clone();
            let _ = slint::invoke_from_event_loop(move || show_host_events(&ui, events));
        }
    });
    sender
}

/// Shows the first platform-layer error in the notice line; a successful
/// action clears it.
fn show_host_events(ui: &slint::Weak<MainWindow>, events: Vec<HostEvent>) {
    let text = events
        .iter()
        .find_map(|e| match e {
            HostEvent::Error(message) => Some(message_text(message)),
            // Unreachable until the confirmation dialog exists
            // (search-window/16 pass 3); the worker declines such opens.
            HostEvent::ConfirmOpen { .. } => None,
        })
        .unwrap_or_default();
    if let Some(ui) = ui.upgrade() {
        ui.set_notice(text.into());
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
                    actions: spawn_action_worker(ui.as_weak()),
                    ui: ui.as_weak(),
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
                dispatch(SearchWindowEvent::QueryChanged(text.into()));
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
