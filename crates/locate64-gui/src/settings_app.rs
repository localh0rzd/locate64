//! The Settings window: renders the settings model's view state, forwards
//! input as model events and runs the commands on a worker thread.

use crate::error_list_app;
use crate::{
    AccessAct as UiAccessAct, AccessKind as UiAccessKind, AccessLineData, AddServerDialog,
    AdminAct, AdminKind as UiAdminKind, AdminLineData, CategoryRowData, ChoicePromptDialog,
    CredAct as UiCredAct, CredKind as UiCredKind, CredLineData, CrumbData, FolderRowData,
    FolderWizardDialog, HistoryEntryData, LineKind as UiKind, MainWindow, MarkData, MountLimitData,
    Preset, PresetData, PromptData, PromptDialog, RemapAct as UiRemapAct, RemapKind as UiRemapKind,
    RemapLabelsData, RemapLineData, ServerRowData, SessionsDialog, SettingsLine, SettingsWindow,
    SignInLinkDialog, SyncAct as UiSyncAct, SyncKind as UiSyncKind, SyncLineData, UpdateFieldData,
    UserAct as UiUserAct, UserKind as UiUserKind, UserLineData, WebLinkAct as UiWebLinkAct,
    WebLinkKind as UiWebLinkKind, WebLinkLineData,
};
use locate64_core::settings_window::{
    self as model, ExcludePreset, FieldId, Platform, SavedKey, Secret, SettingsCategory,
    SettingsSection as Sec, SettingsWindowCommand, SettingsWindowEvent as Ev,
};
use locate64_gui::config_watch::{ConfigPoller, watch_seen};
use locate64_gui::desktop::{DesktopPlatform, NativePlatform, native_locale};
use locate64_gui::error_list_view::{
    ListScanner, StoredLists, error_list_of_admin_row, error_list_of_row, offer_error_lists,
    watch_lists,
};
use locate64_gui::format::{connection_text, message_text, server_title};
use locate64_gui::history::{HistoryFile, clear_history};
use locate64_gui::rows::{strings, sync_keyed_rows, sync_model, sync_rows};
use locate64_gui::secrets::SecretStore;
use locate64_gui::server::HttpTransport;
use locate64_gui::settings::{NativeFolderDialog, SettingsHost, device_name, read_config_text};
use locate64_gui::settings_access_rows::{AccessAct, AccessKind, AccessLine, AccessRef, AccessUi};
use locate64_gui::settings_add_server::{
    connect_event as add_server_connect_event, open_event as open_add_server_event,
    page as add_server_page,
};
use locate64_gui::settings_admin_rows::{Act, AdminKind, AdminLine, AdminRef, AdminUi};
use locate64_gui::settings_certificates::{
    changed_notice, confirmed_event, declined_event, trust_new_event,
};
use locate64_gui::settings_credentials_rows::{
    CredAct, CredDialogData, CredKind, CredLine, CredRef, CredentialsUi, nearest_action,
};
use locate64_gui::settings_footer::{footer, sync_forms};
use locate64_gui::settings_marks::{
    SaveMarks, admin_line_keys, local_line_keys, remap_rule_keys, sync_line_keys, user_line_keys,
};
use locate64_gui::settings_page as page;
use locate64_gui::settings_prefs_rows::{
    block as prefs_block, language_chosen, language_labels, sso_cancel_event, sso_start_event,
    theme_chosen, theme_labels,
};
use locate64_gui::settings_prompt::{
    Answer, Outcome, Prompt, PromptKey, RowFocus, Sources, asked_by, outcome, pick,
    web_link_removal,
};
use locate64_gui::settings_remap_rows::{
    RemapAct, RemapKind, RemapLabels, RemapLine, RemapRef, event as remap_event,
    lines as remap_lines_of,
};
use locate64_gui::settings_rows::{
    Line, LineKind, RowRef, UpdateBlock, confirmed_stop, lines, stop_step,
};
use locate64_gui::settings_schedule::{
    ExeScheduleRunner, ScheduleMode, ScheduleRunner, block as schedule_block,
    fields as schedule_fields, request as schedule_request,
};
use locate64_gui::settings_sync_rows::{
    RemovalPrompt, SyncAct, SyncKind, SyncLine, SyncRef, event as sync_event,
    lines as sync_lines_of, removal_prompt,
};
use locate64_gui::settings_users_rows::{UserAct, UserKind, UserLine, UserRef, UsersUi};
use locate64_gui::settings_web_links_rows::{
    RowKeys, WebLinkAct, WebLinkKind, WebLinkLine, WebLinkRef, empty_note as web_links_note,
    event as web_link_event, lines as web_link_lines_of,
};
use locate64_gui::settings_wizard_page as wizard_page;
use locate64_gui::update_host::ExeRunner;
use locate64_gui::views::StopStep;
use locate64_gui::window_bounds;
use locate64_gui::window_placement::Over;
use locate64_gui::window_size::{SETTINGS_WINDOW, WIZARD_WINDOW};
use slint::{ComponentHandle, VecModel};
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// What opening Settings needs, fixed at startup.
pub struct Environment {
    pub config_path: PathBuf,
    /// Where the Index files are, for deleting a removed Database's.
    pub data_dir: PathBuf,
    /// The directory of the config file, where the History file is (as in `main.rs`).
    pub config_dir: PathBuf,
    pub secrets: Arc<SecretStore>,
    /// Tells the user why Settings did not open.
    pub notify: Rc<dyn Fn(String)>,
    /// The History file was cleared: the search window drops its copy of History.
    pub history_cleared: Rc<dyn Fn()>,
    /// A config write set a History limit: the search window takes it (and cuts its list).
    pub history_limit_changed: Rc<dyn Fn(u32)>,
    /// The config file was written: the search window reads it for what it
    /// follows live (Remap rules, language, thumbnail settings).
    pub config_written: Rc<dyn Fn()>,
    /// The search window, which Settings opens over the first time.
    pub main: slint::Weak<MainWindow>,
}

struct Open {
    /// The History file, for Clear History.
    history: HistoryFile,
    history_cleared: Rc<dyn Fn()>,
    history_limit_changed: Rc<dyn Fn(u32)>,
    config_written: Rc<dyn Fn()>,
    notify: Rc<dyn Fn(String)>,
    generation: u64,
    model: model::SettingsWindow,
    host: Arc<SettingsHost>,
    ui: SettingsWindow,
    /// Where the window's size is remembered.
    config_dir: PathBuf,
    /// Where "Show all…" reads Error lists from.
    errors: error_list_app::Context,
    /// The local Databases with a stored Error list, as [`watch_error_lists`] last found them.
    stored_lists: StoredLists,
    /// Asks [`watch_error_lists`] for a scan at once, by the request's number.
    scan_requests: Sender<u64>,
    /// The number of the latest such request.
    scan_requested: u64,
    /// The Index versions of watched Updates whose lines a later Index has
    /// replaced.
    left_behind: HashSet<u64>,
    lines: Rc<VecModel<SettingsLine>>,
    servers: Rc<VecModel<ServerRowData>>,
    admin_lines: Rc<VecModel<AdminLineData>>,
    /// What each line of the Server administration section stands for.
    admin_shown: Vec<(AdminRef, AdminLine)>,
    /// The Database form and what the section remembers between renders.
    admin: AdminUi,
    access_lines: Rc<VecModel<AccessLineData>>,
    /// What each line of the Access rules part stands for.
    access_shown: Vec<(AccessRef, AccessLine)>,
    /// The Access rules part's rule form.
    access: AccessUi,
    user_lines: Rc<VecModel<UserLineData>>,
    /// What each line of the credentials part stands for.
    cred_shown: Vec<(CredRef, CredLine)>,
    /// The credentials part's clipboard note.
    cred: CredentialsUi,
    /// The sign-in link's own window, owned by this one.
    link_dialog: SignInLinkDialog,
    /// One more on each showing of the link's dialog.
    link_serial: i32,
    /// The "Sessions and tokens" dialog of one User; it blocks Settings while it is up.
    cred_dialog: SessionsDialog,
    cred_open: bool,
    /// The User whose "more" menu opened it; the keyboard goes back to that row's button.
    cred_asker: Option<UserRef>,
    /// One more on each showing.
    cred_serial: i32,
    /// Servers whose dialog is to be closed in the model (it could not be shown, or its page is
    /// not open): told after the borrow of the window.
    cred_close: Vec<String>,
    /// The dialog of the question or small form that is up.
    prompt_dialog: PromptDialog,
    /// The same with a second action, for a prompt that has one.
    choice_dialog: ChoicePromptDialog,
    /// What it shows now; `None` while it is hidden.
    prompt_shown: Option<Prompt>,
    /// The local Root whose removal is asked about, and its path.
    pending_root: Option<(RowRef, String)>,
    /// The control that asked the question now up: the keyboard goes back to it.
    prompt_asker: Option<RowFocus>,
    /// An answer ended the prompt (rather than the state moving on under it).
    prompt_answered: bool,
    /// One more each time a prompt is shown anew; the dialogs reset their focus on it.
    prompt_serial: i32,
    /// What its buttons act on while it is shown.
    link_shown: Option<CredRef>,
    cred_lines: Rc<VecModel<CredLineData>>,
    sync_lines: Rc<VecModel<SyncLineData>>,
    /// What each line of the Servers' sync options stands for.
    sync_shown: Vec<(SyncRef, SyncLine)>,
    /// The deletion offer the prompt shows.
    sync_prompt: Option<RemovalPrompt>,
    web_link_lines: Rc<VecModel<WebLinkLineData>>,
    remap_lines: Rc<VecModel<RemapLineData>>,
    /// What each line of the Web links section stands for.
    web_link_shown: Vec<(WebLinkRef, WebLinkLine)>,
    web_link_keys: RowKeys,
    remap_shown: Vec<(RemapRef, RemapLine)>,
    categories: Rc<VecModel<CategoryRowData>>,
    /// The add-folder wizard's own window, owned by this one.
    wizard: FolderWizardDialog,
    wizard_open: bool,
    /// The Add Server dialog's own window.
    add_server: AddServerDialog,
    add_server_open: bool,
    /// The `focus-key` of the button that opened it; the keyboard goes back there.
    add_server_asker: Option<String>,
    /// One more on each showing.
    add_server_serial: i32,
    /// The step the Add Server dialog was last sized for.
    add_server_step: Option<i32>,
    /// The installed schedule the controls were last set from.
    schedule_prefilled: Option<model::ScheduleStatus>,
    /// What each line of the Users part stands for.
    users_shown: Vec<(UserRef, UserLine)>,
    /// The Users part's add form and open password reset.
    users: UsersUi,
    /// Polls the status of Servers while one of their Databases updates.
    _progress_timer: slint::Timer,
    /// What each line of the last rendered view stands for, by line index.
    shown: Vec<(RowRef, Line)>,
    /// The Update whose Stop awaits the user's confirmation.
    pending_stop: Option<(model::DatabaseRowId, String)>,
    /// The "Saved" marks on show.
    marks: SaveMarks,
    /// Renders again when one of them is due to fade.
    marks_timer: slint::Timer,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

/// The generation of the open window, 0 when none. Answers of an older
/// window's commands must not reach a newer model.
static CURRENT: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);

enum Job {
    Run {
        generation: u64,
        host: Arc<SettingsHost>,
        command: SettingsWindowCommand,
    },
    /// Runs a command on a thread of its own, once the jobs before it are done.
    Spawn {
        generation: u64,
        host: Arc<SettingsHost>,
        command: SettingsWindowCommand,
    },
    /// The config file changed behind the window's back.
    ConfigChanged { host: Arc<SettingsHost> },
    /// A token minted for a window that is gone: revoke it.
    Discard {
        host: Arc<SettingsHost>,
        url: String,
        token_id: i64,
        token: Secret,
    },
    /// Answers once every job before it is done.
    Flush { done: Sender<()> },
}

static WORKER: OnceLock<Sender<Job>> = OnceLock::new();

/// Waits, for at most `limit`, until the config writes and Index deletions the
/// Settings window queued have run, so leaving the program does not lose them.
/// A job that takes longer (a Server that does not answer) is not waited for.
pub fn finish_queued_work(limit: Duration) {
    let Some(tx) = WORKER.get() else {
        return;
    };
    let (done, wait) = channel();
    if tx.send(Job::Flush { done }).is_ok() {
        let _ = wait.recv_timeout(limit);
    }
}

/// One worker runs every job in order, so commands never race.
fn worker() -> &'static Sender<Job> {
    WORKER.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::spawn(move || {
            for job in rx {
                match job {
                    Job::Run {
                        generation,
                        host,
                        command,
                    } => {
                        run(generation, &host, command);
                    }
                    Job::Spawn {
                        generation,
                        host,
                        command,
                    } => {
                        std::thread::spawn(move || run(generation, &host, command));
                    }
                    Job::ConfigChanged { host } => host.config_changed(),
                    Job::Discard {
                        host,
                        url,
                        token_id,
                        token,
                    } => host.discard_token(&url, token_id, &token),
                    Job::Flush { done } => {
                        let _ = done.send(());
                    }
                }
            }
        });
        tx
    })
}

/// Executes a command (blocking) and hands its answers to the window.
fn run(generation: u64, host: &Arc<SettingsHost>, command: SettingsWindowCommand) {
    for event in host.execute(command) {
        let host = host.clone();
        let _ = slint::invoke_from_event_loop(move || deliver(generation, &host, event));
    }
}

/// Hands an answer to the window that asked, if it is still the open one.
fn deliver(generation: u64, host: &Arc<SettingsHost>, event: Ev) {
    if CURRENT.load(Ordering::SeqCst) == generation {
        dispatch(Some(event));
        return;
    }
    // the window is gone: a token it asked for must not be left behind
    if let Ev::SignInSucceeded {
        url,
        token_id,
        token,
        ..
    } = event
    {
        let _ = worker().send(Job::Discard {
            host: host.clone(),
            url,
            token_id,
            token,
        });
    }
}

/// Shows the Settings window with a Remap rule for `prefix` on `server`
/// half-filled (`RemapView::draft`); the model opens its category.
pub fn open_at_remap(env: &Environment, server: String, prefix: String) {
    open(env);
    dispatch(Some(Ev::RemapRuleDraftRequested { server, prefix }));
}

/// Shows the Settings window at the Web links, with an own link for `prefix`
/// on `server` added and its URL still to type.
pub fn open_at_web_links(env: &Environment, server: String, prefix: String) {
    open(env);
    dispatch(Some(Ev::OwnWebLinkRequested { server, prefix }));
}

