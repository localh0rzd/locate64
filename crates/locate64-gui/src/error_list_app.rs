//! The Error list windows: one per Database, opened by "Show all…" in the
//! Settings window. A window shows the list as it was when it was loaded.
//! "Show all…" again brings it forward and reads the list once more, which
//! replaces what is shown if a later Update stored another one. Closing the
//! window frees the list.

use crate::{ErrorListKey, ErrorListWindow, ErrorRowData, SettingsWindow};
use locate64_core::{ErrorList, ErrorListModel, ErrorRow, ErrorRowKind};
use locate64_gui::desktop::{DesktopPlatform, NativePlatform};
use locate64_gui::error_list_view::{
    ErrorRows, Failed, ListKey, LoadProblem, RowsModel, copy_text, count_label, load_failed,
    load_local, load_server, split_label, tooltip_text,
};
use locate64_gui::secrets::SecretStore;
use locate64_gui::server::HttpTransport;
use locate64_gui::settings::read_config_text;
use locate64_gui::window_bounds;
use locate64_gui::window_placement::Over;
use locate64_gui::window_size::ERROR_LIST_WINDOW;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// Where lists are read from.
#[derive(Clone)]
pub struct Context {
    /// Where the local Index files and their Error lists are.
    pub data_dir: PathBuf,
    /// The config file, for the Servers' pins and token storage.
    pub config_path: PathBuf,
    /// The directory of the window sizes.
    pub config_dir: PathBuf,
    pub secrets: Arc<SecretStore>,
}

struct Open {
    /// The Server's URL (`None` for a local Database) and the Database.
    key: (Option<String>, String),
    context: Context,
    ui: ErrorListWindow,
    rows: Rc<RowsModel<ErrorRowData>>,
    /// The Index version of the list shown.
    version: Option<u64>,
    /// The number of the latest load asked for: older answers are dropped.
    load: u64,
    /// The last filter typed, for a list loaded later.
    filter: Option<String>,
}

thread_local! {
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
    static LOADS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The platform that copies, kept for the whole run: on X11 the clipboard's
/// content lives as long as the program that put it there.
static CLIPBOARD: OnceLock<NativePlatform> = OnceLock::new();

type Key = (Option<String>, String);

/// Runs `act` on the open window of `key`, if there is one.
fn with<R>(key: &Key, act: impl FnOnce(&mut Open) -> R) -> Option<R> {
    OPEN.with(|o| o.borrow_mut().iter_mut().find(|w| w.key == *key).map(act))
}

/// Opens the Error list window of `database`, of the Server at `server` or
/// local, over the Settings window; an open one is brought forward.
pub fn open(context: &Context, server: Option<String>, database: String, over: &SettingsWindow) {
    let key = (server, database);
    if let Some(ui) = with(&key, |w| w.ui.clone_strong()) {
        let _ = ui.show();
        locate64_gui::window_placement::raise(ui.window());
    } else {
        match create(context, &key) {
            Ok(ui) => {
                let _ = ui.show();
                locate64_gui::window_placement::show_over(&ui, over, Over::New);
            }
            Err(e) => {
                tracing::error!("cannot show the Error list: {e}");
                return;
            }
        }
    }
    load(&key);
}

fn create(context: &Context, key: &Key) -> Result<ErrorListWindow, slint::PlatformError> {
    let ui = ErrorListWindow::new()?;
    locate64_gui::app_icon::set_app_id();
    let rows = Rc::new(RowsModel::new(row_data));
    ui.set_rows(rows.clone().into());
    ui.set_database(key.1.as_str().into());
    ui.set_server(key.0.clone().unwrap_or_default().into());
    ui.set_dark(crate::appearance_app::is_dark());
    wire(&ui, key);
    ERROR_LIST_WINDOW.place(&ui, window_bounds!(ui), &context.config_dir);
    OPEN.with(|o| {
        o.borrow_mut().push(Open {
            key: key.clone(),
            context: context.clone(),
            ui: ui.clone_strong(),
            rows,
            version: None,
            load: 0,
            filter: None,
        })
    });
    Ok(ui)
}

fn wire(ui: &ErrorListWindow, key: &Key) {
    let owned = key.clone();
    ui.on_dismiss(move || close(&owned));
    let owned = key.clone();
    ui.window().on_close_requested(move || {
        close(&owned);
        slint::CloseRequestResponse::KeepWindowShown
    });
    let owned = key.clone();
    ui.on_filter_edited(move |text| filter_edited(&owned, text.into()));
    let owned = key.clone();
    ui.on_row_clicked(move |at| {
        with(&owned, |w| {
            w.ui.set_current(at);
            let at = usize::try_from(at).unwrap_or_default();
            w.rows.change(|rows| rows.toggle(at));
            render(w);
        });
    });
    let owned = key.clone();
    ui.on_key(move |key| {
        with(&owned, |w| press(w, list_key(key)));
    });
    let owned = key.clone();
    ui.on_copy_all(move || {
        with(&owned, copy_all);
    });
}

/// Reads the list on a thread of its own and groups it there. A list of the
/// version already shown is left alone, with what is open in it.
fn load(key: &Key) {
    let load = LOADS.with(|l| {
        l.set(l.get() + 1);
        l.get()
    });
    let Some((context, version)) = with(key, |w| {
        w.load = load;
        if w.version.is_none() {
            w.ui.set_loading(true);
            w.ui.set_problem(Default::default());
        }
        (w.context.clone(), w.version)
    }) else {
        return;
    };
    let key = key.clone();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let loaded = read(&context, &key).map(|list| {
            let new = version != Some(list.index_version);
            new.then(|| {
                let version = list.index_version;
                let errors = list.errors.len();
                let rows = ErrorRows::new(ErrorListModel::new(list));
                tracing::debug!(
                    "Error list of {errors} errors read and grouped in {:?}",
                    started.elapsed()
                );
                (version, rows)
            })
        });
        let _ = slint::invoke_from_event_loop(move || deliver(&key, load, loaded));
    });
}

