//! The Settings window: renders the settings model's view state, forwards
//! input as model events and runs the commands on a worker thread.

use crate::{
    LineKind as UiKind, Preset, ServerRowData, SettingsLine, SettingsWindow, UpdateFieldData,
};
use locate64_core::settings_window::{
    self as model, ExcludePreset, Platform, Secret, SettingsWindowCommand,
    SettingsWindowEvent as Ev,
};
use locate64_gui::config_watch::{ConfigPoller, watch};
use locate64_gui::desktop::{NativePlatform, native_locale};
use locate64_gui::format::{
    STOP_CONFIRM_TEXT, STOP_KEEP_TEXT, connection_text, database_removal_prompt, message_text,
    remove_prompt, server_title, sign_in_button_text, stop_prompt,
};
use locate64_gui::rows::sync_rows;
use locate64_gui::secrets::SecretStore;
use locate64_gui::server::HttpTransport;
use locate64_gui::settings::{NativeFolderDialog, SettingsHost, device_name, read_config_text};
use locate64_gui::settings_rows::{Line, LineKind, RowRef, confirmed_stop, lines, stop_step};
use locate64_gui::views::StopStep;
use slint::{ComponentHandle, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// What opening Settings needs, fixed at startup.
pub struct Environment {
    pub config_path: PathBuf,
    /// Where the Index files are, for deleting a removed Database's.
    pub data_dir: PathBuf,
    pub secrets: Arc<SecretStore>,
    /// Tells the user why Settings did not open.
    pub notify: Box<dyn Fn(String)>,
}

struct Open {
    generation: u64,
    model: model::SettingsWindow,
    host: Arc<SettingsHost>,
    ui: SettingsWindow,
    lines: Rc<VecModel<SettingsLine>>,
    servers: Rc<VecModel<ServerRowData>>,
    /// What each line of the last rendered view stands for, by line index.
    shown: Vec<(RowRef, Line)>,
    /// The Update whose Stop awaits the user's confirmation.
    pending_stop: Option<(model::DatabaseRowId, String)>,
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
    /// A token minted for a window that is gone: revoke it.
    Discard {
        host: Arc<SettingsHost>,
        url: String,
        token_id: i64,
        token: Secret,
    },
}

/// One worker runs every job in order, so commands never race.
fn worker() -> &'static Sender<Job> {
    static WORKER: OnceLock<Sender<Job>> = OnceLock::new();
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
                    Job::Discard {
                        host,
                        url,
                        token_id,
                        token,
                    } => host.discard_token(&url, token_id, &token),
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
/// half-filled (`RemapView::draft`).
// TODO(settings-window): the window draws only the Databases section so far,
// so the draft is in the model but not on screen yet.
pub fn open_at_remap(env: &Environment, server: String, prefix: String) {
    open(env);
    dispatch(Some(Ev::RemapRuleDraftRequested { server, prefix }));
}

/// Shows the Settings window (the one already open if there is one).
pub fn open(env: &Environment) {
    if OPEN.with(|o| {
        o.borrow()
            .as_ref()
            .map(|open| open.ui.show().is_ok())
            .unwrap_or(false)
    }) {
        return;
    }
    let refuse = |message: String| {
        eprintln!("locate64-gui: cannot open Settings: {message}");
        (env.notify)(format!("Cannot open Settings: {message}"));
    };
    let text = match read_config_text(&env.config_path) {
        Ok(text) => text,
        Err(e) => return refuse(e),
    };
    let platform = Platform {
        keychain: env.secrets.has_keychain(),
        device_name: device_name(),
        config_path: Some(env.config_path.clone()),
        // TODO(settings-window/16): true once the host executes `locate64 schedule`.
        schedule_backend: false,
        remap_in_web_storage: false,
        remap_servers: Vec::new(),
        os_language: native_locale(),
        native_thumbnails: true,
        // Only Linux can register yet (desktop-integration/09).
        protocol_registration: cfg!(target_os = "linux"),
        admin_servers: Vec::new(),
    };
    let model = match model::SettingsWindow::new(&text, platform) {
        Ok(m) => m,
        Err(e) => return refuse(e.to_string()),
    };
    let host = Arc::new(
        SettingsHost::new(
            Box::new(HttpTransport::new()),
            env.secrets.clone(),
            env.config_path.clone(),
        )
        .with_data_dir(env.data_dir.clone())
        .with_folder_dialog(Arc::new(NativeFolderDialog))
        .with_platform(Arc::new(NativePlatform::default())),
    );
    let ui = match SettingsWindow::new() {
        Ok(ui) => ui,
        Err(e) => return refuse(e.to_string()),
    };
    let lines = Rc::new(VecModel::default());
    let servers = Rc::new(VecModel::default());
    ui.set_lines(lines.clone().into());
    ui.set_servers(servers.clone().into());
    wire(&ui);
    // The model decides whether closing needs a confirmation; it answers with
    // `CloseWindow`, which hides the window.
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
    let _ = ui.show();
    OPEN.with(|o| {
        *o.borrow_mut() = Some(Open {
            generation,
            model,
            host,
            ui,
            lines,
            servers,
            shown: Vec::new(),
            pending_stop: None,
        })
    });
    dispatch(Some(Ev::OsColorSchemeChanged(
        crate::appearance_app::os_scheme(),
    )));
    dispatch(Some(Ev::Opened));
    watch_config(generation, env.config_path.clone(), text);
}

/// Sends `ConfigReloaded` when the config file changes behind the window's back.
fn watch_config(generation: u64, path: PathBuf, text: String) {
    std::thread::spawn(move || {
        watch(
            ConfigPoller::new(path, text),
            Duration::from_secs(1),
            move || CURRENT.load(Ordering::SeqCst) == generation,
            move |text| {
                let _ = slint::invoke_from_event_loop(move || {
                    if CURRENT.load(Ordering::SeqCst) == generation {
                        dispatch(Some(Ev::ConfigReloaded { text }));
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

/// Hides the window and forgets it; answers still on their way are dropped.
fn close_window() {
    CURRENT.store(0, Ordering::SeqCst);
    OPEN.with(|o| {
        if let Some(open) = o.borrow().as_ref() {
            // a browser sign-in nobody waits for any more
            open.host.cancel_sso_sign_ins();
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

fn wire(ui: &SettingsWindow) {
    ui.on_line_edited(|i, value| line_event(i, |r| r.edited(value.into())));
    ui.on_browse(|i| line_event(i, RowRef::browse));
    ui.on_remove_root(|i| line_event(i, RowRef::remove_root));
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
    ui.on_stop_confirmed(|| {
        let event = OPEN.with(|o| {
            let mut o = o.borrow_mut();
            let open = o.as_mut()?;
            let (id, _) = open.pending_stop.take()?;
            confirmed_stop(&open.shown, id)
        });
        dispatch(event);
    });
    ui.on_stop_cancelled(|| {
        OPEN.with(|o| o.borrow_mut().as_mut().map(|o| o.pending_stop = None));
        dispatch(None);
    });
    ui.on_root_global(|i, value| line_event(i, |r| r.root_global(value)));
    ui.on_add_root(|i, by_picking| line_event(i, |r| r.add_root(by_picking)));
    ui.on_one_filesystem(|i, value| line_event(i, |r| r.one_filesystem(value)));
    ui.on_remove_database(|i| line_event(i, RowRef::remove_database));
    ui.on_add_database(|| dispatch(Some(Ev::AddDatabase)));
    ui.on_database_removal_confirmed(|delete_index| {
        dispatch(Some(Ev::RemoveDatabaseConfirmed { delete_index }))
    });
    ui.on_database_removal_cancelled(|| dispatch(Some(Ev::RemoveDatabaseCancelled)));
    ui.on_close_confirmed(|| dispatch(Some(Ev::CloseConfirmed)));
    ui.on_close_cancelled(|| dispatch(Some(Ev::CloseCancelled)));
    ui.on_external_reload(|| dispatch(Some(Ev::ExternalChangeReload)));
    ui.on_external_overwrite(|| dispatch(Some(Ev::ExternalChangeOverwrite)));
    ui.on_open_config(|| dispatch(Some(Ev::OpenConfigFileRequested)));
    ui.on_apply(|| dispatch(Some(Ev::Apply)));
    ui.on_cancel(|| dispatch(Some(Ev::Cancel)));
    ui.on_sign_in(|url, username, password| {
        dispatch(Some(Ev::SignInSubmitted {
            url: url.into(),
            username: username.into(),
            password: Secret::new(password.as_str()),
        }))
    });
    ui.on_test_connection(|url| dispatch(Some(Ev::TestConnectionRequested { url: url.into() })));
    ui.on_sign_out(|url| dispatch(Some(Ev::SignOutRequested { url: url.into() })));
    ui.on_remove_server(|url| dispatch(Some(Ev::RemoveServerRequested { url: url.into() })));
    ui.on_remove_confirmed(|delete_synced_indexes| {
        dispatch(Some(Ev::RemoveServerConfirmed {
            delete_synced_indexes,
        }))
    });
    ui.on_remove_cancelled(|| dispatch(Some(Ev::RemoveServerCancelled)));
    ui.on_proceed_without_revoking(|| dispatch(Some(Ev::ProceedWithoutRevoking)));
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
    dispatch(Some(event));
}

/// Feeds an event to the model (if any), renders, and queues the commands it
/// emits. Must run on the UI thread.
fn dispatch(event: Option<Ev>) {
    let close = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let Some(open) = o.as_mut() else {
            return false;
        };
        let mut close = false;
        if let Some(event) = event {
            open.model.send(event);
        }
        let view = open.model.view();
        render(open, &view);
        for command in open.model.drain_commands() {
            match command {
                SettingsWindowCommand::CloseWindow => close = true,
                SettingsWindowCommand::ThemeChanged { theme } => {
                    crate::appearance_app::theme_changed(theme)
                }
                // The dialog stays up as long as the user likes, and the browser
                // sign-in waits for minutes (its cancel must get past it): neither
                // may hold up the worker's other commands; nor may a connection test
                // of a Server that does not answer (it takes up to 15 s to give up).
                command @ (SettingsWindowCommand::PickFolder { .. }
                | SettingsWindowCommand::SsoSignIn { .. }
                | SettingsWindowCommand::TestConnection { .. }) => {
                    let (generation, host) = (open.generation, open.host.clone());
                    std::thread::spawn(move || run(generation, &host, command));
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
        close
    });
    if close {
        close_window();
    }
}

fn render(open: &mut Open, view: &model::ViewState) {
    let ui = &open.ui;
    ui.set_dark(view.appearance.color_scheme == model::ColorScheme::Dark);
    let text = |m: &Option<model::Message>| -> slint::SharedString {
        m.as_ref().map(message_text).unwrap_or_default().into()
    };
    let shown = lines(view);
    sync_rows(
        &open.lines,
        shown
            .iter()
            .map(|(_, l)| SettingsLine {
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
                },
                text: l.text.clone().into(),
                error: l.error.clone().into(),
                note: l.note.clone().into(),
                published_is_default: l.published_is_default,
                one_filesystem: l.one_filesystem,
                global_exclude: l.global_exclude,
                update_all_enabled: l.update_all_enabled,
                can_start: l.update.as_ref().is_some_and(|u| u.can_start),
                can_stop: l.update.as_ref().is_some_and(|u| u.can_stop),
                update_line: l
                    .update
                    .as_ref()
                    .map(|u| u.line.clone())
                    .unwrap_or_default()
                    .into(),
                fields: slint::ModelRc::new(slint::VecModel::from(
                    l.update
                        .iter()
                        .flat_map(|u| &u.fields)
                        .map(|(label, value)| UpdateFieldData {
                            label: label.clone().into(),
                            value: value.clone().into(),
                        })
                        .collect::<Vec<_>>(),
                )),
                last: l
                    .update
                    .as_ref()
                    .map(|u| u.last.clone())
                    .unwrap_or_default()
                    .into(),
                last_errors: l
                    .update
                    .as_ref()
                    .map(|u| u.last_errors.clone())
                    .unwrap_or_default()
                    .into(),
                failure: l
                    .update
                    .as_ref()
                    .map(|u| u.failure.clone())
                    .unwrap_or_default()
                    .into(),
            })
            .collect(),
    );
    // A pending Stop confirmation ends with its Update.
    if let Some((id, _)) = &open.pending_stop
        && confirmed_stop(&shown, *id).is_none()
    {
        open.pending_stop = None;
    }
    ui.set_stop_confirm_text(STOP_CONFIRM_TEXT.into());
    ui.set_stop_keep_text(STOP_KEEP_TEXT.into());
    ui.set_stop_prompt(
        open.pending_stop
            .as_ref()
            .map(|(_, name)| stop_prompt(name))
            .unwrap_or_default()
            .into(),
    );
    open.shown = shown;
    sync_rows(
        &open.servers,
        view.servers
            .iter()
            .map(|s| ServerRowData {
                url: s.url.clone().into(),
                title: server_title(&s.url, &s.username, s.signed_in).into(),
                status: connection_text(&s.connection).into(),
                test_enabled: s.test_enabled,
                sign_out_enabled: s.sign_out_enabled,
                remove_enabled: s.remove_enabled,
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
    ui.set_apply_enabled(view.apply_enabled);
    ui.set_sign_in_enabled(view.sign_in_enabled);
    ui.set_sign_in_label(sign_in_button_text(view.server_sign_in_pending).into());
    ui.set_sign_in_error(text(&view.server_sign_in_error));
    ui.set_url_error(text(&view.server_url_error));
    ui.set_token_note(text(&view.token_storage_note));
    ui.set_pending_removal(
        view.pending_server_removal
            .clone()
            .unwrap_or_default()
            .into(),
    );
    ui.set_remove_prompt(
        view.pending_server_removal
            .as_deref()
            .map(remove_prompt)
            .unwrap_or_default()
            .into(),
    );
    ui.set_revoke_error(text(&view.server_revoke_error));
    ui.set_close_pending(view.pending_close_confirmation);
    ui.set_external_change_pending(view.pending_external_change);
    ui.set_external_error(text(&view.external_config_error));
    ui.set_open_config_enabled(view.open_config_enabled);
    ui.set_database_removal_prompt(
        view.pending_database_removal
            .and_then(|id| view.databases.iter().find(|d| d.id == id))
            .map(|d| database_removal_prompt(&d.name))
            .unwrap_or_default()
            .into(),
    );
}