/// Shows the Settings window (the one already open if there is one).
pub fn open(env: &Environment) {
    // Already open: `show()` alone leaves it wherever it is in the Z order, often
    // behind the search window the gear was clicked in, so it is brought forward too.
    if let Some(ui) = OPEN.with(|o| o.borrow().as_ref().map(|open| open.ui.clone_strong()))
        && ui.show().is_ok()
    {
        if let Some(main) = env.main.upgrade() {
            locate64_gui::window_placement::show_over(&ui, &main, Over::FirstTime);
        }
        return;
    }
    let refuse = |message: String| {
        tracing::error!("cannot open Settings: {message}");
        (env.notify)(format!("Cannot open Settings: {message}"));
    };
    let text = match read_config_text(&env.config_path) {
        Ok(text) => text,
        Err(e) => return refuse(e),
    };
    let scheduler = schedule_runner(env);
    let platform = Platform {
        keychain: env.secrets.has_keychain(),
        device_name: device_name(),
        config_path: Some(env.config_path.clone()),
        local_data_dir: Some(env.data_dir.clone()),
        schedule_backend: scheduler.is_some(),
        remap_in_web_storage: false,
        remap_servers: Vec::new(),
        os_language: native_locale(),
        native_thumbnails: true,
        // Only Linux can register yet (desktop-integration/09), and not a Flatpak.
        protocol_registration: locate64_gui::protocol::protocol_registration_available(
            cfg!(target_os = "linux"),
            locate64_gui::protocol::in_flatpak(),
        ),
        web: false,
        local_search: false,
        viewer: Default::default(),
        admin_servers: Vec::new(),
    };
    let model = match model::SettingsWindow::new(&text, platform) {
        Ok(m) => m,
        Err(e) => return refuse(e.to_string()),
    };
    let host = {
        let host = SettingsHost::new(
            Box::new(HttpTransport::new()),
            env.secrets.clone(),
            env.config_path.clone(),
        )
        .with_data_dir(env.data_dir.clone())
        .with_sync_services(Arc::new(|| {
            locate64_gui::sync_host::services()
                .iter()
                .cloned()
                .collect()
        }))
        .with_folder_dialog(Arc::new(NativeFolderDialog))
        .with_platform(Arc::new(NativePlatform::default()));
        Arc::new(match scheduler {
            Some(runner) => host.with_scheduler(runner),
            None => host,
        })
    };
    let ui = match SettingsWindow::new() {
        Ok(ui) => ui,
        Err(e) => return refuse(e.to_string()),
    };
    locate64_gui::app_icon::set_app_id();
    // the fixed choosers of Appearance, set once
    ui.set_theme_choices(strings(theme_labels()));
    ui.set_language_choices(strings(language_labels()));
    let lines = Rc::new(VecModel::default());
    let servers = Rc::new(VecModel::default());
    ui.set_lines(lines.clone().into());
    ui.set_servers(servers.clone().into());
    let admin_lines = Rc::new(VecModel::default());
    ui.set_admin_lines(admin_lines.clone().into());
    let user_lines = Rc::new(VecModel::default());
    ui.set_user_lines(user_lines.clone().into());
    let cred_lines = Rc::new(VecModel::default());
    let sync_lines = Rc::new(VecModel::default());
    ui.set_sync_lines(sync_lines.clone().into());
    let web_link_lines = Rc::new(VecModel::default());
    ui.set_web_link_lines(web_link_lines.clone().into());
    let remap_lines = Rc::new(VecModel::default());
    ui.set_remap_lines(remap_lines.clone().into());
    ui.set_remap_labels(remap_labels_data(&RemapLabels::new(cfg!(windows))));
    let access_lines = Rc::new(VecModel::default());
    ui.set_access_lines(access_lines.clone().into());
    let categories = Rc::new(VecModel::default());
    ui.set_categories(categories.clone().into());
    wire(&ui);
    let wizard = match FolderWizardDialog::new() {
        Ok(d) => d,
        Err(e) => return refuse(e.to_string()),
    };
    wire_wizard(&wizard);
    let add_server = match AddServerDialog::new() {
        Ok(d) => d,
        Err(e) => return refuse(e.to_string()),
    };
    wire_add_server(&add_server);
    let cred_dialog = match SessionsDialog::new() {
        Ok(d) => d,
        Err(e) => return refuse(e.to_string()),
    };
    wire_cred_dialog(&cred_dialog);
    let link_dialog = match SignInLinkDialog::new() {
        Ok(d) => d,
        Err(e) => return refuse(e.to_string()),
    };
    wire_link_dialog(&link_dialog);
    let prompt_dialog = match PromptDialog::new() {
        Ok(d) => d,
        Err(e) => return refuse(e.to_string()),
    };
    let choice_dialog = match ChoicePromptDialog::new() {
        Ok(d) => d,
        Err(e) => return refuse(e.to_string()),
    };
    wire_prompt_dialogs(&prompt_dialog, &choice_dialog);
    // The model answers with `CloseWindow`, which hides the window, or keeps
    // it open (with the close question, or until its writes are answered).
    ui.window().on_close_requested(|| {
        if OPEN.with(|o| o.borrow().is_some()) {
            dispatch(Some(Ev::CloseRequested));
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });
    let generation = NEXT.fetch_add(1, Ordering::SeqCst);
    CURRENT.store(generation, Ordering::SeqCst);
    SETTINGS_WINDOW.place(&ui, window_bounds!(ui), &env.config_dir);
    let _ = ui.show();
    if let Some(main) = env.main.upgrade() {
        locate64_gui::window_placement::show_over(&ui, &main, Over::FirstTime);
    }
    // a mark may have come back by hand while the window was closed
    let _ = worker().send(Job::ConfigChanged { host: host.clone() });
    let progress_timer = slint::Timer::default();
    progress_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        move || progress_tick(generation),
    );
    let (scan_requests, requested_scans) = channel();
    OPEN.with(|o| {
        *o.borrow_mut() = Some(Open {
            history: HistoryFile::in_dir(&env.config_dir),
            history_cleared: env.history_cleared.clone(),
            history_limit_changed: env.history_limit_changed.clone(),
            config_written: env.config_written.clone(),
            notify: env.notify.clone(),
            generation,
            model,
            host,
            ui,
            config_dir: env.config_dir.clone(),
            errors: error_list_app::Context {
                data_dir: env.data_dir.clone(),
                config_path: env.config_path.clone(),
                config_dir: env.config_dir.clone(),
                secrets: env.secrets.clone(),
            },
            stored_lists: StoredLists::default(),
            scan_requests,
            scan_requested: 0,
            left_behind: HashSet::new(),
            lines,
            servers,
            admin_lines,
            admin_shown: Vec::new(),
            admin: AdminUi::default(),
            access_lines,
            access_shown: Vec::new(),
            access: AccessUi::default(),
            user_lines,
            cred_shown: Vec::new(),
            cred: CredentialsUi::default(),
            link_dialog,
            link_serial: 0,
            link_shown: None,
            cred_dialog,
            cred_open: false,
            cred_asker: None,
            cred_serial: 0,
            cred_close: Vec::new(),
            prompt_dialog,
            choice_dialog,
            prompt_shown: None,
            pending_root: None,
            prompt_asker: None,
            prompt_answered: false,
            prompt_serial: 0,
            cred_lines,
            sync_lines,
            sync_shown: Vec::new(),
            sync_prompt: None,
            web_link_lines,
            web_link_shown: Vec::new(),
            web_link_keys: RowKeys::default(),
            remap_lines,
            remap_shown: Vec::new(),
            categories,
            wizard,
            wizard_open: false,
            add_server,
            add_server_open: false,
            add_server_asker: None,
            add_server_step: None,
            add_server_serial: 0,
            schedule_prefilled: None,
            users_shown: Vec::new(),
            users: UsersUi::default(),
            _progress_timer: progress_timer,
            shown: Vec::new(),
            pending_stop: None,
            marks: SaveMarks::default(),
            marks_timer: slint::Timer::default(),
        })
    });
    dispatch(Some(Ev::OsColorSchemeChanged(
        crate::appearance_app::os_scheme(),
    )));
    dispatch(Some(Ev::Opened));
    dispatch(Some(Ev::ScheduleStatusRequested));
    watch_config(generation, env.config_path.clone(), text);
    watch_error_lists(generation, env.data_dir.clone(), requested_scans);
}

/// Keeps the window's "Show all…" links as the data directory is: an Update
/// may be run by the schedule or the command line, or before the window opened.
fn watch_error_lists(generation: u64, data_dir: PathBuf, requests: Receiver<u64>) {
    std::thread::spawn(move || {
        watch_lists(
            ListScanner::new(data_dir),
            Duration::from_secs(2),
            move || CURRENT.load(Ordering::SeqCst) == generation,
            requests,
            move |lists| {
                let _ = slint::invoke_from_event_loop(move || {
                    if CURRENT.load(Ordering::SeqCst) == generation {
                        OPEN.with(|o| {
                            if let Some(open) = o.borrow_mut().as_mut() {
                                open.stored_lists = lists;
                            }
                        });
                        dispatch(None);
                    }
                });
            },
        )
    });
}

/// While a Server's Database updates, asks the Server for the status.
fn progress_tick(generation: u64) {
    if CURRENT.load(Ordering::SeqCst) != generation {
        return;
    }
    let servers = OPEN.with(|o| {
        o.borrow_mut()
            .as_mut()
            .map(|open| open.admin.progress_due(&open.model.view()))
            .unwrap_or_default()
    });
    for server in servers {
        dispatch(Some(Ev::ServerUpdateProgressRequested {
            server,
            now: SystemTime::now(),
        }));
    }
}

/// Sends `ConfigReloaded` when the config file changes behind the window's back.
fn watch_config(generation: u64, path: PathBuf, text: String) {
    std::thread::spawn(move || {
        watch_seen(
            ConfigPoller::new(path, text),
            Duration::from_secs(1),
            move || CURRENT.load(Ordering::SeqCst) == generation,
            move |text| {
                let _ = slint::invoke_from_event_loop(move || {
                    if CURRENT.load(Ordering::SeqCst) == generation {
                        // a mark that came back by hand lifts the block
                        OPEN.with(|o| {
                            if let Some(open) = o.borrow().as_ref() {
                                let _ = worker().send(Job::ConfigChanged {
                                    host: open.host.clone(),
                                });
                            }
                        });
                        dispatch(Some(Ev::ConfigReloaded { text }));
                    }
                });
            },
            // the file is as the window knows it: its own older writes are history
            move |text| {
                let _ = slint::invoke_from_event_loop(move || {
                    if CURRENT.load(Ordering::SeqCst) == generation {
                        dispatch(Some(Ev::ConfigObserved { text }));
                    }
                });
            },
        )
    });
}

/// The OS's light/dark preference changed: the open window's model decides
/// whether its colours follow.
pub fn os_scheme_changed(scheme: model::ColorScheme) {
    dispatch(Some(Ev::OsColorSchemeChanged(scheme)));
}

/// Remembers the size of the Settings window and of the wizard, if Settings is open (the app is
/// quitting).
pub fn remember_sizes() {
    OPEN.with(|o| {
        if let Some(open) = o.borrow().as_ref() {
            if open.wizard_open {
                WIZARD_WINDOW.remember(open.wizard.window(), &open.config_dir);
            }
            SETTINGS_WINDOW.remember(open.ui.window(), &open.config_dir);
        }
    });
}

/// Hides the window and forgets it; answers still on their way are dropped.
fn close_window() {
    CURRENT.store(0, Ordering::SeqCst);
    OPEN.with(|o| {
        if let Some(open) = o.borrow().as_ref() {
            // a browser sign-in nobody waits for any more
            open.host.cancel_sso_sign_ins();
            let _ = open.link_dialog.hide();
            let _ = open.cred_dialog.hide();
            let _ = open.prompt_dialog.hide();
            let _ = open.choice_dialog.hide();
            if open.wizard_open {
                WIZARD_WINDOW.remember(open.wizard.window(), &open.config_dir);
            }
            let _ = open.wizard.hide();
            let _ = open.add_server.hide();
            SETTINGS_WINDOW.remember(open.ui.window(), &open.config_dir);
            let _ = open.ui.hide();
        }
    });
    // the window may be inside its own callback: let go of it afterwards
    let _ = slint::invoke_from_event_loop(|| {
        if CURRENT.load(Ordering::SeqCst) == 0 {
            OPEN.with(|o| *o.borrow_mut() = None);
        }
    });
}

/// "Show all…" on line `index` of the local list, or of the Servers'.
fn show_errors(index: i32, server: bool) {
    let found = OPEN.with(|o| {
        let o = o.borrow();
        let open = o.as_ref()?;
        let index = usize::try_from(index).ok()?;
        let database = if server {
            error_list_of_admin_row(&open.admin_shown.get(index)?.0)?
        } else {
            error_list_of_row(&open.model.view(), &open.shown, index)?
        };
        Some((open.errors.clone(), database, open.ui.clone_strong()))
    });
    // opened with the window let go of
    if let Some((context, database, ui)) = found {
        error_list_app::open(&context, database, &ui);
    }
}