fn read(context: &Context, (server, database): &Key) -> Result<ErrorList, LoadProblem> {
    match server {
        None => load_local(&context.data_dir, database),
        Some(url) => {
            let config = read_config_text(&context.config_path).map_err(LoadProblem::Unreadable)?;
            load_server(
                &HttpTransport::new(),
                &*context.secrets,
                &config,
                url,
                database,
            )
        }
    }
}

fn deliver(key: &Key, load: u64, loaded: Result<Option<(u64, ErrorRows)>, LoadProblem>) {
    with(key, |w| {
        if w.load != load {
            return;
        }
        w.ui.set_loading(false);
        match loaded {
            // the list shown is still the stored one
            Ok(None) => {
                if w.ui.get_note_failed() {
                    clear_note(w);
                }
                return;
            }
            Ok(Some((version, rows))) => {
                w.version = Some(version);
                w.ui.set_problem(Default::default());
                w.ui.set_current(-1);
                clear_note(w);
                w.ui.invoke_scroll_to_top();
                w.rows.set(rows);
                // what is typed holds for the new list too
                apply_filter(w);
            }
            Err(problem) => match load_failed(&problem, w.version.is_some()) {
                Failed::Note(note) => {
                    w.ui.set_note(note.into());
                    w.ui.set_note_failed(true);
                }
                Failed::Replace(message) => {
                    w.version = None;
                    w.rows.clear();
                    clear_note(w);
                    w.ui.set_problem(message.into());
                }
            },
        }
        render(w);
    });
}

/// The total and the number of rows, after the rows changed.
fn render(w: &Open) {
    let total = w.rows.read(|rows| count_label(rows.error_count()));
    w.ui.set_total(total.unwrap_or_default().into());
    let count = slint::Model::row_count(&*w.rows);
    w.ui.set_row_count(i32::try_from(count).unwrap_or(i32::MAX));
}

fn filter_edited(key: &Key, text: String) {
    with(key, |w| {
        w.filter = Some(text);
        clear_note(w);
        apply_filter(w);
    });
}

fn clear_note(w: &Open) {
    w.ui.set_note(Default::default());
    w.ui.set_note_failed(false);
}

