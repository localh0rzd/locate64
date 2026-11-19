use clap::Parser;
use locate64_core::Config;
use locate64_core::search_window::{
    Platform, Row, SearchWindow, SearchWindowCommand, SearchWindowEvent,
};
use locate64_gui::LocalSearcher;
use locate64_gui::format::{empty_state_text, row_cells};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

slint::include_modules!();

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
        })
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

struct App {
    window: SearchWindow,
    searcher: Arc<LocalSearcher>,
    ui: slint::Weak<MainWindow>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Feeds one event to the model, renders, and executes the commands it emits.
/// Must run on the UI thread.
fn dispatch(event: SearchWindowEvent) {
    let (commands, searcher) = APP.with(|app| {
        let mut app = app.borrow_mut();
        let app = app.as_mut().expect("app is initialised");
        app.window.send(event);
        let view = app.window.view();
        if let Some(ui) = app.ui.upgrade() {
            let message = empty_state_text(&view, app.searcher.sources().len());
            ui.set_show_message(message.is_some());
            ui.set_message(message.unwrap_or_default().into());
            ui.set_rows(slint::ModelRc::from(Rc::new(RowsModel(view.rows))));
        }
        (app.window.drain_commands(), app.searcher.clone())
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
                query,
            } => {
                let searcher = searcher.clone();
                std::thread::spawn(move || {
                    if let Some(event) = searcher.run(generation, &source, &query) {
                        let _ = slint::invoke_from_event_loop(move || dispatch(event));
                    }
                });
            }
            // This window only has local Sources, so it never asks for these.
            SearchWindowCommand::ScheduleServerPause { .. }
            | SearchWindowCommand::StartServerSearch { .. }
            | SearchWindowCommand::CancelServerSearch { .. } => {}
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

fn load(args: Args) -> Result<(Config, PathBuf), String> {
    let config_path = args
        .config
        .or_else(locate64_core::default_config_path)
        .ok_or("cannot determine the config directory; use --config")?;
    let config = Config::load(&config_path).map_err(|e| e.to_string())?;
    let data_dir = args
        .data_dir
        .or_else(locate64_core::default_data_dir)
        .ok_or("cannot determine the data directory; use --data-dir")?;
    Ok((config, data_dir))
}

fn main() -> Result<(), slint::PlatformError> {
    let args = Args::parse();
    let ui = MainWindow::new()?;
    match load(args) {
        Ok((config, data_dir)) => {
            let searcher = Arc::new(LocalSearcher::open(&data_dir, &config));
            let window = SearchWindow::new(searcher.sources(), Platform::default());
            APP.with(|app| {
                *app.borrow_mut() = Some(App {
                    window,
                    searcher,
                    ui: ui.as_weak(),
                })
            });
            ui.on_query_edited(|text| dispatch(SearchWindowEvent::QueryChanged(text.into())));
            dispatch(SearchWindowEvent::QueryChanged(String::new()));
        }
        Err(message) => {
            ui.set_show_message(true);
            ui.set_message(message.into());
        }
    }
    ui.run()
}