fn wire(ui: &SettingsWindow) {
    ui.on_close_requested(|| dispatch(Some(Ev::CloseRequested)));
    ui.on_footer_pressed(|| dispatch(Some(Ev::FooterPressed)));
    ui.on_open_errors(|i| show_errors(i, false));
    ui.on_open_server_errors(|i| show_errors(i, true));
    ui.on_line_edited(|i, value| line_event(i, |r| r.edited(value.into())));
    ui.on_line_committed(|i| line_event(i, RowRef::committed));
    ui.on_line_use_file_value(|i| line_event(i, RowRef::file_value_used));
    ui.on_line_keep_mine(|i| line_event(i, RowRef::mine_kept));
    ui.on_browse(|i| line_event(i, RowRef::browse));
    ui.on_remove_root(ask_root_removal);
    ui.on_remove_exclude(|i| line_event(i, RowRef::exclude_removed));
    ui.on_add_exclude(|i, glob| line_event(i, |r| r.exclude_added(glob.into())));
    ui.on_add_preset(|i, preset| {
        line_event(i, |r| {
            r.preset_added(match preset {
                Preset::NodeModules => ExcludePreset::NodeModules,
                Preset::Git => ExcludePreset::Git,
                Preset::Caches => ExcludePreset::Caches,
            })
        })
    });
    ui.on_remove_global(|i| line_event(i, RowRef::global_removed));
    ui.on_add_global(|i, pattern| line_event(i, |r| r.global_added(pattern.into())));
    ui.on_add_global_preset(|i| line_event(i, RowRef::global_preset));
    ui.on_update_all(|i| line_event(i, RowRef::global_update_all));
    ui.on_update_now(|i| line_event(i, RowRef::update_now));
    ui.on_update_stop(request_stop);
    ui.on_root_global(|i, value| line_event(i, |r| r.root_global(value)));
    ui.on_add_root(|i, by_picking| line_event(i, |r| r.add_root(by_picking)));
    ui.on_one_filesystem(|i, value| line_event(i, |r| r.one_filesystem(value)));
    ui.on_theme_chosen(|i| dispatch(usize::try_from(i).ok().and_then(theme_chosen)));
    ui.on_language_chosen(|i| dispatch(usize::try_from(i).ok().and_then(language_chosen)));
    ui.on_history_limit_edited(|t| dispatch(Some(Ev::HistoryLimitEdited(t.into()))));
    ui.on_history_limit_committed(|| dispatch(Some(Ev::HistoryLimitCommitted)));
    ui.on_history_limit_use_file(|| {
        dispatch(Some(Ev::FieldFileValueUsed {
            field: FieldId::HistoryLimit,
        }))
    });
    ui.on_history_limit_keep_mine(|| {
        dispatch(Some(Ev::FieldMineKept {
            field: FieldId::HistoryLimit,
        }))
    });
    ui.on_network_limit_use_file(|| {
        dispatch(Some(Ev::FieldFileValueUsed {
            field: FieldId::NetworkLimit,
        }))
    });
    ui.on_network_limit_keep_mine(|| {
        dispatch(Some(Ev::FieldMineKept {
            field: FieldId::NetworkLimit,
        }))
    });
    ui.on_history_clear(|| dispatch(Some(Ev::HistoryClearRequested)));
    ui.on_slow_link_toggled(|on| dispatch(Some(Ev::ThumbnailSlowLinkToggled(on))));
    ui.on_network_limit_edited(|t| dispatch(Some(Ev::ThumbnailNetworkLimitEdited(t.into()))));
    ui.on_network_limit_committed(|| dispatch(Some(Ev::ThumbnailNetworkLimitCommitted)));
    ui.on_mount_edited(|mount, limit| {
        dispatch(Some(Ev::ThumbnailMountLimitEdited {
            mount: mount.into(),
            limit: limit.into(),
        }))
    });
    ui.on_mount_set(|mount, limit| {
        dispatch(Some(Ev::ThumbnailMountLimitSet {
            mount: mount.into(),
            limit: limit.into(),
        }))
    });
    ui.on_mount_removed(|mount| {
        dispatch(Some(Ev::ThumbnailMountLimitRemoved {
            mount: mount.into(),
        }))
    });
    ui.on_transform_chosen(|i, choice| {
        let event = OPEN.with(|o| {
            let o = o.borrow();
            let (row, line) = o.as_ref()?.shown.get(usize::try_from(i).ok()?)?;
            row.transform_chosen(line, usize::try_from(choice).ok()?)
        });
        dispatch(event);
    });
    ui.on_remove_database(|i| line_event(i, RowRef::remove_database));
    ui.on_add_database(|| dispatch(Some(Ev::AddDatabase)));
    ui.on_admin_press(|i, act, text| {
        let text: String = text.into();
        admin_act(
            i,
            match act {
                AdminAct::AddFolder => Act::AddFolder,
                AdminAct::EditFolder => Act::EditFolder,
                AdminAct::Remove => Act::Remove,
                AdminAct::Add => Act::Add(text),
                AdminAct::Preset => Act::Preset,
                AdminAct::UpdateAll => Act::UpdateAll,
                AdminAct::UpdateNow => Act::UpdateNow,
                AdminAct::Stop => Act::Stop,
                AdminAct::Refresh => Act::Refresh,
                AdminAct::NewDatabase => Act::New,
                AdminAct::Edit => Act::Edit,
                AdminAct::Delete => Act::Delete,
                AdminAct::AddRoot => Act::AddRoot,
                AdminAct::Save => Act::Save,
                AdminAct::Cancel => Act::Cancel,
                AdminAct::ToggleHistory => Act::ToggleHistory,
            },
        )
    });
    ui.on_category_chosen(|i| dispatch_page_event(i, page::category_event));
    ui.on_admin_edited(|i, text| admin_act(i, Act::Edited(text.into())));
    ui.on_admin_selected(|i, choice| admin_act(i, Act::Chosen(choice.max(0) as usize)));
    ui.on_admin_toggled(|i, value| admin_act(i, Act::Toggled(value)));
    ui.on_user_press(|i, act| {
        if matches!(act, UiUserAct::OpenCredentials) {
            // the dialog is about to open: the keyboard comes back to this row's button
            OPEN.with(|o| {
                if let Some(open) = o.borrow_mut().as_mut() {
                    open.cred_asker = usize::try_from(i)
                        .ok()
                        .and_then(|i| open.users_shown.get(i))
                        .map(|(at, _)| at.clone());
                }
            });
        }
        user_act(
            i,
            match act {
                UiUserAct::Refresh => UserAct::Refresh,
                UiUserAct::Delete => UserAct::Delete,
                UiUserAct::OpenReset => UserAct::OpenReset,
                UiUserAct::OpenAdd => UserAct::OpenAdd,
                UiUserAct::OpenCredentials => UserAct::OpenCredentials,
            },
        )
    });
    ui.on_user_toggled(|i, disabled| user_act(i, UserAct::SetDisabled(disabled)));
    ui.on_sync_press(|i, act, on| {
        let event = OPEN.with(|o| {
            let o = o.borrow();
            let target = &o.as_ref()?.sync_shown.get(usize::try_from(i).ok()?)?.0;
            sync_event(
                target,
                match act {
                    UiSyncAct::Keep => SyncAct::Keep(on),
                    UiSyncAct::Folded => SyncAct::Folded(on),
                    UiSyncAct::Automatic => SyncAct::Automatic(on),
                    UiSyncAct::Refresh => SyncAct::Refresh,
                },
            )
        });
        dispatch(event);
    });
    ui.on_web_link_press(|i, act| {
        web_link_act(
            i,
            match act {
                UiWebLinkAct::Retry => WebLinkAct::Retry,
            },
        )
    });
    ui.on_web_link_remove(|row| web_link_row_act(row, WebLinkAct::Remove));
    ui.on_web_link_typed(|row, prefix, url| {
        web_link_row_act(
            row,
            WebLinkAct::Typed {
                prefix: prefix.into(),
                url: url.into(),
            },
        )
    });
    ui.on_web_link_committed(|row, prefix, url| {
        web_link_row_act(
            row,
            WebLinkAct::Commit {
                prefix: prefix.into(),
                url: url.into(),
            },
        )
    });
    ui.on_web_link_new_typed(|i, prefix, url| {
        web_link_act(
            i,
            WebLinkAct::NewTyped {
                prefix: prefix.into(),
                url: url.into(),
            },
        )
    });
    ui.on_web_link_test_edited(|i, text| web_link_act(i, WebLinkAct::TestEdited(text.into())));
    ui.on_web_link_added(|i, prefix, url| {
        web_link_act(
            i,
            WebLinkAct::Add {
                prefix: prefix.into(),
                url: url.into(),
            },
        )
    });
    ui.on_remap_press(|i, act| {
        remap_act(
            i,
            match act {
                UiRemapAct::Remove => RemapAct::Remove,
                UiRemapAct::MoveUp => RemapAct::MoveUp,
                UiRemapAct::MoveDown => RemapAct::MoveDown,
                UiRemapAct::Import => RemapAct::Import,
                UiRemapAct::Toggle => RemapAct::Toggle,
                UiRemapAct::ConfirmImport => RemapAct::ConfirmImport,
                UiRemapAct::CancelImport => RemapAct::CancelImport,
                UiRemapAct::DraftConfirm => RemapAct::DraftConfirm,
                UiRemapAct::DraftCancel => RemapAct::DraftCancel,
            },
        )
    });
    ui.on_remap_committed(|i, from, to| {
        remap_act(
            i,
            RemapAct::Commit {
                from: from.into(),
                to: to.into(),
            },
        )
    });
    ui.on_remap_typed(|i, from, to| {
        remap_act(
            i,
            RemapAct::Typed {
                from: from.into(),
                to: to.into(),
            },
        )
    });
    ui.on_remap_test_edited(|i, text| remap_act(i, RemapAct::TestEdited(text.into())));
    ui.on_remap_draft_target_edited(|i, text| {
        remap_act(i, RemapAct::DraftTargetEdited(text.into()))
    });
    ui.on_remap_new_edited(|i, from, to| {
        remap_act(
            i,
            RemapAct::NewEdited {
                from: from.into(),
                to: to.into(),
            },
        )
    });
    ui.on_remap_added(|i, from, to| {
        remap_act(
            i,
            RemapAct::Add {
                from: from.into(),
                to: to.into(),
            },
        )
    });
    ui.on_schedule_edited(|mode, text| {
        dispatch(Some(Ev::ScheduleTextEdited {
            request: schedule_request(ScheduleMode::from_index(mode), text.as_str()),
        }));
    });
    ui.on_schedule_mode_chosen(|mode, text| {
        dispatch(Some(Ev::ScheduleModeChosen {
            request: schedule_request(ScheduleMode::from_index(mode), text.as_str()),
        }));
    });
    ui.on_schedule_set(|mode, text| {
        dispatch(Some(Ev::ScheduleSetRequested {
            request: schedule_request(ScheduleMode::from_index(mode), text.as_str()),
        }));
    });
    ui.on_schedule_remove(|| {
        dispatch(Some(Ev::ScheduleSetRequested {
            request: schedule_request(ScheduleMode::Off, ""),
        }));
    });
    ui.on_access_press(|i, act| {
        access_act(
            i,
            match act {
                UiAccessAct::Submit => AccessAct::Submit,
                UiAccessAct::CancelEdit => AccessAct::CancelEdit,
                UiAccessAct::Edit => AccessAct::Edit,
                UiAccessAct::Delete => AccessAct::Delete,
                UiAccessAct::Preview => AccessAct::Preview,
                UiAccessAct::Browse => AccessAct::Browse,
                UiAccessAct::Enter => AccessAct::Enter,
                UiAccessAct::Up => AccessAct::Up,
                UiAccessAct::Use => AccessAct::Use,
                UiAccessAct::Close => AccessAct::Close,
            },
        )
    });
    ui.on_access_edited(|i, text| access_act(i, AccessAct::Edited(text.into())));
    ui.on_access_selected(|i, choice| access_act(i, AccessAct::Chosen(choice.max(0) as usize)));
    ui.on_open_config(|| dispatch(Some(Ev::OpenConfigFileRequested)));
    ui.on_open_data_dir(|| dispatch(Some(Ev::OpenLocalDataDirRequested)));
    ui.on_prompt_raise(raise_prompt);
    ui.on_add_server(|key, url| {
        OPEN.with(|o| {
            if let Some(open) = o.borrow_mut().as_mut() {
                open.add_server_asker = Some(key.to_string());
            }
        });
        dispatch(Some(open_add_server_event(&url)));
        // the dialog for a signed-out User's Server has the name that User had
        OPEN.with(|o| {
            if let Some(open) = o.borrow().as_ref().filter(|o| o.add_server_open) {
                let name = open
                    .model
                    .view()
                    .servers
                    .into_iter()
                    .find(|s| s.url == url.as_str() && !s.signed_in && !s.guest)
                    .map(|s| s.username);
                if let Some(name) = name {
                    open.add_server.set_user_text(name.into());
                }
            }
        });
    });
    ui.on_test_connection(|url| dispatch(Some(Ev::TestConnectionRequested { url: url.into() })));
    ui.on_sign_out(|url| dispatch(Some(Ev::SignOutRequested { url: url.into() })));
    ui.on_remove_server(|url| dispatch(Some(Ev::RemoveServerRequested { url: url.into() })));
    ui.on_trust_new_certificate(|url| dispatch(Some(trust_new_event(&url))));
}

/// "Stop" on Update line `index`: at once, or after asking when the Update
/// has run for over a minute.
fn request_stop(index: i32) {
    let step = OPEN.with(|o| {
        let o = o.borrow();
        let open = o.as_ref()?;
        let i = usize::try_from(index).ok()?;
        let (row, line) = open.shown.get(i)?;
        Some(stop_step(*row, line))
    });
    match step {
        Some(StopStep::Now(event)) => dispatch(Some(event)),
        Some(StopStep::Confirm {
            target: database,
            name,
        }) => {
            OPEN.with(|o| {
                if let Some(open) = o.borrow_mut().as_mut() {
                    open.pending_stop = Some((database, name));
                }
            });
            dispatch(None);
        }
        Some(StopStep::Nothing) | None => {}
    }
}

/// What a control on line `index` of the Server administration section does:
/// a model event, or an edit of the Database form (rendered again either way).
fn admin_act(index: i32, act: Act) {
    let event = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let open = o.as_mut()?;
        let target = open
            .admin_shown
            .get(usize::try_from(index).ok()?)?
            .0
            .clone();
        let view = open.model.view();
        open.admin.act(&target, act, &view)
    });
    dispatch(event);
}

/// What a control on line `index` of the Users part does: a model event, or
/// an edit of its add or reset form (rendered again either way).
fn user_act(index: i32, act: UserAct) {
    let event = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let open = o.as_mut()?;
        let target = open
            .users_shown
            .get(usize::try_from(index).ok()?)?
            .0
            .clone();
        let view = open.model.view();
        open.users.act(&target, act, &view)
    });
    dispatch(event);
}

/// What a control on line `index` of the credentials part does: a model
/// event.
fn cred_act(index: i32, act: CredAct) {
    let event = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let open = o.as_mut()?;
        let view = open.model.view();
        let target = match usize::try_from(index) {
            Ok(i) => open.cred_shown.get(i)?.0.clone(),
            // the dialog itself
            Err(_) => open.cred.dialog(&view)?.0,
        };
        open.cred.act(&target, act, &view)
    });
    dispatch(event);
}

/// The "Sessions and tokens" dialog's buttons; closing it by its title bar is its Close.
fn wire_cred_dialog(d: &SessionsDialog) {
    d.on_press(|i, act| {
        cred_act(
            i,
            match act {
                UiCredAct::Open => CredAct::Open,
                UiCredAct::Remove => CredAct::Remove,
                UiCredAct::SignInLink => CredAct::SignInLink,
                UiCredAct::Close => CredAct::Close,
            },
        )
    });
    d.on_raise_prompt(raise_prompt);
    // (the window is being rendered when it says so: it is taken up there)
    d.on_line_focus_lost(|i| CRED_FOCUS_LOST.with(|c| c.set(usize::try_from(i).ok())));
    d.window().on_close_requested(|| {
        cred_act(-1, CredAct::Close);
        slint::CloseRequestResponse::KeepWindowShown
    });
    let weak = d.as_weak();
    d.on_wanted_height_changed(move || {
        if let Some(d) = weak.upgrade() {
            locate64_gui::window_fit::follow_height_soon(&d, SessionsDialog::get_wanted_height);
        }
    });
}

/// The platform that copies, kept for the whole run: on X11 the clipboard's
/// content dies with its owner.
static CLIPBOARD: std::sync::OnceLock<NativePlatform> = std::sync::OnceLock::new();

/// The sign-in link dialog's buttons. Closing it by its title bar is the
/// same as its Close button.
fn wire_link_dialog(dialog: &SignInLinkDialog) {
    dialog.on_copy(link_copy);
    dialog.on_dismiss(link_dismiss);
    let weak = dialog.as_weak();
    dialog.on_wanted_height_changed(move || {
        if let Some(d) = weak.upgrade() {
            locate64_gui::window_fit::follow_height_soon(&d, SignInLinkDialog::get_wanted_height);
        }
    });
    dialog.window().on_close_requested(|| {
        link_dismiss();
        slint::CloseRequestResponse::KeepWindowShown
    });
}

/// The dialog's Close: the model forgets the link, and the next render hides
/// the dialog.
fn link_dismiss() {
    let event = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let open = o.as_mut()?;
        let target = open.link_shown.clone()?;
        let view = open.model.view();
        open.cred.act(&target, CredAct::Dismiss, &view)
    });
    dispatch(event);
}

/// The dialog's Copy: the URL goes to the clipboard the way the other
/// windows copy text; the dialog shows how it went.
fn link_copy() {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let Some(open) = o.as_mut() else { return };
        let Some(target) = open.link_shown.clone() else {
            return;
        };
        let view = open.model.view();
        open.cred.copy(&target, &view, |text| {
            CLIPBOARD
                .get_or_init(NativePlatform::default)
                .copy_paths(text)
                .is_ok()
        });
    });
    dispatch(None);
}

/// What a control on line `index` of the Access rules part does: a model
/// event, or an edit of its rule form (rendered again either way).
fn access_act(index: i32, act: AccessAct) {
    let event = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let open = o.as_mut()?;
        let target = open
            .access_shown
            .get(usize::try_from(index).ok()?)?
            .0
            .clone();
        let view = open.model.view();
        open.access.act(&target, act, &view)
    });
    dispatch(event);
}

/// Sends the model event a control on line `index` stands for.
fn line_event(index: i32, event: impl FnOnce(RowRef) -> Option<Ev>) {
    let row = OPEN.with(|o| {
        o.borrow()
            .as_ref()
            .and_then(|open| open.shown.get(index as usize).map(|(r, _)| *r))
    });
    if let Some(event) = row.and_then(event) {
        dispatch(Some(event));
    }
}

/// Hands an Update event of the host to the open Settings window, if any.
/// Must run on the UI thread.
pub fn deliver_update_event(event: Ev) {
    // the last scan may be from before what this Update wrote
    if matches!(event, Ev::UpdateFinished { .. }) {
        OPEN.with(|o| {
            if let Some(open) = o.borrow_mut().as_mut() {
                open.scan_requested += 1;
                let _ = open.scan_requests.send(open.scan_requested);
            }
        });
    }
    dispatch(Some(event));
}