/// Filters the rows by what was typed. The text is kept, so that a list loaded
/// later is filtered by it too.
fn apply_filter(w: &mut Open) {
    let Some(text) = w.filter.as_deref() else {
        return;
    };
    if w.rows.change(|rows| rows.set_filter(text)) {
        w.ui.set_current(-1);
        w.ui.invoke_scroll_to_top();
        render(w);
    }
}

fn press(w: &mut Open, key: ListKey) {
    let current = usize::try_from(w.ui.get_current()).ok();
    let page = usize::try_from(w.ui.get_page()).unwrap_or(1);
    let mut to = None;
    w.rows.change(|rows| {
        let keyed = rows.key(current, key, page);
        to = keyed.current;
        keyed.changed
    });
    render(w);
    match to.and_then(|at| i32::try_from(at).ok()) {
        Some(at) => {
            w.ui.set_current(at);
            w.ui.invoke_reveal(at);
        }
        None => w.ui.set_current(-1),
    }
}

fn list_key(key: ErrorListKey) -> ListKey {
    match key {
        ErrorListKey::Up => ListKey::Up,
        ErrorListKey::Down => ListKey::Down,
        ErrorListKey::PageUp => ListKey::PageUp,
        ErrorListKey::PageDown => ListKey::PageDown,
        ErrorListKey::Home => ListKey::Home,
        ErrorListKey::End => ListKey::End,
        ErrorListKey::Left => ListKey::Left,
        ErrorListKey::Right => ListKey::Right,
        ErrorListKey::Toggle => ListKey::Toggle,
    }
}

fn copy_all(w: &mut Open) {
    let Some(text) = w.rows.read(ErrorRows::copy_all) else {
        return;
    };
    let platform = CLIPBOARD.get_or_init(NativePlatform::default);
    let local = w.key.0.is_none().then_some(w.key.1.as_str());
    let note = copy_text(&text, platform.max_copy_text(), local, |text| {
        platform.copy_paths(text)
    });
    clear_note(w);
    w.ui.set_note(note.into());
}

/// What a row draws. A newline in a path is written `\n`, as "Copy all"
/// writes it, so that a row stays one line.
fn row_data(row: &ErrorRow) -> ErrorRowData {
    let line = |text: &str| text.replace('\n', "\\n").replace('\r', "\\r");
    let is_group = row.kind == ErrorRowKind::Group;
    let label = line(&row.label);
    // a message is elided at its end, a path in the middle
    let (head, tail) = if is_group {
        (label.clone(), String::new())
    } else {
        split_label(&label)
    };
    ErrorRowData {
        depth: i32::try_from(row.depth).unwrap_or(i32::MAX),
        is_group,
        expandable: row.kind != ErrorRowKind::Path,
        open: row.open,
        head: head.into(),
        tail: tail.into(),
        full: tooltip_text(&if is_group { label } else { line(&row.path) }).into(),
        message: if is_group {
            Default::default()
        } else {
            line(&row.message).into()
        },
        count: match row.kind {
            ErrorRowKind::Path => Default::default(),
            _ => locate64_gui::format::count_text(row.count.into()).into(),
        },
    }
}

/// Closes the window of `key` and frees its list.
fn close(key: &Key) {
    with(key, |w| {
        ERROR_LIST_WINDOW.remember(w.ui.window(), &w.context.config_dir);
        let _ = w.ui.hide();
        w.rows.clear();
        // the window may be opened again before it is let go of
        w.version = None;
    });
    // the window may be inside its own callback: let go of it afterwards
    let key = key.clone();
    let _ = slint::invoke_from_event_loop(move || {
        OPEN.with(|o| {
            o.borrow_mut()
                .retain(|w| w.key != key || w.ui.window().is_visible())
        });
    });
}

/// The colour scheme changed: the open windows follow.
pub fn set_dark(dark: bool) {
    OPEN.with(|o| {
        for w in o.borrow().iter() {
            w.ui.set_dark(dark);
        }
    });
}

/// Remembers the windows' size (the app is quitting).
pub fn remember_sizes() {
    OPEN.with(|o| {
        for w in o.borrow().iter() {
            ERROR_LIST_WINDOW.remember(w.ui.window(), &w.context.config_dir);
        }
    });
}
