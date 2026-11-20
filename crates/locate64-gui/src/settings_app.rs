//! The Settings window: renders the settings model's view state, forwards
//! input as model events and runs the commands on a worker thread.

use crate::{DatabaseRowData, ServerRowData, SettingsWindow};
use locate64_core::settings_window::{
    self as model, DatabaseRowId, FieldId, Platform, Secret, SettingsWindowCommand,
    SettingsWindowEvent as Ev,
};
use locate64_gui::format::{
    connection_text, database_error_text, message_text, remove_prompt, server_title,
    sign_in_button_text,
};
use locate64_gui::rows::sync_rows;
use locate64_gui::secrets::SecretStore;
use locate64_gui::server::HttpTransport;
use locate64_gui::settings::{SettingsHost, device_name, read_config_text};
use slint::{ComponentHandle, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, OnceLock};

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
    databases: Rc<VecModel<DatabaseRowData>>,
    servers: Rc<VecModel<ServerRowData>>,
    /// The row ids of the last rendered view, by row index.
    rows: Vec<DatabaseRowId>,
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
                        for event in host.execute(command) {
                            let host = host.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                deliver(generation, &host, event)
                            });
                        }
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
        .with_data_dir(env.data_dir.clone()),
    );
    let ui = match SettingsWindow::new() {
        Ok(ui) => ui,
        Err(e) => return refuse(e.to_string()),
    };
    let databases = Rc::new(VecModel::default());
    let servers = Rc::new(VecModel::default());
    ui.set_databases(databases.clone().into());
    ui.set_servers(servers.clone().into());
    wire(&ui);
    ui.window().on_close_requested(|| {
        CURRENT.store(0, Ordering::SeqCst);
        slint::invoke_from_event_loop(|| OPEN.with(|o| *o.borrow_mut() = None)).ok();
        slint::CloseRequestResponse::HideWindow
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
            databases,
            servers,
            rows: Vec::new(),
        })
    });
    dispatch(None);
}

fn wire(ui: &SettingsWindow) {
    ui.on_database_edited(|index, value| {
        let row = OPEN.with(|o| {
            o.borrow()
                .as_ref()
                .and_then(|open| open.rows.get(index as usize).copied())
        });
        if let Some(row) = row {
            dispatch(Some(Ev::FieldEdited {
                field: FieldId::DatabaseName(row),
                value: value.into(),
            }));
        }
    });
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

/// Feeds an event to the model (if any), renders, and queues the commands it
/// emits. Must run on the UI thread.
fn dispatch(event: Option<Ev>) {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let Some(open) = o.as_mut() else {
            return;
        };
        if let Some(event) = event {
            open.model.send(event);
        }
        let view = open.model.view();
        render(open, &view);
        open.rows = view.databases.iter().map(|d| d.id).collect();
        for command in open.model.drain_commands() {
            let _ = worker().send(Job::Run {
                generation: open.generation,
                host: open.host.clone(),
                command,
            });
        }
    });
}

fn render(open: &Open, view: &model::ViewState) {
    let ui = &open.ui;
    let text = |m: &Option<model::Message>| -> slint::SharedString {
        m.as_ref().map(message_text).unwrap_or_default().into()
    };
    sync_rows(
        &open.databases,
        view.databases
            .iter()
            .map(|d| DatabaseRowData {
                name: d.name.clone().into(),
                error: database_error_text(d).into(),
            })
            .collect(),
    );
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
}