thread_local! {
    /// What waits for `OPEN` to be let go of: every `show()` of a window. Showing runs the
    /// change handlers that are queued (a field that lost the keyboard commits), and they
    /// dispatch.
    static AFTER_BORROW: RefCell<VecDeque<Box<dyn FnOnce()>>> = const { RefCell::new(VecDeque::new()) };
}

fn after_borrow(run: impl FnOnce() + 'static) {
    AFTER_BORROW.with(|a| a.borrow_mut().push_back(Box::new(run)));
}

/// Runs what `after_borrow` holds. Call with `OPEN` not borrowed.
fn run_after_borrow() {
    while let Some(run) = AFTER_BORROW.with(|a| a.borrow_mut().pop_front()) {
        run();
    }
}

/// Whether the window of `generation` still wants what `wanted` asks about: a handler run by
/// an earlier `show()` may have closed it.
fn still_wanted(generation: u64, wanted: impl FnOnce(&Open) -> bool) -> bool {
    CURRENT.load(Ordering::SeqCst) == generation
        && OPEN.with(|o| o.borrow().as_ref().is_some_and(wanted))
}

/// After a render: a control that had the keyboard may be gone, and Esc with it. Once the
/// event loop is back, not from inside the handler that may belong to that very control.
fn keep_the_keyboard() {
    slint::Timer::single_shot(Duration::ZERO, || {
        let ui = OPEN.with(|o| {
            let o = o.try_borrow().ok()?;
            let open = o.as_ref()?;
            // a question's dialog has the keyboard: the blocked window keeps what it has
            (CURRENT.load(Ordering::SeqCst) == open.generation && open.prompt_shown.is_none())
                .then(|| open.ui.clone_strong())
        });
        if let Some(ui) = ui {
            locate64_gui::keyboard::keep(ui.window(), || ui.invoke_take_keyboard());
        }
    });
}

/// Feeds an event to the model (if any), renders, and queues the commands it
/// emits. Must run on the UI thread.
fn dispatch(event: Option<Ev>) {
    let wrote = matches!(event, Some(Ev::ConfigWritten { .. }));
    let (close, cred_failed) = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let Some(open) = o.as_mut() else {
            return (false, Vec::new());
        };
        // a window on its way out takes nothing more: a field that loses the keyboard as
        // it hides would write what Discard dropped
        if CURRENT.load(Ordering::SeqCst) != open.generation {
            return (false, Vec::new());
        }
        let mut close = false;
        // a commit held back behind the close question is dropped: what is typed stays in the
        // model, and the field commits it again when the keyboard next leaves it
        if let Some(event) = event.filter(|e| !open.model.holds_back(e)) {
            open.admin.observe(&event);
            open.users.observe(&event);
            open.access.observe(&event);
            open.model.send(event);
        }
        sync_forms(&mut open.model, &mut open.admin, &mut open.access);
        let mut view = open.model.view();
        // the Admin section was shown: ask each administered Server for its Databases
        let mut opened = open.admin.sections_to_open(&view);
        opened.extend(open.users.sections_to_open(&view));
        if !opened.is_empty() {
            for event in opened {
                open.model.send(event);
            }
            view = open.model.view();
        }
        open.marks.observe(&view.marks, Instant::now());
        render(open, &view);
        fade_marks(open);
        render_wizard(open, &view);
        render_add_server(open, &view);
        render_cred_dialog(open, &view);
        // a User chosen on a page that is no longer open (the search window opened another one):
        // the model forgets them after the borrow, so their dialog does not come back by itself
        // or block the dialog of another Server
        let unseen = open.cred.unseen(&view);
        if !unseen.is_empty() {
            open.cred.forget_question();
        }
        open.cred_close.extend(unseen);
        render_prompt(open, &view);
        for command in open.model.drain_commands() {
            match command {
                SettingsWindowCommand::CloseWindow => close = true,
                // the config file holds the new limit: the search window cuts its list and
                // the History file (it answers with `StoreHistory`)
                SettingsWindowCommand::HistoryLimitChanged { limit } => {
                    (open.history_limit_changed)(limit)
                }
                SettingsWindowCommand::ThemeChanged { theme } => {
                    crate::appearance_app::theme_changed(theme)
                }
                // A small file removal, done here so the search window is told only if it worked.
                SettingsWindowCommand::ClearHistory => {
                    if let Err(message) = clear_history(&open.history, || (open.history_cleared)()) {
                        tracing::error!("{message}");
                        (open.notify)(message);
                    }
                }
                // The dialog stays up as long as the user likes: it may not hold up the
                // worker's other commands.
                command @ SettingsWindowCommand::PickFolder { .. } => {
                    let (generation, host) = (open.generation, open.host.clone());
                    std::thread::spawn(move || run(generation, &host, command));
                }
                // The sign-ins (the browser one waits for minutes, a password one for a Server
                // that does not answer) run on threads of their own and are registered here,
                // in the order of the commands, before their thread starts; their cancels run
                // here too, as a flag and a lock only: a cancel queued behind the worker (held
                // up by a dead Server or a keychain prompt) could come after the next
                // sign-in to the same Server and kill it.
                command @ (SettingsWindowCommand::SsoSignIn { .. }
                | SettingsWindowCommand::SignIn { .. }
                | SettingsWindowCommand::ConnectAsGuest { .. }) => {
                    let (generation, host) = (open.generation, open.host.clone());
                    let prepared = host.prepare(&command);
                    std::thread::spawn(move || {
                        for event in host.execute_prepared(command, prepared) {
                            let host = host.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                deliver(generation, &host, event)
                            });
                        }
                    });
                }
                command @ (SettingsWindowCommand::CancelSignIn { .. }
                | SettingsWindowCommand::CancelSsoSignIn { .. }) => {
                    open.host.cancel_sign_in(&command);
                }
                // A Server that does not answer takes up to 15 s to give up, so the
                // test must not hold up the worker; it may read what an earlier
                // command (StoreSecret after a sign-in) stores, so it starts from
                // the worker, after those ran.
                // The same for the guest calls: a lookup of the typed URL, a guest
                // test and "Continue as guest" read nothing an earlier command
                // writes, and an unreachable Server must not stall the others.
                command @ (SettingsWindowCommand::TestConnection { .. }
                | SettingsWindowCommand::LookUpServerInfo { .. }
                | SettingsWindowCommand::TestGuestConnection { .. }
                // the same for listing a Server's Databases
                | SettingsWindowCommand::FetchSyncDatabases { .. }
                // a Server folder may take a while to list
                | SettingsWindowCommand::BrowseFolder { .. }) => {
                    let _ = worker().send(Job::Spawn {
                        generation: open.generation,
                        host: open.host.clone(),
                        command,
                    });
                }
                command => {
                    let _ = worker().send(Job::Run {
                        generation: open.generation,
                        host: open.host.clone(),
                        command,
                    });
                }
            }
        }
        (close, std::mem::take(&mut open.cred_close))
    });
    run_after_borrow();
    keep_the_keyboard();
    for server in cred_failed {
        dispatch(Some(Ev::AdminCredentialsClosed { server }));
    }
    if wrote {
        // after the borrow of the window: the callback may dispatch to others
        let hook = OPEN.with(|o| o.borrow().as_ref().map(|open| open.config_written.clone()));
        if let Some(hook) = hook {
            hook();
        }
    }
    if close {
        close_window();
    }
}

/// Renders again when the next "Saved" on show is due to fade.
fn fade_marks(open: &Open) {
    let Some(at) = open.marks.next_expiry() else {
        return;
    };
    let generation = open.generation;
    open.marks_timer.start(
        slint::TimerMode::SingleShot,
        at.saturating_duration_since(Instant::now()),
        move || {
            if CURRENT.load(Ordering::SeqCst) == generation {
                dispatch(None);
            }
        },
    );
}

/// The mark of a place that stands for the controls `keys`.
fn mark(marks: &SaveMarks, keys: &[SavedKey]) -> MarkData {
    let drawn = marks.draw(keys);
    MarkData {
        saving: drawn.saving,
        saved: drawn.saved,
    }
}

fn render(open: &mut Open, view: &model::ViewState) {
    let ui = &open.ui;
    ui.set_dark(view.appearance.color_scheme == model::ColorScheme::Dark);
    let text = |m: &Option<model::Message>| -> slint::SharedString {
        m.as_ref().map(message_text).unwrap_or_default().into()
    };
    let mut shown = if page::shows(view, Sec::Databases) {
        lines(view)
    } else {
        Vec::new()
    };
    offer_error_lists(
        &mut shown,
        view,
        &open.stored_lists,
        open.scan_requested,
        &mut open.left_behind,
    );
    let old_keys: Vec<RowRef> = open.shown.iter().map(|(r, _)| *r).collect();
    sync_keyed_rows(
        &open.lines,
        &old_keys,
        shown
            .iter()
            .map(|(r, l)| {
                let update = update_props(l.update.as_ref());
                (
                    *r,
                    SettingsLine {
                        mark: mark(&open.marks, &local_line_keys(*r, l)),
                        kind: match l.kind {
                            LineKind::DatabaseName => UiKind::DatabaseName,
                            LineKind::ScanPath => UiKind::ScanPath,
                            LineKind::PublishedPath => UiKind::PublishedPath,
                            LineKind::Exclude => UiKind::Exclude,
                            LineKind::RootTools => UiKind::RootTools,
                            LineKind::DatabaseTools => UiKind::DatabaseTools,
                            LineKind::GlobalHeader => UiKind::GlobalHeader,
                            LineKind::GlobalPattern => UiKind::GlobalPattern,
                            LineKind::GlobalTools => UiKind::GlobalTools,
                            LineKind::RootGlobal => UiKind::RootGlobal,
                            LineKind::UpdateTools => UiKind::UpdateTools,
                            LineKind::Transform => UiKind::Transform,
                        },
                        text: l.text.clone().into(),
                        error: l.error.clone().into(),
                        note: l.note.clone().into(),
                        conflicted: l.conflict.is_some(),
                        conflict: l.conflict.clone().unwrap_or_default().into(),
                        published_is_default: l.published_is_default,
                        one_filesystem: l.one_filesystem,
                        global_exclude: l.global_exclude,
                        update_all_enabled: l.update_all_enabled,
                        choice: l.choice as i32,
                        choices: strings(l.choices.iter().map(String::as_str)),
                        custom_id_shown: l.custom_id_shown,
                        can_start: update.can_start,
                        can_stop: update.can_stop,
                        update_line: update.line,
                        fields: update.fields,
                        last: update.last,
                        last_errors: update.last_errors,
                        show_errors: update.show_errors,
                        failure: update.failure,
                    },
                )
            })
            .collect(),
    );
    // A pending Stop confirmation ends with its Update.
    if let Some((id, _)) = &open.pending_stop
        && confirmed_stop(&shown, *id).is_none()
    {
        open.pending_stop = None;
    }
    // so does the question of a Root's removal
    if let Some((row, _)) = &open.pending_root
        && !shown.iter().any(|(r, _)| r == row)
    {
        open.pending_root = None;
    }
    open.shown = shown;
    let admin_shown: Vec<_> = open
        .admin
        .lines(view)
        .into_iter()
        .filter(|(r, l)| page::admin_line_shown(view, r, l))
        .collect();
    sync_rows(
        &open.admin_lines,
        admin_shown
            .iter()
            .map(|(r, l)| {
                let mut mark = mark(&open.marks, &admin_line_keys(r));
                // the Public URL's status line says that it is being saved
                mark.saving &= l.kind != AdminKind::PublicUrl;
                AdminLineData {
                    mark,
                    ..admin_line_data(l)
                }
            })
            .collect(),
    );
    open.admin_shown = admin_shown;
    let users_shown: Vec<_> = open
        .users
        .lines(view)
        .into_iter()
        .filter(|(r, _)| page::server_section_shown(view, Sec::Admin, &r.server))
        .collect();
    sync_rows(
        &open.user_lines,
        users_shown
            .iter()
            .map(|(r, l)| UserLineData {
                mark: mark(&open.marks, &user_line_keys(r)),
                ..user_line_data(l)
            })
            .collect(),
    );
    open.users_shown = users_shown;
    let sync_shown = if page::shows(view, Sec::Servers) {
        sync_lines_of(view)
    } else {
        Vec::new()
    };
    sync_rows(
        &open.sync_lines,
        sync_shown
            .iter()
            .map(|(r, l)| SyncLineData {
                mark: mark(&open.marks, &sync_line_keys(r)),
                ..sync_line_data(l)
            })
            .collect(),
    );
    open.sync_shown = sync_shown;
    open.sync_prompt = removal_prompt(view);
    open.ui.set_web_links_note(web_links_note(view).into());
    let web_link_shown = if page::shows(view, Sec::WebLinks) {
        web_link_lines_of(view)
    } else {
        Vec::new()
    };
    // by identity: a field being typed in stays with its row when the lists are read anew
    let old_keys: Vec<(WebLinkRef, WebLinkKind)> = open
        .web_link_shown
        .iter()
        .map(|(r, l)| (r.clone(), l.kind))
        .collect();
    sync_keyed_rows(
        &open.web_link_lines,
        &old_keys,
        web_link_shown
            .iter()
            .map(|(r, l)| {
                let row_id = match l.kind {
                    WebLinkKind::Row => open.web_link_keys.key(r),
                    _ => -1,
                };
                let keys = match (r.scope, r.id) {
                    (Some(scope), Some(id)) => vec![SavedKey::WebLink {
                        server: r.server.clone(),
                        scope,
                        id,
                    }],
                    _ => Vec::new(),
                };
                let data = WebLinkLineData {
                    mark: mark(&open.marks, &keys),
                    ..web_link_line_data(l, row_id)
                };
                ((r.clone(), l.kind), data)
            })
            .collect(),
    );
    open.web_link_shown = web_link_shown;
    let remap_shown = if page::shows(view, Sec::Remap) {
        remap_lines_of(view)
    } else {
        Vec::new()
    };
    sync_rows(
        &open.remap_lines,
        remap_shown
            .iter()
            .map(|(r, l)| {
                let keys = match (l.kind, r.index) {
                    (RemapKind::Row, Some(i)) => remap_rule_keys(view, &r.server, i),
                    _ => Vec::new(),
                };
                RemapLineData {
                    mark: mark(&open.marks, &keys),
                    ..remap_line_data(l)
                }
            })
            .collect(),
    );
    open.remap_shown = remap_shown;
    let cred_shown: Vec<_> = open
        .cred
        .lines(view)
        .into_iter()
        .filter(|(r, _)| page::server_section_shown(view, Sec::Admin, &r.server))
        .collect();
    sync_rows(
        &open.cred_lines,
        cred_shown.iter().map(|(_, l)| cred_line_data(l)).collect(),
    );
    if open.cred_shown != cred_shown {
        // its content changed: the dialog follows the height it wants (not while the user resizes)
        CRED_RESIZE_PENDING.with(|r| r.set(true));
    }
    open.cred_shown = cred_shown;
    if open.cred_open {
        // a line that had the keyboard may be a note now: Close has it, or the nearest line
        open.cred_dialog.invoke_check_focus();
        if let Some(lost) = CRED_FOCUS_LOST.with(|c| c.take())
            && let Some(near) = nearest_action(&open.cred_shown, lost)
        {
            open.cred_dialog
                .invoke_focus_row(format!("creds:{near}").into());
        }
    }
    match open.cred.link_dialog(view) {
        Some((target, l)) => {
            let d = &open.link_dialog;
            // a link of another Server, User or expiry raises the window again
            let fresh = d.get_url().as_str() != l.url
                || d.get_note().as_str() != l.note
                || open.link_shown.as_ref() != Some(&target);
            d.set_dark(ui.get_dark());
            d.set_prompt(l.prompt.into());
            d.set_url(l.url.into());
            d.set_note(l.note.into());
            d.set_copy_note(l.copy_note.into());
            if fresh {
                open.link_serial += 1;
                d.set_opened(open.link_serial);
                // at the size of its content (not the one it was last left with), and the
                // keyboard on its Close
                let (generation, d, ui) = (open.generation, d.clone_strong(), ui.clone_strong());
                after_borrow(move || {
                    if !still_wanted(generation, |open| open.link_shown.is_some()) {
                        return;
                    }
                    match show_fitted(
                        d.window(),
                        d.get_wanted_width(),
                        || d.get_wanted_height(),
                        || d.show(),
                    ) {
                        Ok(()) => locate64_gui::window_placement::show_over(&d, &ui, Over::Owned),
                        Err(e) => tracing::error!("cannot show the sign-in link dialog: {e}"),
                    }
                });
            }
            open.link_shown = Some(target);
        }
        None => {
            if open.link_shown.take().is_some() {
                let _ = open.link_dialog.hide();
            }
        }
    }
    render_schedule(ui, &mut open.schedule_prefilled, view);
    render_page(open, view);
    render_prefs(ui, &open.marks, view);
    let single = |key| mark(&open.marks, &[key]);
    ui.set_theme_mark(single(SavedKey::Theme));
    ui.set_language_mark(single(SavedKey::Language));
    ui.set_history_mark(single(SavedKey::Field(FieldId::HistoryLimit)));
    ui.set_network_mark(single(SavedKey::Field(FieldId::NetworkLimit)));
    ui.set_slow_link_mark(single(SavedKey::SlowLink));
    ui.set_schedule_mark(single(SavedKey::Schedule));
    let shown = footer(view);
    ui.set_footer_label(shown.label.into());
    ui.set_footer_save(shown.save);
    ui.set_footer_status(shown.status.into());
    ui.set_close_asked(view.close_question.is_some());
    let access_shown: Vec<_> = open
        .access
        .lines(view)
        .into_iter()
        .filter(|(r, _)| page::server_section_shown(view, Sec::Admin, &r.server))
        .collect();
    sync_rows(
        &open.access_lines,
        access_shown
            .iter()
            .map(|(_, l)| access_line_data(l))
            .collect(),
    );
    open.access_shown = access_shown;
    sync_rows(
        &open.servers,
        view.servers
            .iter()
            .map(|s| ServerRowData {
                url: s.url.clone().into(),
                title: server_title(&s.url, &s.username, s.signed_in, s.guest).into(),
                status: connection_text(&s.connection).into(),
                test_enabled: s.test_enabled,
                sign_out_enabled: s.sign_out_enabled,
                remove_enabled: s.remove_enabled,
                guest: s.guest,
                signed_out: !s.guest && !s.signed_in,
                certificate_changed: changed_notice(s.certificate_changed.as_ref()).into(),
            })
            .collect(),
    );
    ui.set_form_errors(
        view.form_errors
            .iter()
            .map(message_text)
            .collect::<Vec<_>>()
            .join("\n")
            .into(),
    );
    ui.set_config_error(text(&view.config_write_error));
    ui.set_external_error(text(&view.external_config_error));
    ui.set_servers_error(text(&view.servers_error));
    ui.set_open_config_enabled(view.open_config_enabled);
    ui.set_local_data_dir(
        view.local_data_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
            .into(),
    );
}

/// An Update block as the Slint properties of an Update line.
struct UpdateProps {
    can_start: bool,
    can_stop: bool,
    line: slint::SharedString,
    fields: slint::ModelRc<UpdateFieldData>,
    last: slint::SharedString,
    last_errors: slint::SharedString,
    show_errors: bool,
    failure: slint::SharedString,
}

fn update_props(block: Option<&UpdateBlock>) -> UpdateProps {
    let text = |f: fn(&UpdateBlock) -> &String| -> slint::SharedString {
        block.map(|u| f(u).clone()).unwrap_or_default().into()
    };
    UpdateProps {
        can_start: block.is_some_and(|u| u.can_start),
        can_stop: block.is_some_and(|u| u.can_stop),
        line: text(|u| &u.line),
        fields: slint::ModelRc::new(slint::VecModel::from(
            block
                .iter()
                .flat_map(|u| &u.fields)
                .map(|(label, value)| UpdateFieldData {
                    label: label.clone().into(),
                    value: value.clone().into(),
                })
                .collect::<Vec<_>>(),
        )),
        last: text(|u| &u.last),
        last_errors: text(|u| &u.last_errors),
        show_errors: block.is_some_and(|u| u.show_errors),
        failure: text(|u| &u.failure),
    }
}

fn access_line_data(l: &AccessLine) -> AccessLineData {
    AccessLineData {
        kind: match l.kind {
            AccessKind::Server => UiAccessKind::Server,
            AccessKind::UserChoice => UiAccessKind::UserChoice,
            AccessKind::DatabaseFilter => UiAccessKind::DatabaseFilter,
            AccessKind::Error => UiAccessKind::Error,
            AccessKind::Managed => UiAccessKind::Managed,
            AccessKind::Explain => UiAccessKind::Explain,
            AccessKind::Rule => UiAccessKind::Rule,
            AccessKind::FormHeader => UiAccessKind::FormHeader,
            AccessKind::FormDatabase => UiAccessKind::FormDatabase,
            AccessKind::FormPath => UiAccessKind::FormPath,
            AccessKind::FormEffect => UiAccessKind::FormEffect,
            AccessKind::FormPermission => UiAccessKind::FormPermission,
            AccessKind::FormTools => UiAccessKind::FormTools,
            AccessKind::PreviewTools => UiAccessKind::PreviewTools,
            AccessKind::PreviewDatabase => UiAccessKind::PreviewDatabase,
            AccessKind::PreviewNode => UiAccessKind::PreviewNode,
            AccessKind::PickerHeader => UiAccessKind::PickerHeader,
            AccessKind::PickerChild => UiAccessKind::PickerChild,
            AccessKind::PickerNote => UiAccessKind::PickerNote,
        },
        text: l.text.clone().into(),
        note: l.note.clone().into(),
        error: l.error.clone().into(),
        choices: strings(l.choices.iter().map(String::as_str)),
        choice: l.choice as i32,
        enabled: l.enabled,
        loading: l.loading,
        picker_open: l.picker_open,
        can_browse: l.can_browse,
        can_go_up: l.can_go_up,
        denied: l.denied,
        editing: l.editing,
        saves: l.saves,
        depth: l.depth as i32,
        database: l.database.clone().into(),
        status: l.status.clone().into(),
    }
}

/// The user answered the deletion offer the prompt shows.
fn sync_answer(answer: Answer) {
    let event = OPEN.with(|o| Some(o.borrow().as_ref()?.sync_prompt.as_ref()?.answer(answer)));
    dispatch(event);
}

fn sync_line_data(l: &SyncLine) -> SyncLineData {
    SyncLineData {
        mark: Default::default(),
        kind: match l.kind {
            SyncKind::Server => UiSyncKind::Server,
            SyncKind::Database => UiSyncKind::Database,
            SyncKind::Error => UiSyncKind::Error,
            SyncKind::Loading => UiSyncKind::Loading,
        },
        text: l.text.clone().into(),
        size: l.size.clone().into(),
        error: l.error.clone().into(),
        keep: l.keep,
        show_folded: l.show_folded,
        folded: l.folded,
        automatic: l.automatic,
        options_enabled: l.options_enabled,
    }
}

fn cred_line_data(l: &CredLine) -> CredLineData {
    CredLineData {
        kind: match l.kind {
            CredKind::Heading => UiCredKind::Heading,
            CredKind::Note => UiCredKind::Note,
            CredKind::Token => UiCredKind::Token,
            CredKind::Session => UiCredKind::Session,
        },
        text: l.text.clone().into(),
        note: l.note.clone().into(),
    }
}

fn user_line_data(l: &UserLine) -> UserLineData {
    UserLineData {
        mark: Default::default(),
        kind: match l.kind {
            UserKind::Server => UiUserKind::Server,
            UserKind::User => UiUserKind::User,
            UserKind::DeleteConfirm => UiUserKind::DeleteConfirm,
            UserKind::Reset => UiUserKind::Reset,
            UserKind::AddName => UiUserKind::AddName,
            UserKind::AddPassword => UiUserKind::AddPassword,
        },
        text: l.text.clone().into(),
        is_admin: l.is_admin,
        reason: l.reason.clone().into(),
        error: l.error.clone().into(),
        busy: l.busy,
        disabled: l.disabled,
        show_disable: l.show_disable,
        show_delete: l.show_delete,
        can_disable: l.can_disable,
        can_delete: l.can_delete,
        can_reset: l.can_reset,
    }
}

fn admin_line_data(l: &AdminLine) -> AdminLineData {
    let update = update_props(l.update.as_ref());
    AdminLineData {
        mark: Default::default(),
        kind: match l.kind {
            AdminKind::Root => UiAdminKind::Root,
            AdminKind::PublicUrl => UiAdminKind::PublicUrl,
            AdminKind::Server => UiAdminKind::Server,
            AdminKind::GlobalHeader => UiAdminKind::GlobalHeader,
            AdminKind::GlobalPattern => UiAdminKind::GlobalPattern,
            AdminKind::GlobalTools => UiAdminKind::GlobalTools,
            AdminKind::Database => UiAdminKind::Database,
            AdminKind::DeleteConfirm => UiAdminKind::DeleteConfirm,
            AdminKind::Update => UiAdminKind::Update,
            AdminKind::NewDatabase => UiAdminKind::NewDatabase,
            AdminKind::FormHeader => UiAdminKind::FormHeader,
            AdminKind::FormName => UiAdminKind::FormName,
            AdminKind::FormSchedule => UiAdminKind::FormSchedule,
            AdminKind::FormOneFilesystem => UiAdminKind::FormOneFilesystem,
            AdminKind::FormScan => UiAdminKind::FormScan,
            AdminKind::FormPublished => UiAdminKind::FormPublished,
            AdminKind::FormGlobal => UiAdminKind::FormGlobal,
            AdminKind::FormExclude => UiAdminKind::FormExclude,
            AdminKind::FormRootTools => UiAdminKind::FormRootTools,
            AdminKind::FormTools => UiAdminKind::FormTools,
            AdminKind::FormTransform => UiAdminKind::FormTransform,
            AdminKind::History => UiAdminKind::History,
        },
        text: l.text.clone().into(),
        error: l.error.clone().into(),
        note: l.note.clone().into(),
        reason: l.reason.clone().into(),
        checked: l.checked,
        enabled: l.enabled,
        enabled_extra: l.enabled_extra,
        busy: l.busy,
        choice: l.choice as i32,
        choices: strings(l.choices.iter().map(String::as_str)),
        custom_id_shown: l.custom_id_shown,
        can_start: update.can_start,
        can_stop: update.can_stop,
        update_line: update.line,
        fields: update.fields,
        last: update.last,
        last_errors: update.last_errors,
        show_errors: update.show_errors,
        failure: update.failure,
        history: slint::ModelRc::new(VecModel::from(
            l.history
                .iter()
                .map(|e| HistoryEntryData {
                    show_errors: e.show_errors,
                    head: e.head.clone().into(),
                    detail: e.detail.clone().into(),
                    failed: e.failed,
                })
                .collect::<Vec<_>>(),
        )),
    }
}

/// The `locate64 schedule` runner, when the CLI binary sits next to the GUI
/// and its OS has a timer backend (systemd on Linux, Task Scheduler on Windows).
fn schedule_runner(env: &Environment) -> Option<Arc<dyn ScheduleRunner>> {
    // A Flatpak has no host `locate64` for a timer to run.
    if !cfg!(any(target_os = "linux", windows)) || locate64_gui::protocol::in_flatpak() {
        return None;
    }
    let exe = ExeRunner::cli_next_to(&std::env::current_exe().ok()?);
    exe.is_file().then(|| {
        Arc::new(ExeScheduleRunner::new(
            exe,
            env.config_path.clone(),
            env.data_dir.clone(),
        )) as Arc<dyn ScheduleRunner>
    })
}

/// The Schedule section: its lines, and the controls (see
/// `settings_schedule::fields`).
fn render_schedule(
    ui: &SettingsWindow,
    prefilled: &mut Option<model::ScheduleStatus>,
    view: &model::ViewState,
) {
    let b = schedule_block(view);
    ui.set_schedule_unavailable(b.unavailable.into());
    ui.set_schedule_controls(b.controls);
    ui.set_schedule_status(b.status.into());
    ui.set_schedule_error(b.error.into());
    ui.set_schedule_remove_enabled(b.remove_enabled);
    if let Some((mode, text)) = schedule_fields(view, prefilled) {
        ui.set_schedule_mode_value(mode.index());
        ui.set_schedule_text_value(text.into());
    }
}

/// The Appearance, History and Thumbnails parts and the SSO line.
fn render_prefs(ui: &SettingsWindow, marks: &SaveMarks, view: &model::ViewState) {
    let b = prefs_block(view);
    ui.set_theme_choice(b.theme_choice as i32);
    ui.set_language_choice(b.language_choice as i32);
    ui.set_history_limit(b.history_limit.into());
    ui.set_history_error(b.history_error.into());
    ui.set_history_conflict(b.history_conflict.into());
    ui.set_thumbnails_shown(b.thumbnails.is_some() && page::shows(view, Sec::Thumbnails));
    let t = b.thumbnails.unwrap_or_default();
    ui.set_slow_link(t.slow_link);
    ui.set_network_limit(t.network_limit.into());
    ui.set_network_error(t.network_error.into());
    ui.set_network_conflict(t.network_conflict.into());
    ui.set_mount_error(t.error.into());
    ui.set_mount_new(t.new_mount.into());
    ui.set_mount_new_limit(t.new_limit.into());
    ui.set_mounts(slint::ModelRc::new(VecModel::from(
        t.mounts
            .into_iter()
            .map(|(mount, limit)| MountLimitData {
                mark: self::mark(marks, &[SavedKey::MountLimit(mount.clone())]),
                mount: mount.into(),
                limit: limit.into(),
            })
            .collect::<Vec<_>>(),
    )));
}

fn web_link_line_data(l: &WebLinkLine, row_id: i32) -> WebLinkLineData {
    WebLinkLineData {
        mark: Default::default(),
        kind: match l.kind {
            WebLinkKind::Server => UiWebLinkKind::Server,
            WebLinkKind::Loading => UiWebLinkKind::Loading,
            WebLinkKind::LoadError => UiWebLinkKind::LoadError,
            WebLinkKind::Heading => UiWebLinkKind::Heading,
            WebLinkKind::Row => UiWebLinkKind::Row,
            WebLinkKind::AddForm => UiWebLinkKind::AddForm,
            WebLinkKind::Status => UiWebLinkKind::Status,
            WebLinkKind::TestPath => UiWebLinkKind::TestPath,
            WebLinkKind::TestResult => UiWebLinkKind::TestResult,
        },
        text: l.text.clone().into(),
        prefix: l.prefix.clone().into(),
        url: l.url.clone().into(),
        prefix_error: l.prefix_error.clone().into(),
        url_error: l.url_error.clone().into(),
        note: l.note.clone().into(),
        editable: l.editable,
        matched: l.matched,
        focus_url: l.focus_url,
        saving: l.saving,
        row_id,
    }
}

fn remap_labels_data(l: &RemapLabels) -> RemapLabelsData {
    RemapLabelsData {
        title: l.title.clone().into(),
        from: l.from.clone().into(),
        to: l.to.clone().into(),
        add: l.add.clone().into(),
        test: l.test.clone().into(),
        import_selected: l.import_selected.clone().into(),
        remove: l.remove.clone().into(),
        move_up: l.move_up.clone().into(),
        move_down: l.move_down.clone().into(),
        cancel: l.cancel.clone().into(),
        placeholder_from: l.placeholder_from.clone().into(),
        placeholder_test: l.placeholder_test.clone().into(),
        matched: l.matched.clone().into(),
        placeholder_to: l.placeholder_to.clone().into(),
    }
}

fn remap_line_data(l: &RemapLine) -> RemapLineData {
    RemapLineData {
        mark: Default::default(),
        kind: match l.kind {
            RemapKind::Intro => UiRemapKind::Intro,
            RemapKind::Draft => UiRemapKind::Draft,
            RemapKind::Server => UiRemapKind::Server,
            RemapKind::ConfigError => UiRemapKind::ConfigError,
            RemapKind::Row => UiRemapKind::Row,
            RemapKind::AddForm => UiRemapKind::AddForm,
            RemapKind::Error => UiRemapKind::Error,
            RemapKind::TestPath => UiRemapKind::TestPath,
            RemapKind::TestResult => UiRemapKind::TestResult,
            RemapKind::ImportTools => UiRemapKind::ImportTools,
            RemapKind::Suggestion => UiRemapKind::Suggestion,
            RemapKind::ImportActions => UiRemapKind::ImportActions,
            RemapKind::SuggestionsHeading => UiRemapKind::SuggestionsHeading,
        },
        text: l.text.clone().into(),
        from: l.from.clone().into(),
        to: l.to.clone().into(),
        note: l.note.clone().into(),
        warning: l.warning.clone().into(),
        matched: l.matched,
        can_up: l.can_up,
        can_down: l.can_down,
        enabled: l.enabled,
        selected: l.selected,
        busy: l.busy,
        focus_serial: i32::try_from(l.focus_serial).unwrap_or(i32::MAX),
    }
}

/// Sends the model event the control of Remap rules line `i` stands for.
fn remap_act(i: i32, act: RemapAct) {
    let event = OPEN.with(|o| {
        let o = o.borrow();
        let target = o.as_ref()?.remap_shown.get(usize::try_from(i).ok()?)?;
        remap_event(target, act)
    });
    dispatch(event);
}

/// A control of a row, which hands back the row's number.
fn web_link_row_act(row: i32, act: WebLinkAct) {
    let event = OPEN.with(|o| {
        let o = o.borrow();
        let open = o.as_ref()?;
        let target = open.web_link_keys.row(&open.web_link_shown, row)?;
        web_link_event(target, act)
    });
    dispatch(event);
}

/// Sends the model event the control of Web links line `i` stands for.
fn web_link_act(i: i32, act: WebLinkAct) {
    let event = OPEN.with(|o| {
        let o = o.borrow();
        let target = o.as_ref()?.web_link_shown.get(usize::try_from(i).ok()?)?;
        web_link_event(target, act)
    });
    dispatch(event);
}

/// The category list and which sections the open category puts on the page.
fn render_page(open: &Open, view: &model::ViewState) {
    sync_rows(
        &open.categories,
        page::category_rows(view)
            .into_iter()
            .map(|r| CategoryRowData {
                label: r.label.into(),
                note: r.note.into(),
                selected: r.selected,
            })
            .collect(),
    );
    let ui = &open.ui;
    ui.set_show_databases(page::shows(view, Sec::Databases));
    ui.set_show_schedule(page::shows(view, Sec::Schedule));
    ui.set_show_servers(page::shows(view, Sec::Servers));
    ui.set_admin_heading(if page::shows(view, Sec::ServerDatabases) {
        "Server Databases".into()
    } else {
        Default::default()
    });
    ui.set_show_appearance(page::shows(view, Sec::Appearance));
    ui.set_show_history(page::shows(view, Sec::History));
}

/// Shows the wizard's window while the model has it open, and hides it after.
/// Lists are updated in place, so that a field being typed in keeps its focus.
fn render_wizard(open: &mut Open, view: &model::ViewState) {
    let Some(p) = wizard_page::page(view) else {
        if std::mem::take(&mut open.wizard_open) {
            WIZARD_WINDOW.remember(open.wizard.window(), &open.config_dir);
            let _ = open.wizard.hide();
        }
        return;
    };
    let d = &open.wizard;
    let strs = |current: slint::ModelRc<slint::SharedString>, v: &[String]| {
        sync_model(&current, v.iter().map(|s| s.as_str().into()).collect())
    };
    d.set_dark(open.ui.get_dark());
    d.set_title_text(p.title.into());
    d.set_server(p.server.into());
    d.set_step(p.step as i32);
    d.set_steps(strs(d.get_steps(), &p.steps));
    d.set_can_back(p.can_back);
    d.set_can_next(p.can_next);
    d.set_can_finish(p.can_finish);
    d.set_finishing(p.finishing);
    d.set_reason(p.reason.into());
    d.set_error(p.error.into());
    let f = p.folder;
    d.set_folder_path(f.path.into());
    d.set_folder_loading(f.loading);
    d.set_folder_error(f.error.into());
    d.set_crumbs(sync_model(
        &d.get_crumbs(),
        f.crumbs
            .into_iter()
            .map(|c| CrumbData {
                name: c.name.into(),
                path: c.path.into(),
            })
            .collect(),
    ));
    d.set_can_up(f.can_up);
    d.set_entries(sync_model(
        &d.get_entries(),
        f.entries
            .into_iter()
            .map(|e| FolderRowData {
                name: e.name.into(),
                note: e.note.into(),
            })
            .collect(),
    ));
    d.set_truncated(f.truncated.into());
    d.set_folder_server_error(f.server_error.into());
    let w = p.where_it_shows;
    d.set_source_choices(strs(d.get_source_choices(), &w.choices));
    d.set_source_choice(w.choice as i32);
    d.set_source_locked(w.locked);
    d.set_new_name(w.new_name.into());
    d.set_new_name_error(w.new_name_error.into());
    d.set_published(w.published.into());
    d.set_published_error(w.published_error.into());
    d.set_example(w.example.into());
    d.set_where_server_error(w.server_error.into());
    let k = p.skip;
    d.set_presets(sync_model(
        &d.get_presets(),
        k.presets
            .into_iter()
            .map(|(name, on)| PresetData {
                name: name.into(),
                on,
            })
            .collect(),
    ));
    d.set_patterns(strs(d.get_patterns(), &k.patterns));
    d.set_add_text(k.add_text.into());
    d.set_add_error(k.add_error.into());
    d.set_sample(strs(d.get_sample(), &k.sample));
    d.set_sample_note(k.sample_note.into());
    d.set_skip_server_error(k.server_error.into());
    let l = p.link;
    d.set_link_prefix(l.prefix.into());
    d.set_link_url(l.url.into());
    d.set_link_prefix_error(l.prefix_error.into());
    d.set_link_url_error(l.url_error.into());
    d.set_link_note(l.note.into());
    d.set_link_server_error(l.server_error.into());
    if !open.wizard_open {
        open.wizard_open = true;
        WIZARD_WINDOW.place(d, window_bounds!(d), &open.config_dir);
        let (generation, d, ui) = (open.generation, d.clone_strong(), open.ui.clone_strong());
        after_borrow(move || {
            if still_wanted(generation, |open| open.wizard_open) {
                let _ = d.show();
                locate64_gui::window_placement::show_over(&d, &ui, Over::Owned);
            }
        });
    }
}

/// Shows the Add Server dialog while the model has it open, and hides it after. When it goes, the
/// Settings window comes forward and the keyboard returns to the button that opened it. The
/// dialog is emptied when it goes, so a typed password is not kept.
fn render_add_server(open: &mut Open, view: &model::ViewState) {
    let d = &open.add_server;
    let Some(p) = add_server_page(view) else {
        if std::mem::take(&mut open.add_server_open) {
            let _ = d.hide();
            d.set_step(0);
            d.set_password_offered(false);
            d.set_sso_offered(false);
            d.set_guest_offered(false);
            // what was typed goes with the dialog, whether or not its fields are still on screen
            d.set_password_text("".into());
            d.set_user_text("".into());
            d.set_blocked(false);
            open.add_server_step = None;
            // Settings take input again before the keyboard goes back to the asking row (a
            // question that is still up keeps it blocked)
            open.ui.set_prompt_open(settings_blocked(open));
            focus_window(open.ui.window());
            open.ui.invoke_take_keyboard();
            if let Some(key) = open.add_server_asker.take() {
                open.ui.invoke_focus_row(key.into());
            }
        }
        return;
    };
    d.set_dark(open.ui.get_dark());
    d.set_step(p.step);
    d.set_url_text(p.url_text.into());
    d.set_url_error(p.url_error.into());
    d.set_server(p.server.into());
    d.set_reason(p.reason.into());
    d.set_password_offered(p.password);
    d.set_sso_offered(p.sso);
    d.set_guest_offered(p.guest);
    d.set_sign_in_error(p.sign_in_error.into());
    d.set_token_note(p.token_note.into());
    d.set_signing_in(p.signing_in);
    d.set_sso_waiting(p.sso_waiting);
    d.set_waiting_text(p.waiting_text.into());
    d.set_sign_in_label(p.sign_in_label.into());
    if p.step != 2 {
        d.set_password_text("".into());
    }
    if !open.add_server_open {
        open.add_server_open = true;
        open.add_server_step = Some(p.step);
        RESIZE_PENDING.with(|r| r.set(false));
        open.add_server_serial += 1;
        d.set_opened(open.add_server_serial);
        // Settings are blocked behind the dialog
        open.ui.set_prompt_open(true);
        // it opens at the size of its step, not at the one it was last left with
        let (generation, d, ui) = (open.generation, d.clone_strong(), open.ui.clone_strong());
        after_borrow(move || {
            if !still_wanted(generation, |open| open.add_server_open) {
                return;
            }
            match show_fitted(
                d.window(),
                d.get_wanted_width(),
                || d.get_wanted_height(),
                || d.show(),
            ) {
                Ok(()) => locate64_gui::window_placement::show_over(&d, &ui, Over::Owned),
                Err(e) => {
                    tracing::error!("cannot show the Add Server dialog: {e}");
                    // nothing is up: Settings are not blocked, and the model is told
                    OPEN.with(|o| {
                        if let Some(open) = o.borrow_mut().as_mut() {
                            open.add_server_open = false;
                            open.add_server_step = None;
                            open.ui.set_prompt_open(settings_blocked(open));
                        }
                    });
                    dispatch(Some(Ev::AddServerClosed));
                }
            }
        });
    } else if open.add_server_step != Some(p.step) {
        // A step wants its own height: the window follows it once the step is laid out (the
        // dialog says so by `wanted-height-changed`), keeping what the user made of the width.
        open.add_server_step = Some(p.step);
        RESIZE_PENDING.with(|r| r.set(true));
    }
}

/// A dialog or question is up over the Settings window: it takes neither pointer nor keys until
/// they all are gone.
fn settings_blocked(open: &Open) -> bool {
    open.prompt_shown.is_some() || open.add_server_open || open.cred_open
}

/// Shows a dialog at the size of its content, not at the one it was last left with, and gives it
/// the keyboard: fit, show, fit again (showing may take the old size back).
fn show_fitted(
    window: &slint::Window,
    width: f32,
    height: impl Fn() -> f32,
    show: impl FnOnce() -> Result<(), slint::PlatformError>,
) -> Result<(), slint::PlatformError> {
    locate64_gui::window_fit::fit_to_content(window, width, &height);
    show()?;
    locate64_gui::window_fit::fit_to_content(window, width, &height);
    focus_window(window);
    Ok(())
}

/// Shows the "Sessions and tokens" dialog while the model has a User chosen, and hides it after.
/// When it goes, the keyboard returns to the "more" button that opened it.
fn render_cred_dialog(open: &mut Open, view: &model::ViewState) {
    let d = &open.cred_dialog;
    let data: Option<CredDialogData> = open.cred.dialog(view).map(|(_, data)| data);
    let Some(data) = data else {
        if std::mem::take(&mut open.cred_open) {
            let _ = d.hide();
            d.set_blocked(false);
            d.set_lines(slint::ModelRc::default());
            open.ui.set_prompt_open(settings_blocked(open));
            focus_window(open.ui.window());
            open.ui.invoke_take_keyboard();
            if let Some(at) = open.cred_asker.take() {
                // by the User, not by the row it was on: the list may have changed meanwhile
                if let Some(i) = open.users_shown.iter().position(|(r, _)| *r == at) {
                    open.ui.invoke_focus_row(format!("users:{i}").into());
                }
            }
        }
        return;
    };
    d.set_dark(open.ui.get_dark());
    d.set_heading(data.title.into());
    d.set_server(data.server.clone().into());
    d.set_busy(data.busy);
    d.set_can_link(data.can_link);
    if d.get_error().as_str() != data.error {
        CRED_RESIZE_PENDING.with(|r| r.set(true));
    }
    d.set_error(data.error.into());
    d.set_lines(open.cred_lines.clone().into());
    if !open.cred_open {
        open.cred_open = true;
        CRED_RESIZE_PENDING.with(|r| r.set(false));
        open.cred_serial += 1;
        d.set_opened(open.cred_serial);
        // Settings are blocked behind the dialog
        open.ui.set_prompt_open(true);
        // it opens at the size of its content, not at the one it was last left with
        let (generation, d, ui) = (open.generation, d.clone_strong(), open.ui.clone_strong());
        let server = data.server;
        after_borrow(move || {
            if !still_wanted(generation, |open| open.cred_open) {
                return;
            }
            match show_fitted(
                d.window(),
                d.get_wanted_width(),
                || d.get_wanted_height(),
                || d.show(),
            ) {
                Ok(()) => locate64_gui::window_placement::show_over(&d, &ui, Over::Owned),
                Err(e) => {
                    tracing::error!("cannot show the Sessions and tokens dialog: {e}");
                    // nothing is up: Settings are not blocked, and the model is told
                    OPEN.with(|o| {
                        if let Some(open) = o.borrow_mut().as_mut() {
                            open.cred_open = false;
                            open.ui.set_prompt_open(settings_blocked(open));
                        }
                    });
                    dispatch(Some(Ev::AdminCredentialsClosed { server }));
                }
            }
        });
    }
}

/// The dialog's controls are model events; the model decides what each means.
fn wire_add_server(d: &AddServerDialog) {
    let send = |e: Ev| dispatch(Some(e));
    d.on_url_edited(move |text| send(Ev::ServerUrlEdited { text: text.into() }));
    d.on_connect(move |url| send(add_server_connect_event(url.into())));
    d.on_back(move || send(Ev::AddServerBack));
    d.on_cancel(move || send(Ev::AddServerClosed));
    d.on_raise_prompt(raise_prompt);
    let weak = d.as_weak();
    d.on_wanted_height_changed(move || {
        if !RESIZE_PENDING.with(|r| r.replace(false)) {
            return;
        }
        if let Some(d) = weak.upgrade() {
            locate64_gui::window_fit::follow_height_soon(&d, AddServerDialog::get_wanted_height);
        }
    });
    let weak = d.as_weak();
    d.on_sign_in(move |username, password| {
        if let Some(d) = weak.upgrade() {
            send(Ev::SignInSubmitted {
                url: d.get_server().into(),
                username: username.into(),
                password: Secret::new(password.as_str()),
            });
        }
    });
    let weak = d.as_weak();
    d.on_sso_start(move || {
        if let Some(d) = weak.upgrade() {
            send(sso_start_event(d.get_server().into()));
        }
    });
    d.on_sso_cancel(move || send(sso_cancel_event()));
    let weak = d.as_weak();
    d.on_continue_as_guest(move || {
        if let Some(d) = weak.upgrade() {
            send(Ev::GuestSignInSubmitted {
                url: d.get_server().into(),
            });
        }
    });
    // The model closes it (and the window with it).
    d.window().on_close_requested(move || {
        send(Ev::AddServerClosed);
        slint::CloseRequestResponse::KeepWindowShown
    });
}

/// Every control of the wizard is a model event; the model decides what it means.
fn wire_wizard(d: &FolderWizardDialog) {
    let send = |e: Ev| dispatch(Some(e));
    d.on_browse(move |path| send(Ev::FolderWizardBrowseRequested { path: path.into() }));
    d.on_entered(move |name| send(Ev::FolderWizardEntered { name: name.into() }));
    d.on_up(move || send(Ev::FolderWizardUpRequested));
    d.on_source_chosen(|i| dispatch_page_event(i, wizard_page::source_event));
    d.on_new_name_edited(move |name| send(Ev::FolderWizardNewDatabaseNamed { name: name.into() }));
    d.on_published_edited(move |path| send(Ev::FolderWizardPublishedEdited { path: path.into() }));
    d.on_preset_toggled(|i| dispatch_page_event(i, wizard_page::preset_event));
    d.on_pattern_text_edited(move |text| {
        send(Ev::FolderWizardPatternTextEdited { text: text.into() })
    });
    d.on_pattern_added(move |pattern| {
        send(Ev::FolderWizardPatternAdded {
            pattern: pattern.into(),
        })
    });
    d.on_pattern_removed(move |i| {
        if let Ok(index) = usize::try_from(i) {
            send(Ev::FolderWizardPatternRemoved { index });
        }
    });
    d.on_link_prefix_edited(move |prefix| {
        send(Ev::FolderWizardWebLinkPrefixEdited {
            prefix: prefix.into(),
        })
    });
    d.on_link_url_edited(move |url| send(Ev::FolderWizardWebLinkUrlEdited { url: url.into() }));
    d.on_back(move || send(Ev::FolderWizardBack));
    d.on_next(move || send(Ev::FolderWizardNext));
    d.on_finish(move || send(Ev::FolderWizardFinish));
    d.on_cancel(move || send(Ev::FolderWizardClosed));
    // The model closes it (and the window with it) unless a Finish is under way.
    d.window().on_close_requested(move || {
        send(Ev::FolderWizardClosed);
        slint::CloseRequestResponse::KeepWindowShown
    });
}

/// Sends the model event the control at list position `index` stands for,
/// as `map` reads it from the model's view.
fn dispatch_page_event(index: i32, map: fn(&model::ViewState, usize) -> Option<Ev>) {
    let event = OPEN.with(|o| {
        let o = o.borrow();
        map(&o.as_ref()?.model.view(), usize::try_from(index).ok()?)
    });
    dispatch(event);
}

/// Shows the Settings window on `category` (the first when `None`). An open
/// window asked for no category is only raised, as it is.
pub fn open_at(env: &Environment, category: Option<SettingsCategory>) {
    let was_open = OPEN.with(|o| o.borrow().is_some());
    open(env);
    if category.is_some() || !was_open {
        dispatch(Some(Ev::SettingsOpened { category }));
    }
}

/// Shows the Settings window on Indexed folders with the add-folder wizard
/// of `server` open. A wizard that is open for it already (the model keeps
/// it as it is) is raised.
pub fn open_add_folder(env: &Environment, server: String) {
    open(env);
    dispatch(Some(Ev::FolderWizardOpened { server, edit: None }));
    let wizard = OPEN.with(|o| {
        let o = o.borrow();
        let open = o.as_ref()?;
        open.wizard_open.then(|| open.wizard.clone_strong())
    });
    if let Some(wizard) = wizard {
        let _ = wizard.show();
    }
}

/// Shows the question or form that is pending (the first by `pick`'s order),
/// or hides the dialog when none is. A new one raises the dialog; a change of
/// the same one (a typed field, a failure) only updates it. The window is
/// blocked only while a dialog really is up; when the last one goes the
/// keyboard goes back to the control that asked.
fn render_prompt(open: &mut Open, view: &model::ViewState) {
    let src = Sources {
        view,
        stop: open.pending_stop.as_ref().map(|(_, name)| name.as_str()),
        root: open.pending_root.as_ref().map(|(_, path)| path.as_str()),
        sync: open.sync_prompt.as_ref(),
        admin: &open.admin_shown,
        access: &open.access_shown,
        users: &open.users_shown,
        creds: &open.cred_shown,
    };
    let prompt = pick(&src);
    let fresh = prompt.as_ref().map(|p| &p.key) != open.prompt_shown.as_ref().map(|p| &p.key);
    let asker = prompt
        .as_ref()
        .filter(|_| fresh)
        .and_then(|p| asked_by(&p.key, &src).or_else(|| local_asker(open, &p.key, view)));
    let dark = open.ui.get_dark();
    let mut up = false;
    // Both dialogs have the same setters but no common type: one macro shows either.
    macro_rules! show {
        ($shown:expr, $other:expr, $data:expr, $serial:expr) => {{
            // a prompt without a second action never leaves the other dialog up
            hide_dialog(&$other);
            let d = &$shown;
            d.set_dark(dark);
            let data = $data;
            // the window follows the height of a changed content, not the one of a width the
            // user is dragging
            if fresh || d.get_data() != data {
                PROMPT_RESIZE_PENDING.with(|r| r.set(true));
            }
            d.set_data(data);
            if fresh {
                d.set_opened($serial);
                let (generation, d, ui) =
                    (open.generation, d.clone_strong(), open.ui.clone_strong());
                after_borrow(move || {
                    let wanted =
                        |open: &Open| open.prompt_shown.is_some() && open.prompt_serial == $serial;
                    if !still_wanted(generation, wanted) {
                        return;
                    }
                    // every showing starts at the size of its own content, not at the one the
                    // user or the window system left the window of an earlier question with
                    locate64_gui::window_fit::fit_to_content(
                        d.window(),
                        d.get_wanted_width(),
                        || d.get_wanted_height(),
                    );
                    let shown = d.show();
                    locate64_gui::window_fit::fit_to_content(
                        d.window(),
                        d.get_wanted_width(),
                        || d.get_wanted_height(),
                    );
                    locate64_gui::window_placement::show_over(&d, &ui, Over::Owned);
                    // The first fit may have used the one change the window follows (the texts
                    // are measured at the width of a window that was never laid out): the
                    // first layout after showing still says what height the content needs.
                    PROMPT_RESIZE_PENDING.with(|r| r.set(true));
                    if let Err(e) = shown {
                        tracing::error!("cannot show the question's dialog: {e}");
                        prompt_not_shown();
                    }
                });
            }
        }};
    }
    match &prompt {
        Some(p) => {
            if fresh {
                open.prompt_serial += 1;
                open.prompt_answered = false;
            }
            let data = prompt_data(p);
            let serial = open.prompt_serial;
            if p.alt.is_some() {
                show!(open.choice_dialog, open.prompt_dialog, data, serial)
            } else {
                show!(open.prompt_dialog, open.choice_dialog, data, serial)
            }
            up = true;
        }
        None => {
            hide_dialog(&open.prompt_dialog);
            hide_dialog(&open.choice_dialog);
        }
    }
    // the Settings window is blocked behind a question and behind the Add Server dialog; the
    // dialog is blocked behind a question
    // (`prompt_shown` is not yet what is up now: `up` is)
    open.ui
        .set_prompt_open(up || open.add_server_open || open.cred_open);
    open.add_server.set_blocked(up);
    open.cred_dialog.set_blocked(up);
    if up {
        if asker.is_some() || open.prompt_shown.is_none() {
            open.prompt_asker = asker;
        }
        open.prompt_shown = prompt;
    } else {
        if let Some(was) = open.prompt_shown.take() {
            // the close question left the keyboard where it was
            if was.key != PromptKey::CloseQuestion {
                open.ui.invoke_take_keyboard();
            }
            give_back_the_keyboard(open, view);
        }
    }
}

/// A question's dialog could not be shown: nothing is up, so the window is not blocked.
fn prompt_not_shown() {
    OPEN.with(|o| {
        if let Some(open) = o.borrow_mut().as_mut() {
            open.prompt_shown = None;
            open.ui.set_prompt_open(settings_blocked(open));
            open.add_server.set_blocked(false);
            open.cred_dialog.set_blocked(false);
        }
    });
}

/// The question's dialog is gone: the Settings window comes forward and the
/// control that asked, or its neighbour when its row is gone, takes the keyboard.
fn give_back_the_keyboard(open: &mut Open, view: &model::ViewState) {
    // The Add Server dialog is still up (the certificate question came from it): the keyboard
    // goes back there, not to the Settings window and its rows.
    if open.add_server_open {
        open.prompt_answered = false;
        open.prompt_asker = None;
        open.add_server_serial += 1;
        open.add_server.set_opened(open.add_server_serial);
        focus_window(open.add_server.window());
        return;
    }
    // The "Sessions and tokens" dialog is still up (a Revoke or End question came from it): the
    // keyboard goes back to the button that asked, in that dialog.
    if open.cred_open {
        open.prompt_answered = false;
        let asker = open.prompt_asker.take();
        focus_window(open.cred_dialog.window());
        match asker.filter(|a| a.list == "creds") {
            Some(a) => {
                // only a line with a button takes it, the nearest one if this one changed
                if let Some(at) = a.within(open.cred_shown.len())
                    && let Some(near) = nearest_action(&open.cred_shown, at.line)
                {
                    open.cred_dialog
                        .invoke_focus_row(format!("creds:{near}").into());
                } else {
                    open.cred_serial += 1;
                    open.cred_dialog.set_opened(open.cred_serial);
                }
            }
            None => {
                open.cred_serial += 1;
                open.cred_dialog.set_opened(open.cred_serial);
            }
        }
        return;
    }
    // Only an answer brings the window forward: a question that ended by itself (the Update it
    // asked about finished) must not take the focus from what the user is doing elsewhere.
    if std::mem::take(&mut open.prompt_answered) {
        focus_window(open.ui.window());
    }
    let Some(asker) = open.prompt_asker.take() else {
        return;
    };
    let len = match asker.list {
        "lines" => open.shown.len(),
        "servers" => view.servers.len(),
        "admin" => open.admin_shown.len(),
        "access" => open.access_shown.len(),
        "users" => open.users_shown.len(),
        "weblinks" => open.web_link_shown.len(),
        "creds" => open.cred_shown.len(),
        _ => 1,
    };
    if let Some(at) = asker.within(len) {
        open.ui.invoke_focus_row(at.key().into());
    }
}

/// Hides a prompt dialog and empties it, so a typed password is not kept in the hidden window.
fn hide_dialog<D: PromptShell>(d: &D) {
    d.hide_and_clear();
}

trait PromptShell {
    fn hide_and_clear(&self);
}

impl PromptShell for PromptDialog {
    fn hide_and_clear(&self) {
        let _ = self.hide();
        self.set_data(PromptData::default());
    }
}

impl PromptShell for ChoicePromptDialog {
    fn hide_and_clear(&self) {
        let _ = self.hide();
        self.set_data(PromptData::default());
    }
}

/// The "⋯" of a local Database or Root that asked: its line among the Settings lines.
fn local_asker(open: &Open, key: &PromptKey, view: &model::ViewState) -> Option<RowFocus> {
    if let PromptKey::WebLinkRemoval(server, scope) = key {
        let line = open.web_link_shown.iter().position(|(r, l)| {
            r.server == *server
                && r.scope == Some(*scope)
                && l.kind == WebLinkKind::Row
                && web_link_removal(view, server, *scope).map(|a| a.id) == r.id
        })?;
        return Some(RowFocus {
            list: "weblinks",
            line,
        });
    }
    let row = match key {
        PromptKey::DatabaseRemoval => RowRef::DatabaseTools(view.pending_database_removal?),
        PromptKey::RootRemoval => open.pending_root.as_ref()?.0,
        PromptKey::StopUpdate => RowRef::UpdateTools(open.pending_stop.as_ref()?.0),
        _ => return None,
    };
    let line = open.shown.iter().position(|(r, _)| *r == row)?;
    Some(RowFocus {
        list: "lines",
        line,
    })
}

/// Brings `window` forward and gives it the OS focus, as far as the platform lets it.
fn focus_window(window: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    window.set_minimized(false);
    window.with_winit_window(|w| w.focus_window());
}

thread_local! {
    /// The "Sessions and tokens" dialog says (while it is rendered, so with `OPEN` borrowed) that
    /// the keyboard was on this line and the line is no longer one with a button.
    static CRED_FOCUS_LOST: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// A question's content changed: its next preferred height is the window's.
    static PROMPT_RESIZE_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The "Sessions and tokens" dialog's content changed: its next wanted height is the window's.
    static CRED_RESIZE_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The Add Server dialog changed its step: its next preferred height is the window's.
    static RESIZE_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A click on the blocked Settings window: the dialog comes forward.
fn raise_prompt() {
    OPEN.with(|o| {
        let o = o.borrow();
        let Some(open) = o.as_ref() else { return };
        // the question first, else the Add Server dialog the Settings window is blocked behind
        match &open.prompt_shown {
            Some(p) if p.alt.is_some() => raise_later(open.choice_dialog.clone_strong()),
            Some(_) => raise_later(open.prompt_dialog.clone_strong()),
            None if open.add_server_open => raise_later(open.add_server.clone_strong()),
            None if open.cred_open => raise_later(open.cred_dialog.clone_strong()),
            None => {}
        }
    });
    run_after_borrow();
}

fn raise_later<C: ComponentHandle + 'static>(dialog: C) {
    after_borrow(move || {
        let _ = dialog.show();
        focus_window(dialog.window());
    });
}

fn prompt_data(p: &Prompt) -> PromptData {
    let field = |i: usize| p.fields.get(i);
    PromptData {
        title_text: p.title.clone().into(),
        text: p.text.clone().into(),
        detail: p.detail.clone().into(),
        items: p.items.clone().into(),
        destructive: p.destructive,
        error: p.error.clone().into(),
        action_text: p.action.clone().into(),
        alt_text: p.alt.clone().unwrap_or_default().into(),
        cancel_text: p.cancel.clone().into(),
        field1_label: field(0).map_or("", |f| &f.label).into(),
        field1_value: field(0).map_or("", |f| &f.value).into(),
        field1_secret: field(0).is_some_and(|f| f.secret),
        field2_label: field(1).map_or("", |f| &f.label).into(),
        field2_value: field(1).map_or("", |f| &f.value).into(),
        field2_secret: field(1).is_some_and(|f| f.secret),
    }
}

/// An edit of a form field of the prompt: it goes to the row's own form.
fn prompt_field_edited(field: i32, text: slint::SharedString) {
    let target = OPEN.with(|o| {
        let o = o.borrow();
        let p = o.as_ref()?.prompt_shown.as_ref()?;
        let f = p.fields.get(usize::try_from(field).ok()?)?;
        Some((i32::try_from(f.line).ok()?, p.key.clone()))
    });
    if let Some((line, PromptKey::UserReset(_) | PromptKey::UserAdd(_))) = target {
        user_act(line, UserAct::Edited(text.into()));
    }
}

/// The prompt dialogs' buttons, Esc and the title bar's close (which keeps).
fn wire_prompt_dialogs(plain: &PromptDialog, choice: &ChoicePromptDialog) {
    plain.on_confirmed(|| prompt_answer(Answer::Action));
    plain.on_cancel(|| prompt_answer(Answer::Cancel));
    plain.on_field_edited(prompt_field_edited);
    plain.window().on_close_requested(|| {
        prompt_answer(Answer::Cancel);
        slint::CloseRequestResponse::KeepWindowShown
    });
    choice.on_confirmed(|| prompt_answer(Answer::Action));
    choice.on_alternated(|| prompt_answer(Answer::Alt));
    choice.on_cancel(|| prompt_answer(Answer::Cancel));
    choice.on_field_edited(prompt_field_edited);
    // the window follows the height its content has at its width
    let weak = plain.as_weak();
    plain.on_wanted_height_changed(move || {
        if !PROMPT_RESIZE_PENDING.with(|r| r.replace(false)) {
            return;
        }
        if let Some(d) = weak.upgrade() {
            locate64_gui::window_fit::follow_height_soon(&d, PromptDialog::get_wanted_height);
        }
    });
    let weak = choice.as_weak();
    choice.on_wanted_height_changed(move || {
        if !PROMPT_RESIZE_PENDING.with(|r| r.replace(false)) {
            return;
        }
        if let Some(d) = weak.upgrade() {
            locate64_gui::window_fit::follow_height_soon(&d, ChoicePromptDialog::get_wanted_height);
        }
    });
    choice.window().on_close_requested(|| {
        prompt_answer(Answer::Cancel);
        slint::CloseRequestResponse::KeepWindowShown
    });
}

/// "Remove Root" on line `index`: asks first.
fn ask_root_removal(index: i32) {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let Some(open) = o.as_mut() else { return };
        let Some((row, line)) = usize::try_from(index).ok().and_then(|i| open.shown.get(i)) else {
            return;
        };
        if row.remove_root().is_some() {
            open.pending_root = Some((*row, line.text.clone()));
        }
    });
    dispatch(None);
}

/// A button of the prompt dialog: carries out what [`outcome`] says.
fn prompt_answer(answer: Answer) {
    OPEN.with(|o| {
        o.borrow_mut()
            .as_mut()
            .map(|open| open.prompt_answered = true)
    });
    let Some(key) = OPEN.with(|o| Some(o.borrow().as_ref()?.prompt_shown.as_ref()?.key.clone()))
    else {
        return;
    };
    let keep = |forget: &mut dyn FnMut(&mut Open)| {
        OPEN.with(|o| o.borrow_mut().as_mut().map(forget));
        dispatch(None);
    };
    match outcome(&key, answer) {
        Outcome::Event(event) => dispatch(Some(event)),
        Outcome::Certificate { trust: true } => {
            let event = OPEN.with(|o| confirmed_event(&o.borrow().as_ref()?.model.view()));
            dispatch(event);
        }
        Outcome::Certificate { trust: false } => dispatch(Some(declined_event())),
        Outcome::StopUpdate { stop: true } => {
            let event = OPEN.with(|o| {
                let mut o = o.borrow_mut();
                let open = o.as_mut()?;
                let (id, _) = open.pending_stop.take()?;
                confirmed_stop(&open.shown, id)
            });
            dispatch(event);
        }
        Outcome::StopUpdate { stop: false } => keep(&mut |open| open.pending_stop = None),
        Outcome::RootRemoval { remove: true } => {
            let event = OPEN.with(|o| {
                let (row, _) = o.borrow_mut().as_mut()?.pending_root.take()?;
                row.remove_root()
            });
            dispatch(event);
        }
        Outcome::RootRemoval { remove: false } => keep(&mut |open| open.pending_root = None),
        Outcome::SyncRemoval(answer) => sync_answer(answer),
        Outcome::Admin(i, act) => admin_act(i as i32, act),
        Outcome::Access(i, act) => access_act(i as i32, act),
        Outcome::User(i, act) => user_act(i as i32, act),
        Outcome::Cred(i, act) => cred_act(i as i32, act),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use locate64_core::PathError;
    use locate64_core::settings_window::UpdateResult;
    use locate64_gui::error_list_view::Stored;
    use slint::Model;
    use slint::platform::software_renderer::MinimalSoftwareWindow;
    use slint::platform::{PointerEventButton, WindowAdapter, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    struct Headless;

    impl slint::platform::Platform for Headless {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(Default::default()))
        }
    }

    const WIDTH: f32 = 900.0;
    const HEIGHT: f32 = 1400.0;

    /// The window that is open is known process-wide (`CURRENT`): one test at a time.
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The Settings window as the app opens it, on General, on a config of its own.
    fn settings(dir: &std::path::Path, config: &str) -> (SettingsWindow, PathBuf) {
        let _ = slint::platform::set_platform(Box::new(Headless));
        let config_path = dir.join("config.toml");
        std::fs::write(&config_path, config).unwrap();
        open_at(
            &Environment {
                config_path: config_path.clone(),
                data_dir: dir.join("data"),
                config_dir: dir.to_path_buf(),
                secrets: Arc::new(SecretStore::new(dir.to_path_buf(), None)),
                notify: Rc::new(|_| {}),
                history_cleared: Rc::new(|| {}),
                history_limit_changed: Rc::new(|_| {}),
                config_written: Rc::new(|| {}),
                main: slint::Weak::default(),
            },
            Some(SettingsCategory::General),
        );
        let ui = OPEN.with(|o| o.borrow().as_ref().unwrap().ui.clone_strong());
        ui.window().set_size(LogicalSize::new(WIDTH, HEIGHT));
        (ui, config_path)
    }

    fn key(ui: &SettingsWindow, text: &str) {
        let text: slint::SharedString = text.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// Clicks up the field column until `typed` says the key went into the wanted field.
    fn type_into(ui: &SettingsWindow, x: f32, typed: impl Fn(&SettingsWindow) -> bool) {
        let mut y = HEIGHT - 80.0;
        while y > 0.0 {
            let position = LogicalPosition::new(x, y);
            let button = PointerEventButton::Left;
            let window = ui.window();
            window.dispatch_event(WindowEvent::PointerMoved { position });
            window.dispatch_event(WindowEvent::PointerPressed { position, button });
            window.dispatch_event(WindowEvent::PointerReleased { position, button });
            key(ui, "7");
            if typed(ui) {
                return;
            }
            y -= 6.0;
        }
        panic!("no field found");
    }

    /// The window loses the keyboard and is closed before the event loop ran: the field's
    /// focus loss is still queued, as with Alt+F4.
    fn alt_f4(ui: &SettingsWindow) {
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(false));
        ui.window().dispatch_event(WindowEvent::CloseRequested);
    }

    fn asked() -> bool {
        OPEN.with(|o| {
            o.borrow()
                .as_ref()
                .is_some_and(|open| open.model.view().close_question.is_some())
        })
    }

    /// The integration tests' `until` (docs/agents/test-seams.md), out of reach of this binary.
    fn until(what: &str, mut cond: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !cond() {
            assert!(std::time::Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn esc_is_still_heard_after_the_row_with_the_keyboard_is_gone() {
        let _one = serial();
        let dir = tempfile::tempdir().unwrap();
        let config = "[databases.docs]\n[[databases.docs.roots]]\nscan_path = \"/data/docs\"\n";
        let (ui, _) = settings(dir.path(), config);
        dispatch(Some(Ev::SettingsOpened {
            category: Some(SettingsCategory::IndexedFolders),
        }));
        type_into(&ui, 400.0, |ui| {
            ui.get_lines().iter().any(|l| l.text.contains('7'))
        });
        // the Database is removed from the file: its rows go, the focused field with them
        dispatch(Some(Ev::ConfigReloaded {
            text: String::new(),
        }));
        let heard = Rc::new(std::cell::Cell::new(false));
        let sink = heard.clone();
        ui.on_close_requested(move || sink.set(true));
        // the keyboard is taken back by a timer, so Esc is tried until it is heard
        until("Esc reaches the window", || {
            slint::platform::update_timers_and_animations();
            key(
                &ui,
                &slint::SharedString::from(slint::platform::Key::Escape),
            );
            heard.get()
        });
    }

    const KEPT: &str = "[servers.\"http://127.0.0.1:1\"]\nusername = \"alice\"\ntoken_id = 7\ntoken_storage = \"file\"\n\n[servers.\"http://127.0.0.1:1\".synced.docs]\n";

    fn press(window: &slint::Window, key: slint::platform::Key) {
        let text = slint::SharedString::from(key);
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn question() -> Option<PromptKey> {
        OPEN.with(|o| {
            let o = o.borrow();
            let prompt = o.as_ref()?.prompt_shown.as_ref()?;
            Some(prompt.key.clone())
        })
    }

    fn click(ui: &SettingsWindow, position: LogicalPosition) {
        let button = PointerEventButton::Left;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            ui.window().dispatch_event(event);
        }
    }

    /// Unticks "Keep a Synced index" by clicking up its column until the question is there;
    /// returns the question's dialog and where the box is.
    fn untick_keep(ui: &SettingsWindow) -> (ChoicePromptDialog, LogicalPosition) {
        dispatch(Some(Ev::SettingsOpened {
            category: Some(SettingsCategory::Account),
        }));
        let mut at = LogicalPosition::new(300.0, HEIGHT - 80.0);
        loop {
            click(ui, at);
            if question().is_some() || at.y < 0.0 {
                break;
            }
            at.y -= 6.0;
        }
        assert_eq!(question(), Some(PromptKey::SyncRemoval));
        let dialog = OPEN.with(|o| o.borrow().as_ref().unwrap().choice_dialog.clone_strong());
        (dialog, at)
    }

    #[test]
    fn esc_after_unticking_keep_leaves_the_synced_index_kept() {
        let _one = serial();
        let dir = tempfile::tempdir().unwrap();
        let (ui, path) = settings(dir.path(), KEPT);
        let (dialog, at) = untick_keep(&ui);
        press(dialog.window(), slint::platform::Key::Escape);
        assert_eq!(question(), None);
        finish_queued_work(Duration::from_secs(10));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), KEPT);
        // the box is ticked again: one more click unticks it, which asks (ticking does not)
        click(&ui, at);
        assert_eq!(question(), Some(PromptKey::SyncRemoval));
    }

    #[test]
    fn confirming_after_unticking_keep_writes_it() {
        let _one = serial();
        let dir = tempfile::tempdir().unwrap();
        let (ui, path) = settings(dir.path(), KEPT);
        untick_keep(&ui).0.invoke_confirmed();
        assert_eq!(question(), None);
        finish_queued_work(Duration::from_secs(10));
        let text = std::fs::read_to_string(path).unwrap();
        assert!(!text.contains("synced"), "{text}");
    }

    /// Esc, with the keyboard on each stop of Tab in turn, is Cancel and nothing else.
    #[test]
    fn esc_cancels_every_question_wherever_the_keyboard_is() {
        use slint::platform::Key::{Escape, Tab};
        let _one = serial();
        let _ = slint::platform::set_platform(Box::new(Headless));
        let form = PromptData {
            field1_label: "Name".into(),
            field2_label: "Password".into(),
            ..Default::default()
        };
        for tabs in 0..6 {
            for data in [PromptData::default(), form.clone()] {
                let heard = Rc::new(RefCell::new(Vec::new()));
                let hears = |answer: &'static str| {
                    let heard = heard.clone();
                    move || heard.borrow_mut().push(answer)
                };
                let esc = |window: &slint::Window| {
                    window.set_size(LogicalSize::new(500.0, 300.0));
                    (0..tabs).for_each(|_| press(window, Tab));
                    press(window, Escape);
                };
                let plain = PromptDialog::new().unwrap();
                plain.set_data(data.clone());
                plain.on_confirmed(hears("confirm"));
                plain.on_cancel(hears("cancel"));
                plain.show().unwrap();
                esc(plain.window());
                let choice = ChoicePromptDialog::new().unwrap();
                choice.set_data(data);
                choice.on_confirmed(hears("confirm"));
                choice.on_alternated(hears("alternative"));
                choice.on_cancel(hears("cancel"));
                choice.show().unwrap();
                esc(choice.window());
                let ask = crate::ConfirmWindow::new().unwrap();
                ask.on_confirmed(hears("confirm"));
                ask.on_cancelled(hears("cancel"));
                ask.show().unwrap();
                esc(ask.window());
                assert_eq!(*heard.borrow(), ["cancel"; 3], "after {tabs} Tabs");
            }
        }
    }

    #[test]
    fn closing_from_a_mount_limit_field_asks() {
        let _one = serial();
        let dir = tempfile::tempdir().unwrap();
        let (ui, _) = settings(dir.path(), "");
        type_into(&ui, WIDTH - 150.0, |ui| {
            ui.get_mount_new_limit().contains('7')
        });
        alt_f4(&ui);
        assert!(asked());
    }

    #[test]
    fn a_focus_loss_queued_at_close_is_held_back_so_discard_writes_nothing() {
        let _one = serial();
        let dir = tempfile::tempdir().unwrap();
        let (ui, config) = settings(dir.path(), "");
        type_into(&ui, WIDTH - 150.0, |ui| {
            ui.get_network_limit().contains('7')
        });
        alt_f4(&ui);
        assert!(asked());
        prompt_answer(Answer::Alt);
        finish_queued_work(Duration::from_secs(10));
        assert_eq!(std::fs::read_to_string(config).unwrap(), "");
    }

    /// The summary and error lines of the Update block, as the window has them.
    fn update_block(ui: &SettingsWindow) -> (String, String) {
        let model = ui.get_lines();
        let mut lines = model.iter();
        let line = lines.find(|l| l.kind == UiKind::UpdateTools).unwrap();
        (line.last.into(), line.last_errors.into())
    }

    /// A scan's report on "docs", which has no stored list.
    fn report(epoch: u64, index: u64) {
        let stored = Stored {
            index: Some(index),
            list: None,
        };
        OPEN.with(|o| {
            o.borrow_mut().as_mut().unwrap().stored_lists = StoredLists {
                epoch,
                databases: [("docs".to_string(), stored)].into(),
            };
        });
    }

    #[test]
    fn a_finished_update_keeps_its_lines_until_the_scan_it_asks_for_has_reported() {
        let _one = serial();
        let dir = tempfile::tempdir().unwrap();
        let config = "[databases.docs]\n[[databases.docs.roots]]\nscan_path = \"/data/docs\"\n";
        let (ui, _) = settings(dir.path(), config);
        dispatch(Some(Ev::SettingsOpened {
            category: Some(SettingsCategory::IndexedFolders),
        }));
        let (ask, requests) = channel();
        OPEN.with(|o| o.borrow_mut().as_mut().unwrap().scan_requests = ask);
        report(0, 7);
        // only a running Update can finish; no update service runs it here
        let database = OPEN.with(|o| o.borrow().as_ref().unwrap().model.view().databases[0].id);
        dispatch(Some(Ev::UpdateNowRequested { database }));
        deliver_update_event(Ev::UpdateFinished {
            database: "docs".into(),
            result: Ok(UpdateResult {
                finished_at: 1_700_000_000,
                entries: 10,
                duration_ms: 1000,
                errors: vec![PathError {
                    path: "/p".into(),
                    message: "denied".into(),
                }],
                omitted_errors: 0,
                transform_id: None,
                index_version: Some(8),
            }),
            now: SystemTime::now(),
        });
        assert_eq!(requests.try_recv(), Ok(1));
        assert_eq!(update_block(&ui).1, "/p: denied");
        report(1, 9);
        dispatch(None);
        assert_eq!(update_block(&ui), (String::new(), String::new()));
    }
}
