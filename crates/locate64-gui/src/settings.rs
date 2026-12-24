//! Executes the commands of the settings model: config writes, Server calls
//! and token storage. HTTP sits behind [`Transport`], so this is testable
//! without a network or a keychain.

use crate::clock::{Clock, SystemClock};
use crate::desktop::DesktopPlatform;
use crate::exists::ExistenceChecker;
use crate::secrets::SecretStore;
use crate::server::{
    CancelSignal, Method, Request, TokenStore, Transport, TransportError, endpoint,
};
use crate::settings_schedule::{self as schedule, ScheduleRunner};
use crate::sso::{SIGN_IN_TIMEOUT, SsoFlow};
use crate::sync_host::SyncService;
use locate64_core::settings_window::{
    AccessAction, AccessEffect, AccessPermission, AccessPrincipal, AdminAction, AdminFailure,
    AdminOutcome, BrowseFailure, ConnectionFailure, ConnectionInfo, CredentialAction,
    DatabasePreview, FolderEntry, FolderListing, GuestAccessAction, ListedRule, ListedSession,
    ListedToken, ListedUser, ManagedBy, ManagedUser, PreviewAccess, PreviewAllow, PublicUrlAction,
    RemapRuleText, RevokeFailure, RuleSpec, Secret, ServerDatabase, ServerDatabaseAction,
    ServerDatabaseSpec, ServerDatabaseStatus, ServerFieldProblem, ServerGlobalExclusions,
    ServerInfo, ServerListFailure, ServerPathProblem, ServerRemapSuggestion, ServerRootSpec,
    ServerUpdateOutcome, ServerUpdateRecord, ServerUpdateState, ServerUpdateTrigger,
    SettingsWindowCommand, SettingsWindowEvent, SignInFailure, SyncDatabaseInfo, WebLinkField,
    WebLinkFieldError, WebLinkProblem, WebLinkScope, WebLinkText, WebLinksFailure,
};
use locate64_core::{Fingerprint, TokenStorage, valid_database_name};
use locate64_core::{Replaced, WriteMode as Mode, replace_user_file_if_unchanged};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Time allowed for one Settings request.
const TIMEOUT: Duration = Duration::from_secs(15);
const CSRF_HEADER: &str = "X-Locate64-Csrf";

thread_local! {
    /// The pin of the command being executed on this thread (see
    /// [`SettingsHost::execute`]): requests that carry none get it.
    static SCOPE_PIN: std::cell::RefCell<Option<Fingerprint>> = const { std::cell::RefCell::new(None) };
    /// The sign-in `SettingsHost::prepare` registered for the command being executed here.
    static PREPARED: std::cell::RefCell<Option<CancelSignal>> = const { std::cell::RefCell::new(None) };
    /// The last refused certificate seen on this thread.
    static CERTIFICATE_PROBLEM: std::cell::RefCell<Option<TransportError>> =
        const { std::cell::RefCell::new(None) };
}

/// The host's transport: gives each request the pin of the command being
/// executed, and remembers a refused certificate so that `execute` can answer
/// with `CertificateUntrusted` / `CertificateChanged` instead of "unreachable".
struct Pinning(Box<dyn Transport>);

impl Pinning {
    fn scoped<'a>(request: &'a Request) -> std::borrow::Cow<'a, Request> {
        if request.pin.is_some() {
            return std::borrow::Cow::Borrowed(request);
        }
        match SCOPE_PIN.with(|p| p.borrow().clone()) {
            Some(pin) => std::borrow::Cow::Owned(request.clone().pinned(pin)),
            None => std::borrow::Cow::Borrowed(request),
        }
    }

    fn note<T>(result: Result<T, TransportError>) -> Result<T, TransportError> {
        if let Err(e @ (TransportError::Untrusted { .. } | TransportError::Changed { .. })) =
            &result
        {
            CERTIFICATE_PROBLEM.with(|p| *p.borrow_mut() = Some(e.clone()));
        }
        result
    }
}

impl Transport for Pinning {
    fn send(&self, request: &Request) -> Result<crate::server::Response, TransportError> {
        Self::note(self.0.send(&Self::scoped(request)))
    }

    fn send_bytes(
        &self,
        request: &Request,
    ) -> Result<crate::server::BytesResponse, TransportError> {
        Self::note(self.0.send_bytes(&Self::scoped(request)))
    }

    fn send_streaming(
        &self,
        request: &Request,
        cancel: &CancelSignal,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<crate::server::StreamReply, TransportError> {
        Self::note(
            self.0
                .send_streaming(&Self::scoped(request), cancel, on_line),
        )
    }
}

/// The Server and pin a command carries.
struct CommandTarget<'a> {
    url: &'a str,
    pin: Option<&'a Fingerprint>,
    /// An untrusted certificate is offered for confirmation (sign-in and the
    /// Add Server lookup); other commands just fail.
    offers_confirmation: bool,
}

fn target<'a>(
    url: &'a str,
    pin: &'a Option<Fingerprint>,
    offers_confirmation: bool,
) -> Option<CommandTarget<'a>> {
    Some(CommandTarget {
        url,
        pin: pin.as_ref(),
        offers_confirmation,
    })
}

fn pin_of(command: &SettingsWindowCommand) -> Option<CommandTarget<'_>> {
    use SettingsWindowCommand as C;
    match command {
        C::SignIn { url, pin, .. }
        | C::SsoSignIn { url, pin, .. }
        | C::LookUpServerInfo { url, pin }
        | C::ConnectAsGuest { url, pin } => target(url, pin, true),
        C::TestGuestConnection { url, pin }
        | C::TestConnection { url, pin, .. }
        | C::RevokeToken { url, pin, .. } => target(url, pin, false),
        C::FetchRemapSuggestions { server, pin, .. }
        | C::AdminRequest { server, pin, .. }
        | C::LoadWebLinks { server, pin, .. }
        | C::BrowseFolder { server, pin, .. }
        | C::StoreAdminWebLinks { server, pin, .. }
        | C::StoreOwnWebLinks { server, pin, .. }
        | C::FetchSyncDatabases { server, pin, .. } => target(server, pin, false),
        _ => None,
    }
}

/// Asks the user for a folder with the platform's native dialog.
pub trait FolderDialog: Send + Sync {
    /// Blocks until the user picked a folder (`None` when cancelled or when
    /// no dialog is available).
    fn pick_folder(&self) -> Option<PathBuf>;
}

/// The platform's folder dialog (the XDG portal on Linux).
pub struct NativeFolderDialog;

impl FolderDialog for NativeFolderDialog {
    #[cfg(any(target_os = "linux", windows))]
    fn pick_folder(&self) -> Option<PathBuf> {
        rfd::FileDialog::new().pick_folder()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    fn pick_folder(&self) -> Option<PathBuf> {
        None
    }
}

/// Performs the settings model's side effects.
pub struct SettingsHost {
    transport: Box<dyn Transport>,
    secrets: Arc<SecretStore>,
    config_path: PathBuf,
    /// Where Index files live; without it `DeleteIndex` does nothing.
    data_dir: Option<PathBuf>,
    /// Where the Synced indexes are kept; the platform's cache directory when `None`.
    sync_dir: Option<PathBuf>,
    /// The sync coordinators running now: they let go of a Synced index before
    /// it is deleted, and do not make it again.
    sync_services: Option<Arc<dyn Fn() -> Vec<Arc<SyncService>> + Send + Sync>>,
    /// The pin each Server was last called with, for a token that is revoked later
    /// without a command of its own (`discard_token`).
    pins: Mutex<HashMap<String, Fingerprint>>,
    /// The token and id of the last sign-in, until it is stored.
    folder_dialog: Option<Arc<dyn FolderDialog>>,
    platform: Option<Arc<dyn DesktopPlatform + Send + Sync>>,
    /// How long an SSO sign-in waits for the browser.
    sso_timeout: Duration,
    /// The time the sign-in timeout is counted in.
    sso_clock: Arc<dyn Clock>,
    /// The SSO sign-in in progress for each Server, to cancel it.
    sso: Mutex<HashMap<String, CancelSignal>>,
    /// The password or guest sign-in in progress for each Server, to cancel it.
    attempts: Mutex<HashMap<String, CancelSignal>>,
    /// Looks at Remap targets without hanging on a dead share.
    checker: ExistenceChecker,
    /// Runs `locate64 schedule`; without one the Schedule commands fail.
    scheduler: Option<Arc<dyn ScheduleRunner>>,
}

impl SettingsHost {
    /// A host that writes `config_path` and keeps tokens in `secrets`.
    pub fn new(
        transport: Box<dyn Transport>,
        secrets: Arc<SecretStore>,
        config_path: PathBuf,
    ) -> SettingsHost {
        SettingsHost {
            transport: Box::new(Pinning(transport)),
            pins: Mutex::new(HashMap::new()),
            secrets,
            config_path,
            data_dir: None,
            sync_dir: None,
            sync_services: None,
            folder_dialog: None,
            platform: None,
            sso_timeout: SIGN_IN_TIMEOUT,
            sso_clock: Arc::new(SystemClock),
            sso: Mutex::new(HashMap::new()),
            attempts: Mutex::new(HashMap::new()),
            checker: ExistenceChecker::native(),
            scheduler: None,
        }
    }

    /// The runner of `locate64 schedule ...` for the Schedule commands.
    pub fn with_scheduler(mut self, scheduler: Arc<dyn ScheduleRunner>) -> SettingsHost {
        self.scheduler = Some(scheduler);
        self
    }

    /// How long an SSO sign-in waits for the browser (default: a few minutes).
    pub fn with_sso_timeout(mut self, timeout: Duration) -> SettingsHost {
        self.sso_timeout = timeout;
        self
    }

    /// The clock the SSO sign-in timeout runs on (default: the real time).
    pub fn with_sso_clock(mut self, clock: Arc<dyn Clock>) -> SettingsHost {
        self.sso_clock = clock;
        self
    }

    /// The dialog `PickFolder` shows; without one nothing is ever picked.
    pub fn with_folder_dialog(mut self, dialog: Arc<dyn FolderDialog>) -> SettingsHost {
        self.folder_dialog = Some(dialog);
        self
    }

    /// The platform `OpenInEditor` opens files with; without one it does nothing.
    pub fn with_platform(
        mut self,
        platform: Arc<dyn DesktopPlatform + Send + Sync>,
    ) -> SettingsHost {
        self.platform = Some(platform);
        self
    }

    /// Tells the host where the Index files are, for `DeleteIndex`.
    pub fn with_data_dir(mut self, data_dir: PathBuf) -> SettingsHost {
        self.data_dir = Some(data_dir);
        self
    }

    /// Tells the host where the Synced indexes are, for `DeleteSyncedIndex`
    /// (by default `locate64_core::default_sync_dir`).
    #[doc(hidden)]
    pub fn with_sync_dir(mut self, sync_dir: PathBuf) -> SettingsHost {
        self.sync_dir = Some(sync_dir);
        self
    }

    /// Tells the host which sync coordinators run (`SyncService`s of the
    /// search window), for `DeleteSyncedIndex`.
    pub fn with_sync_services(
        mut self,
        services: Arc<dyn Fn() -> Vec<Arc<SyncService>> + Send + Sync>,
    ) -> SettingsHost {
        self.sync_services = Some(services);
        self
    }

    /// Registers the sign-in a command starts, so that its cancel can find it: the caller does
    /// this on the thread that issues the commands, in their order, before it hands the command
    /// to a thread of its own (`execute_prepared`). A cancel can then never come before the
    /// registration of the attempt it means, nor hit a later attempt. A newer attempt for the
    /// same Server cancels the older at once.
    pub fn prepare(&self, command: &SettingsWindowCommand) -> Option<CancelSignal> {
        let (registry, url) = match command {
            SettingsWindowCommand::SignIn { url, .. }
            | SettingsWindowCommand::ConnectAsGuest { url, .. } => (&self.attempts, url),
            SettingsWindowCommand::SsoSignIn { url, .. } => (&self.sso, url),
            _ => return None,
        };
        let cancel = CancelSignal::default();
        if let Some(older) = registry.lock().unwrap().insert(url.clone(), cancel.clone()) {
            older.cancel();
        }
        Some(cancel)
    }

    /// Gives up the sign-in a `CancelSignIn` or `CancelSsoSignIn` names (a flag and a lock only,
    /// so the caller may run it on the UI thread, whatever the worker is held up by). Returns
    /// whether the command was one of those.
    pub fn cancel_sign_in(&self, command: &SettingsWindowCommand) -> bool {
        let (registry, url) = match command {
            SettingsWindowCommand::CancelSignIn { url } => (&self.attempts, url),
            SettingsWindowCommand::CancelSsoSignIn { url } => (&self.sso, url),
            _ => return false,
        };
        if let Some(cancel) = registry.lock().unwrap().get(url) {
            cancel.cancel();
        }
        true
    }

    /// Runs one command (blocking) and returns the events to feed back.
    pub fn execute(&self, command: SettingsWindowCommand) -> Vec<SettingsWindowEvent> {
        let prepared = self.prepare(&command);
        self.execute_prepared(command, prepared)
    }

    /// `execute` for a command `prepare` registered.
    pub fn execute_prepared(
        &self,
        command: SettingsWindowCommand,
        prepared: Option<CancelSignal>,
    ) -> Vec<SettingsWindowEvent> {
        PREPARED.with(|p| *p.borrow_mut() = prepared);
        let events = self.execute_with_certificates(command);
        PREPARED.with(|p| p.borrow_mut().take());
        events
    }

    fn execute_with_certificates(
        &self,
        command: SettingsWindowCommand,
    ) -> Vec<SettingsWindowEvent> {
        let Some(target) = pin_of(&command) else {
            return self.run(command);
        };
        let (url, pin, prompts) = (
            target.url.to_string(),
            target.pin.cloned(),
            target.offers_confirmation,
        );
        match &pin {
            Some(pin) => {
                self.pins.lock().unwrap().insert(url.clone(), pin.clone());
            }
            // the model has no pin for this Server (any more)
            None => {
                self.pins.lock().unwrap().remove(&url);
            }
        }
        CERTIFICATE_PROBLEM.with(|p| p.borrow_mut().take());
        SCOPE_PIN.with(|p| *p.borrow_mut() = pin.clone());
        let events = self.run(command);
        SCOPE_PIN.with(|p| p.borrow_mut().take());
        match CERTIFICATE_PROBLEM.with(|p| p.borrow_mut().take()) {
            Some(TransportError::Changed { pinned, presented }) => {
                vec![SettingsWindowEvent::CertificateChanged {
                    url,
                    pinned,
                    presented,
                }]
            }
            Some(TransportError::Untrusted { fingerprint }) if prompts && pin.is_none() => {
                vec![SettingsWindowEvent::CertificateUntrusted { url, fingerprint }]
            }
            _ => events,
        }
    }

    /// Runs one command without looking at certificates.
    fn run(&self, command: SettingsWindowCommand) -> Vec<SettingsWindowEvent> {
        match command {
            SettingsWindowCommand::WriteConfig { id, text, base } => {
                match replace_user_file_if_unchanged(
                    &self.config_path,
                    &base,
                    text.as_bytes(),
                    Mode::KeepExisting,
                ) {
                    Ok(Replaced::Done) => {
                        self.unblock_marked_synced_indexes(&text);
                        vec![SettingsWindowEvent::ConfigWritten { id }]
                    }
                    // someone else changed the file since the write was planned:
                    // the window merges the new text and writes again
                    Ok(Replaced::Changed(current)) => {
                        vec![SettingsWindowEvent::ConfigWriteRefused { id, current }]
                    }
                    Err(e) => {
                        tracing::error!("writing the config failed: {e}");
                        vec![SettingsWindowEvent::ConfigWriteFailed { id }]
                    }
                }
            }
            SettingsWindowCommand::SignIn {
                url,
                username,
                password,
                token_name,
                // the pin is applied and certificate refusals are answered by `execute`
                pin: _,
            } => self.cancellable(&url.clone(), || {
                vec![self.sign_in(url, &username, &password, &token_name)]
            }),
            // Certificates as for `SignIn`: `execute` answers them.
            SettingsWindowCommand::SsoSignIn {
                url,
                token_name,
                pin: _,
            } => self.sso_sign_in(url, &token_name),
            command @ SettingsWindowCommand::CancelSsoSignIn { .. } => {
                self.cancel_sign_in(&command);
                Vec::new()
            }
            SettingsWindowCommand::StoreSecret {
                url,
                token_id,
                secret,
                storage,
            } => {
                match self.secrets.write(&url, secret.expose(), storage) {
                    Ok(()) => Vec::new(),
                    Err(e) => {
                        tracing::error!("storing the API token failed: {e}");
                        // the token is useless unstored: take back exactly this one
                        self.discard_token(&url, token_id, &secret);
                        vec![SettingsWindowEvent::SecretStoreFailed { url, token_id }]
                    }
                }
            }
            SettingsWindowCommand::DeleteSecret { url, storage } => {
                if let Err(e) = self.secrets.delete(&url, storage) {
                    tracing::error!("deleting the API token failed: {e}");
                }
                Vec::new()
            }
            SettingsWindowCommand::TestConnection {
                url,
                storage,
                pin: _,
            } => {
                let result = self.test_connection(&url, storage);
                vec![SettingsWindowEvent::ConnectionTested { url, result }]
            }
            SettingsWindowCommand::LookUpServerInfo { url, pin: _ } => {
                let result = self.server_info(&url);
                vec![SettingsWindowEvent::ServerInfoReceived { url, result }]
            }
            SettingsWindowCommand::ConnectAsGuest { url, pin: _ } => {
                self.cancellable(&url.clone(), || vec![self.connect_as_guest(url)])
            }
            command @ SettingsWindowCommand::CancelSignIn { .. } => {
                self.cancel_sign_in(&command);
                Vec::new()
            }
            SettingsWindowCommand::DiscardToken {
                url,
                token_id,
                token,
                pin,
            } => {
                self.revoke_unused(&url, token_id, &token, pin);
                Vec::new()
            }
            SettingsWindowCommand::TestGuestConnection { url, pin: _ } => {
                let result = self.test_guest_connection(&url);
                vec![SettingsWindowEvent::GuestConnectionTested { url, result }]
            }
            SettingsWindowCommand::RevokeToken {
                url,
                token_id,
                storage,
                pin: _,
            } => {
                let result = self.revoke(&url, token_id, storage);
                vec![SettingsWindowEvent::TokenRevoked {
                    url,
                    token_id,
                    result,
                }]
            }
            SettingsWindowCommand::DeleteIndex { database } => {
                if let Some(dir) = self
                    .data_dir
                    .as_ref()
                    .filter(|_| self.index_is_free(&database))
                {
                    for file in locate64_core::index_files(dir, &database) {
                        match std::fs::remove_file(&file) {
                            Ok(()) => {}
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            Err(e) => {
                                tracing::error!("deleting {} failed: {e}", file.display())
                            }
                        }
                    }
                }
                Vec::new()
            }
            SettingsWindowCommand::PickFolder { target } => self
                .folder_dialog
                .as_ref()
                .and_then(|dialog| dialog.pick_folder())
                .map(|path| SettingsWindowEvent::FolderPicked {
                    target,
                    path: path.to_string_lossy().into_owned(),
                })
                .into_iter()
                .collect(),
            SettingsWindowCommand::OpenInEditor { path } => {
                if let Some(platform) = &self.platform
                    && let Err(e) = platform.open(std::slice::from_ref(&path))
                {
                    tracing::error!("cannot open {}: {e:?}", path.display());
                }
                Vec::new()
            }
            SettingsWindowCommand::OpenFolder { path } => {
                if let Some(platform) = &self.platform {
                    // open_folder logs its own failure
                    let _ = crate::desktop::open_folder(platform.as_ref(), &path);
                }
                Vec::new()
            }
            SettingsWindowCommand::CheckPathExists { path } => {
                let state = self.checker.exists(std::slice::from_ref(&path));
                state
                    .into_iter()
                    .map(|(path, state)| SettingsWindowEvent::RemapTargetChecked { path, state })
                    .collect()
            }
            SettingsWindowCommand::FetchRemapSuggestions {
                server,
                storage,
                pin: _,
            } => {
                let result = match storage {
                    Some(storage) => self.remap_suggestions(&server, storage),
                    // only the web leaves it out, and it never runs this host
                    None => Err(ServerListFailure::NotSignedIn),
                };
                vec![SettingsWindowEvent::RemapSuggestionsReported { server, result }]
            }
            SettingsWindowCommand::AdminRequest {
                server,
                storage,
                pin: _,
                action,
            } => {
                let result = self.admin(&server, storage, &action);
                vec![SettingsWindowEvent::AdminResponded {
                    server,
                    call: action.call(),
                    result,
                }]
            }
            SettingsWindowCommand::LoadRemapRules { .. } => Vec::new(),
            SettingsWindowCommand::BrowseFolder {
                server,
                path,
                storage,
                pin: _,
            } => {
                let result = self.browse_folder(&server, storage, &path);
                vec![SettingsWindowEvent::FolderWizardBrowsed { path, result }]
            }
            SettingsWindowCommand::LoadWebLinks {
                server,
                storage,
                pin: _,
            } => {
                vec![self.load_web_links(server, storage)]
            }
            SettingsWindowCommand::StoreAdminWebLinks {
                server,
                storage,
                pin: _,
                links,
            } => {
                vec![self.store_web_links(server, storage, WebLinkScope::Admin, &links)]
            }
            SettingsWindowCommand::StoreOwnWebLinks {
                server,
                storage,
                pin: _,
                links,
            } => {
                vec![self.store_web_links(server, storage, WebLinkScope::Own, &links)]
            }
            // Web only: the desktop keeps Remap rules in the config.
            SettingsWindowCommand::StoreRemapRules { .. } => Vec::new(),
            // Web only: the desktop keeps these in the config.
            SettingsWindowCommand::LoadPreferences | SettingsWindowCommand::StorePreferences(_) => {
                Vec::new()
            }
            // Web only: the desktop lists tokens per Server.
            SettingsWindowCommand::ListOwnTokens | SettingsWindowCommand::RevokeOwnToken { .. } => {
                Vec::new()
            }
            // Web only: the desktop has no read-only "What you can search" page.
            SettingsWindowCommand::LoadOwnEffectiveRules | SettingsWindowCommand::OpenSignIn => {
                Vec::new()
            }
            // The windows' colours follow in settings_app.rs.
            SettingsWindowCommand::ThemeChanged { .. }
            | SettingsWindowCommand::ColorSchemeChanged { .. } => Vec::new(),
            // The model has already written `[appearance] language` (a `WriteConfig`
            // of the same batch); the search window's model follows it when that write
            // is confirmed (`Environment::config_written`), like the Remap rules and
            // the thumbnail settings (live_config.rs). The Slint texts are English
            // only until the Fluent catalogs exist (TODO(fluent) in main.rs).
            SettingsWindowCommand::LanguageChanged { .. } => Vec::new(),
            // Run by the window (settings_app.rs): the search window takes the new limit.
            SettingsWindowCommand::HistoryLimitChanged { .. } => Vec::new(),
            // Run by the window (settings_app.rs) on the UI thread: the search window must be
            // told only once the History file is cleared, and a failure is shown there.
            SettingsWindowCommand::ClearHistory => Vec::new(),
            // The window closes itself (settings_app.rs); the host has nothing to do.
            SettingsWindowCommand::CloseWindow => Vec::new(),
            SettingsWindowCommand::CheckProtocolRegistration
            | SettingsWindowCommand::SetProtocolRegistration { .. } => {
                crate::protocol::this_program()
                    .ok()
                    .and_then(|exe| {
                        crate::protocol::answer_settings_command(
                            &crate::desktop::NativePlatform::default(),
                            &exe,
                            &command,
                        )
                    })
                    .into_iter()
                    .collect()
            }
            SettingsWindowCommand::FetchSyncDatabases {
                server,
                request,
                storage,
                pin: _,
            } => {
                let result = self.sync_databases(&server, storage);
                vec![SettingsWindowEvent::SyncDatabasesReported {
                    server,
                    request,
                    result,
                }]
            }
            SettingsWindowCommand::DeleteSyncedIndex {
                url,
                username,
                pin,
                database,
            } => match self.delete_synced_index(&url, &username, pin.as_ref(), &database) {
                Ok(()) => Vec::new(),
                Err(e) => {
                    tracing::error!("deleting the Synced index of {database} on {url} failed: {e}");
                    vec![SettingsWindowEvent::SyncIndexDeletionFailed {
                        server: url,
                        database,
                    }]
                }
            },
            // The model has no event for a failure here (the entry is gone by then): it is
            // only printed.
            SettingsWindowCommand::DeleteSyncedIndexes { url, username, pin } => {
                for (database, e) in self.delete_synced_indexes(&url, &username, pin.as_ref()) {
                    tracing::error!(
                        "deleting the Synced index of {database:?} on {url} failed: {e}"
                    );
                }
                Vec::new()
            }
            // Local Updates run as `locate64 update` processes (update_host.rs); their
            // progress and end come back through the service's news, not as answers here.
            SettingsWindowCommand::StartUpdate { database } => {
                if let Some(service) = crate::update_host::service() {
                    // Starting a process: not on the caller's thread.
                    std::thread::spawn(move || service.start_local(&database));
                }
                Vec::new()
            }
            SettingsWindowCommand::StopUpdate { database } => {
                if let Some(service) = crate::update_host::service() {
                    service.stop_local(&database);
                }
                Vec::new()
            }
            // only the web page learns of a change of the Admin flag live (native: web-ui-polish/09 is web only)
            SettingsWindowCommand::NotifyAdminLost { .. } => Vec::new(),
            SettingsWindowCommand::NotifyUpdate {
                server,
                database,
                outcome,
            } => {
                if let Some(service) = crate::update_host::service() {
                    service.notify(server.as_deref(), &database, outcome);
                }
                Vec::new()
            }
            SettingsWindowCommand::InstallSchedule { schedule } => {
                vec![schedule::install(self.scheduler.as_deref(), schedule)]
            }
            SettingsWindowCommand::RemoveSchedule => {
                vec![schedule::remove(self.scheduler.as_deref())]
            }
            SettingsWindowCommand::QuerySchedule => {
                vec![schedule::query(self.scheduler.as_deref())]
            }
        }
    }

    /// One call to a Server endpoint (Web links, folder browsing) with the
    /// signed-in token; the pin is the command's (see `execute`). `None` when
    /// not signed in or unreachable.
    fn authed_call(
        &self,
        server: &str,
        storage: TokenStorage,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Option<crate::server::Response> {
        let token = self.secrets.token(server, storage)?;
        let mut request = self.request(method, server, path).bearer(&token);
        if let Some(body) = body {
            request = request.json(body);
        }
        self.transport.send(&request).ok()
    }

    /// `GET /api/v1/admin/browse?path=`: the subfolders of a Server folder,
    /// with the Admin's token; the pin is the command's (see `execute`).
    fn browse_folder(
        &self,
        server: &str,
        storage: TokenStorage,
        path: &str,
    ) -> Result<FolderListing, BrowseFailure> {
        let url = format!(
            "/api/v1/admin/browse?path={}",
            locate64_core::percent_encode_component(path)
        );
        let response = self
            .authed_call(server, storage, Method::Get, &url, None)
            .ok_or(BrowseFailure::Failed)?;
        let body = &response.body;
        match (response.status, body["code"].as_str()) {
            (200, _) => {}
            (404, _) => return Err(BrowseFailure::NotFound),
            (400, Some("not_a_directory")) => return Err(BrowseFailure::NotADirectory),
            (403, Some("permission_denied")) => return Err(BrowseFailure::PermissionDenied),
            (400, Some("invalid_request")) => return Err(BrowseFailure::InvalidPath),
            _ => return Err(BrowseFailure::Failed),
        }
        let entries = body["entries"]
            .as_array()
            .ok_or(BrowseFailure::Failed)?
            .iter()
            .map(|e| {
                Some(FolderEntry {
                    name: e["name"].as_str()?.to_string(),
                    symlink: e["symlink"].as_bool().unwrap_or(false),
                    hidden: e["hidden"].as_bool().unwrap_or(false),
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(BrowseFailure::Failed)?;
        Ok(FolderListing {
            path: body["path"].as_str().unwrap_or(path).to_string(),
            parent: body["parent"].as_str().map(str::to_string),
            entries,
            truncated: body["truncated"].as_bool().unwrap_or(false),
        })
    }

    /// `GET /api/v1/web-links`: the Admin's links and the User's own.
    fn load_web_links(&self, server: String, storage: TokenStorage) -> SettingsWindowEvent {
        let links = |v: &Value| -> Option<Vec<WebLinkText>> {
            v.as_array()?
                .iter()
                .map(|l| Some(WebLinkText::new(l["prefix"].as_str()?, l["url"].as_str()?)))
                .collect()
        };
        let lists = self
            .authed_call(&server, storage, Method::Get, "/api/v1/web-links", None)
            .filter(|r| r.status == 200)
            .and_then(|r| {
                // a Guest's answer has no own list
                let own = if r.body["own"].is_null() {
                    Vec::new()
                } else {
                    links(&r.body["own"])?
                };
                Some((links(&r.body["admin"])?, own))
            });
        match lists {
            Some((admin, own)) => SettingsWindowEvent::WebLinksLoaded { server, admin, own },
            None => SettingsWindowEvent::WebLinksLoadFailed { server },
        }
    }

    /// `PUT /api/v1/admin/web-links` or `PUT /api/v1/web-links/own`: replaces a
    /// list. The Server's refusal of rows (a 400 `invalid_web_links`) is passed
    /// on field by field.
    fn store_web_links(
        &self,
        server: String,
        storage: TokenStorage,
        scope: WebLinkScope,
        links: &[WebLinkText],
    ) -> SettingsWindowEvent {
        let path = match scope {
            WebLinkScope::Admin => "/api/v1/admin/web-links",
            WebLinkScope::Own => "/api/v1/web-links/own",
        };
        let body = json!({"links": links
            .iter()
            .map(|l| json!({"prefix": l.prefix, "url": l.url}))
            .collect::<Vec<_>>()});
        let result = match self.authed_call(&server, storage, Method::Put, path, Some(body)) {
            Some(r) if (200..300).contains(&r.status) => Ok(()),
            Some(r) if r.status == 400 && r.body["code"].as_str() == Some("invalid_web_links") => {
                Err(WebLinksFailure::Rejected(web_link_field_errors(&r.body)))
            }
            _ => Err(WebLinksFailure::Failed),
        };
        SettingsWindowEvent::WebLinksStored {
            server,
            scope,
            result,
        }
    }

    fn request(&self, method: Method, base: &str, path: &str) -> Request {
        Request::new(method, endpoint(base, path), TIMEOUT)
    }

    /// Revokes a freshly minted token that will not be kept (the Settings
    /// window went away, or it could not be stored), authenticating with it.
    pub fn discard_token(&self, url: &str, token_id: i64, token: &Secret) {
        let pin = self.pins.lock().unwrap().get(url).cloned();
        self.revoke_unused(url, token_id, token, pin);
    }

    fn revoke_unused(&self, url: &str, token_id: i64, token: &Secret, pin: Option<Fingerprint>) {
        let mut request = self
            .request(Method::Delete, url, &format!("/api/v1/tokens/{token_id}"))
            .bearer(token.expose());
        request.pin = pin;
        if self.transport.send(&request).is_err() {
            tracing::error!("could not revoke an unused API token on {url}");
        }
    }

    fn sign_in(
        &self,
        url: String,
        username: &str,
        password: &Secret,
        token_name: &str,
    ) -> SettingsWindowEvent {
        let failed = |reason| SettingsWindowEvent::SignInFailed { reason };
        let login = self
            .request(Method::Post, &url, "/api/v1/session")
            .json(json!({"username": username, "password": password.expose()}));
        let session = match self.transport.send(&login) {
            Err(_) => return failed(SignInFailure::Unreachable),
            Ok(r) if r.status == 401 => return failed(SignInFailure::InvalidCredentials),
            Ok(r) if r.status == 429 => {
                let retry_after = r.body["args"]["retry_after"].as_u64().unwrap_or(0);
                return failed(SignInFailure::TooManyAttempts { retry_after });
            }
            Ok(r) if r.status == 200 && r.cookie.is_some() => r,
            Ok(_) => return failed(SignInFailure::ServerError),
        };
        let signed_in_as = session.body["username"]
            .as_str()
            .unwrap_or(username)
            .to_string();
        let with_session = |method, path: &str| {
            self.request(method, &url, path)
                .cookie(session.cookie.as_deref())
                .header(CSRF_HEADER, "1")
        };
        let created = self
            .transport
            .send(&with_session(Method::Post, "/api/v1/tokens").json(json!({"name": token_name})));
        // the session has done its job either way
        let _ = self
            .transport
            .send(&with_session(Method::Delete, "/api/v1/session"));
        match created {
            Err(_) => failed(SignInFailure::Unreachable),
            Ok(r) if r.status == 201 => match (r.body["id"].as_i64(), r.body["token"].as_str()) {
                (Some(token_id), Some(token)) => self.signed_in(url, signed_in_as, token_id, token),
                _ => failed(SignInFailure::ServerError),
            },
            Ok(_) => failed(SignInFailure::ServerError),
        }
    }

    /// Cancels every SSO sign-in in progress (the Settings window closed).
    pub fn cancel_sso_sign_ins(&self) {
        for cancel in self.sso.lock().unwrap().values() {
            cancel.cancel();
        }
    }

    /// Blocks until the browser sign-in has ended; the caller runs it on a
    /// thread of its own, so that `CancelSsoSignIn` can reach it meanwhile.
    /// A flow that was cancelled, or whose place a newer one took, answers
    /// nothing: the model has moved on, and a token it minted is revoked.
    fn sso_sign_in(&self, url: String, token_name: &str) -> Vec<SettingsWindowEvent> {
        let cancel = PREPARED
            .with(|p| p.borrow_mut().take())
            .expect("an SSO sign-in is registered by `prepare`");
        let Some(platform) = &self.platform else {
            let mut pending = self.sso.lock().unwrap();
            if pending.get(&url).is_some_and(|c| c.is_same(&cancel)) {
                pending.remove(&url);
            }
            return vec![SettingsWindowEvent::SignInFailed {
                reason: SignInFailure::SsoUnavailable,
            }];
        };
        let open = |target: &str| platform.open_url(target);
        let result = SsoFlow {
            transport: &*self.transport,
            open_url: &open,
            timeout: self.sso_timeout,
            cancel: &cancel,
            clock: &*self.sso_clock,
            listener_closed: None,
        }
        .sign_in(&url, token_name);
        let current = {
            let mut pending = self.sso.lock().unwrap();
            let current = pending.get(&url).is_some_and(|c| c.is_same(&cancel));
            if current {
                pending.remove(&url);
            }
            current
        };
        let superseded = cancel.is_cancelled() || !current;
        match result {
            Ok(signed_in) if superseded => {
                self.discard_token(&url, signed_in.token_id, &signed_in.token);
                Vec::new()
            }
            Ok(signed_in) => vec![self.signed_in(
                url,
                signed_in.username,
                signed_in.token_id,
                signed_in.token.expose(),
            )],
            Err(_) if superseded => Vec::new(),
            Err(reason) => vec![SettingsWindowEvent::SignInFailed { reason }],
        }
    }

    /// Runs a password or guest sign-in as the one of its Server. When the
    /// user gave it up meanwhile (`CancelSignIn`) or a newer one to the same
    /// Server took its place, nothing is answered, and a token it minted is
    /// revoked, as `sso_sign_in` does.
    fn cancellable(
        &self,
        url: &str,
        run: impl FnOnce() -> Vec<SettingsWindowEvent>,
    ) -> Vec<SettingsWindowEvent> {
        let cancel = PREPARED
            .with(|p| p.borrow_mut().take())
            .expect("a sign-in is registered by `prepare`");
        let events = run();
        let current = {
            let mut pending = self.attempts.lock().unwrap();
            let current = pending.get(url).is_some_and(|c| c.is_same(&cancel));
            if current {
                pending.remove(url);
            }
            current
        };
        if current && !cancel.is_cancelled() {
            return events;
        }
        for event in &events {
            if let SettingsWindowEvent::SignInSucceeded {
                url,
                token_id,
                token,
                ..
            } = event
            {
                self.discard_token(url, *token_id, token);
            }
        }
        // a certificate question for an attempt nobody waits for is not asked
        CERTIFICATE_PROBLEM.with(|p| p.borrow_mut().take());
        Vec::new()
    }

    /// Keeps a freshly minted token until it is stored, and reports the sign-in.
    fn signed_in(
        &self,
        url: String,
        username: String,
        token_id: i64,
        token: &str,
    ) -> SettingsWindowEvent {
        SettingsWindowEvent::SignInSucceeded {
            url,
            username,
            token_id,
            token: Secret::new(token),
        }
    }

    /// `GET /api/v1/server-info`, with no credentials. A Server without it
    /// (older, or down) just does not offer the Guest.
    fn server_info(&self, url: &str) -> Result<ServerInfo, ConnectionFailure> {
        let reply = self
            .transport
            .send(&self.request(Method::Get, url, "/api/v1/server-info"))
            .map_err(|_| ConnectionFailure::Unreachable)?;
        match (reply.status, reply.body["guest_access"].as_bool()) {
            (200, Some(guest_access)) => {
                // a Server that does not list its methods takes a password
                let methods = reply.body["sign_in_methods"].as_array();
                let has =
                    |m: &str| methods.is_some_and(|l| l.iter().any(|v| v.as_str() == Some(m)));
                Ok(ServerInfo {
                    guest_access,
                    password: methods.is_none() || has("password"),
                    sso: has("oidc"),
                })
            }
            _ => Err(ConnectionFailure::Unreachable),
        }
    }

    /// Whether the Server serves the Guest: `GET /api/v1/user` with no
    /// credentials answers `{"guest": true}`. Nothing is stored.
    fn connect_as_guest(&self, url: String) -> SettingsWindowEvent {
        let failed = |reason| SettingsWindowEvent::SignInFailed { reason };
        match self
            .transport
            .send(&self.request(Method::Get, &url, "/api/v1/user"))
        {
            Err(_) => failed(SignInFailure::Unreachable),
            Ok(r) if r.status == 401 => failed(SignInFailure::GuestAccessOff),
            Ok(r) if r.status == 200 && r.body["guest"].as_bool() == Some(true) => {
                SettingsWindowEvent::GuestSignInSucceeded { url }
            }
            Ok(_) => failed(SignInFailure::ServerError),
        }
    }

    /// Tests a guest Server. Never sends a token, not even a stale one that
    /// is still stored for the URL.
    fn test_guest_connection(&self, url: &str) -> Result<ConnectionInfo, ConnectionFailure> {
        let version = self
            .transport
            .send(&self.request(Method::Get, url, "/api/v1/version"))
            .map_err(|_| ConnectionFailure::Unreachable)?;
        let version = (version.status == 200)
            .then(|| version.body["version"].as_str().map(str::to_string))
            .flatten();
        let user = self
            .transport
            .send(&self.request(Method::Get, url, "/api/v1/user"))
            .map_err(|_| ConnectionFailure::Unreachable)?;
        match user.status {
            200 if user.body["guest"].as_bool() == Some(true) => Ok(ConnectionInfo {
                version,
                username: String::new(),
                is_admin: false,
            }),
            401 => Err(ConnectionFailure::Unauthorized),
            _ => Err(ConnectionFailure::Unreachable),
        }
    }

    fn test_connection(
        &self,
        url: &str,
        storage: TokenStorage,
    ) -> Result<ConnectionInfo, ConnectionFailure> {
        // public; older Servers lack it, then the version is unknown
        let version = self
            .transport
            .send(&self.request(Method::Get, url, "/api/v1/version"))
            .map_err(|_| ConnectionFailure::Unreachable)?;
        let version = (version.status == 200)
            .then(|| version.body["version"].as_str().map(str::to_string))
            .flatten();
        let token = self
            .secrets
            .token(url, storage)
            .ok_or(ConnectionFailure::Unauthorized)?;
        let user = self
            .transport
            .send(
                &self
                    .request(Method::Get, url, "/api/v1/user")
                    .bearer(&token),
            )
            .map_err(|_| ConnectionFailure::Unreachable)?;
        match (user.status, user.body["username"].as_str()) {
            (200, Some(username)) => Ok(ConnectionInfo {
                version,
                username: username.to_string(),
                is_admin: user.body["is_admin"].as_bool().unwrap_or(false),
            }),
            (401, _) => Err(ConnectionFailure::Unauthorized),
            // the model has no "Server error" failure: anything else the
            // Server cannot serve counts as not reachable
            _ => Err(ConnectionFailure::Unreachable),
        }
    }

    /// One GET of the Server with the User's token: its JSON body.
    fn get_json(&self, url: &str, token: &str, path: &str) -> Result<Value, ServerListFailure> {
        let request = self.request(Method::Get, url, path).bearer(token);
        match self.transport.send(&request) {
            Ok(r) if r.status == 200 => Ok(r.body),
            Ok(r) if r.status == 401 => Err(ServerListFailure::NotSignedIn),
            Ok(r) => Err(ServerListFailure::Status(r.status)),
            Err(_) => Err(ServerListFailure::Unreachable),
        }
    }

    /// `GET /api/v1/databases`: what the Server lists. An answer that is no
    /// list is no answer (it must not pass as "no Databases").
    fn list_databases(&self, url: &str, token: &str) -> Result<Vec<Value>, ServerListFailure> {
        match self.get_json(url, token, "/api/v1/databases")? {
            Value::Array(databases) => Ok(databases),
            _ => Err(ServerListFailure::Unreachable),
        }
    }

    /// The suggested Remap rules of every Database of the Server, in Database
    /// order (the model keeps the first rule of a prefix).
    fn remap_suggestions(
        &self,
        url: &str,
        storage: TokenStorage,
    ) -> Result<Vec<RemapRuleText>, ServerListFailure> {
        let token = self
            .secrets
            .token(url, storage)
            .ok_or(ServerListFailure::NotSignedIn)?;
        let databases = self.list_databases(url, &token)?;
        let mut rules: Vec<RemapRuleText> = Vec::new();
        for name in databases.iter().filter_map(|d| d["name"].as_str()) {
            let body = self.get_json(
                url,
                &token,
                &format!("/api/v1/databases/{name}/remap-suggestions"),
            )?;
            rules.extend(
                remap_rules(&body["rules"])
                    .into_iter()
                    .map(|r| RemapRuleText::new(&r.from, &r.to)),
            );
        }
        Ok(rules)
    }

    /// The Databases the User sees on the Server, with the Export size and
    /// whether it has Folded names where the Server knows them.
    fn sync_databases(
        &self,
        url: &str,
        storage: TokenStorage,
    ) -> Result<Vec<SyncDatabaseInfo>, ServerListFailure> {
        let token = self
            .secrets
            .token(url, storage)
            .ok_or(ServerListFailure::NotSignedIn)?;
        let databases = self.list_databases(url, &token)?;
        Ok(databases
            .iter()
            .filter_map(|d| {
                Some(SyncDatabaseInfo {
                    name: d["name"].as_str()?.to_string(),
                    export_size: d["export_size"].as_u64(),
                    has_folded_names: d["has_folded_names"].as_bool(),
                    has_transform: d["transform"].is_string(),
                })
            })
            .collect())
    }

    /// Deletes one User's Synced index of a Database of the Server, and the
    /// Chunks only it used (as `locate64 remote sync --forget` does). The
    /// running sync coordinator of that Server and User lets go of it first
    /// (the searcher's copy, a Windows mapping), and does not make it again.
    fn delete_synced_index(
        &self,
        url: &str,
        username: &str,
        pin: Option<&Fingerprint>,
        database: &str,
    ) -> Result<(), String> {
        // the name becomes a path
        if !valid_database_name(database) {
            return Err(format!("{database:?} is not a Database name"));
        }
        // the model checked when the user answered; the file may have changed
        // since (and the model may not have loaded it yet)
        if self.file_marks(url, username, database) {
            return Err(format!("the config marks {database:?} for syncing again"));
        }
        self.forget_synced_index(url, username, pin, database)
    }

    /// Deletes every Synced index of `username` on the Server (the config entry
    /// is removed right after, so, unlike `delete_synced_index`, the config's
    /// marks do not hold it back). Returns the Databases that could not be deleted.
    fn delete_synced_indexes(
        &self,
        url: &str,
        username: &str,
        pin: Option<&Fingerprint>,
    ) -> Vec<(String, String)> {
        let Some(root) = self.sync_root() else {
            return vec![(
                String::new(),
                "there is no directory for Synced indexes".into(),
            )];
        };
        let databases = locate64_core::SyncedStorage::new(root)
            .server(url, pin)
            .databases(username);
        databases
            .into_iter()
            .filter_map(|database| {
                self.forget_synced_index(url, username, pin, &database)
                    .err()
                    .map(|e| (database, e))
            })
            .collect()
    }

    fn sync_root(&self) -> Option<PathBuf> {
        self.sync_dir
            .clone()
            .or_else(locate64_core::default_sync_dir)
    }

    /// Lets the running coordinators of this Server and User go of the
    /// Database's Synced index, then deletes it.
    fn forget_synced_index(
        &self,
        url: &str,
        username: &str,
        pin: Option<&Fingerprint>,
        database: &str,
    ) -> Result<(), String> {
        let Some(root) = self.sync_root() else {
            return Err("there is no directory for Synced indexes".into());
        };
        for service in self.sync_services.iter().flat_map(|f| f()) {
            if service.serves(url) && service.is_user(username) {
                service.forget_synced_index(database);
            }
        }
        locate64_core::SyncedStorage::new(root)
            .server(url, pin)
            .forget(username, database)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The Servers of the config `text`; a bad part elsewhere (a Remap rule)
    /// does not hide them, and a text that is no config has none.
    fn servers_of(text: &str) -> Vec<locate64_core::ServerDef> {
        locate64_core::Config::parse_servers_lenient(text)
            .map(|(servers, _)| servers)
            .unwrap_or_default()
    }

    /// Whether the config file marks `database` of the Server for `username`
    /// (any spelling of the URL). A file that is missing or unreadable marks
    /// nothing.
    fn file_marks(&self, url: &str, username: &str, database: &str) -> bool {
        let Ok(text) = std::fs::read_to_string(&self.config_path) else {
            return false;
        };
        let url = locate64_core::normal_url(url);
        Self::servers_of(&text).iter().any(|s| {
            locate64_core::normal_url(&s.url) == url
                && s.username == username
                && s.synced.iter().any(|m| m.database == database)
        })
    }

    /// The config was written: a Synced index marked again is synced again.
    fn unblock_marked_synced_indexes(&self, text: &str) {
        let Some(services) = &self.sync_services else {
            return;
        };
        let servers = Self::servers_of(text);
        let services = services();
        for server in &servers {
            for service in crate::sync_host::services_of(&services, &server.url, &server.username) {
                service.unblock_marked(&server.synced);
            }
        }
    }

    /// Whether the config file, as it is now, has no Database `name`: its
    /// Index may be deleted. A file that is missing has none; one that exists
    /// but cannot be read or parsed may have it, so nothing is deleted.
    fn index_is_free(&self, name: &str) -> bool {
        let text = match std::fs::read_to_string(&self.config_path) {
            Ok(text) => text,
            Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
        };
        match locate64_core::Config::parse(&text) {
            Ok(config) => config.databases().iter().all(|d| d.name() != name),
            Err(_) => false,
        }
    }

    /// The config file changed behind the window's back (a hand edit, the
    /// CLI): a Synced index it marks again is synced again. Reads the file as
    /// it is now, since an older text may mark what was deleted after it.
    pub fn config_changed(&self) {
        if let Ok(text) = std::fs::read_to_string(&self.config_path) {
            self.unblock_marked_synced_indexes(&text);
        }
    }

    /// One call to the Server's Admin endpoints (Users and Access rules).
    fn admin(
        &self,
        url: &str,
        storage: TokenStorage,
        action: &AdminAction,
    ) -> Result<AdminOutcome, AdminFailure> {
        let token = self
            .secrets
            .token(url, storage)
            .ok_or(AdminFailure::NotSignedIn)?;
        let is_list = matches!(action, AdminAction::ListUsers);
        let rules_path = |user: &str| {
            format!(
                "/api/v1/users/{}/rules",
                locate64_core::percent_encode_component(user)
            )
        };
        let user_path = |name: &str| {
            format!(
                "/api/v1/users/{}",
                locate64_core::percent_encode_component(name)
            )
        };
        let request = match action {
            AdminAction::GuestAccess(GuestAccessAction::Get) => {
                self.request(Method::Get, url, "/api/v1/admin/settings/guest-access")
            }
            AdminAction::GuestAccess(GuestAccessAction::Set { enabled }) => self
                .request(Method::Put, url, "/api/v1/admin/settings/guest-access")
                .json(json!({"enabled": enabled})),
            AdminAction::PublicUrl(PublicUrlAction::Get) => {
                self.request(Method::Get, url, "/api/v1/admin/settings/public-url")
            }
            AdminAction::PublicUrl(PublicUrlAction::Set { url: text }) => self
                .request(Method::Put, url, "/api/v1/admin/settings/public-url")
                .json(
                    json!({"public_url": if text.is_empty() { Value::Null } else { json!(text) }}),
                ),
            AdminAction::ListUsers => self.request(Method::Get, url, "/api/v1/users"),
            AdminAction::CreateUser { name, password } => self
                .request(Method::Post, url, "/api/v1/users")
                .json(json!({"name": name, "password": password.expose()})),
            AdminAction::SetDisabled { name, disabled } => self
                .request(Method::Patch, url, &user_path(name))
                .json(json!({"disabled": disabled})),
            AdminAction::ResetPassword { name, password } => self
                .request(Method::Patch, url, &user_path(name))
                .json(json!({"password": password.expose()})),
            AdminAction::DeleteUser { name } => self.request(Method::Delete, url, &user_path(name)),
            AdminAction::Access(access) => match access {
                AccessAction::ListRules {
                    who: AccessPrincipal::Guest,
                } => self.request(Method::Get, url, "/api/v1/guest/rules"),
                AccessAction::AddRule {
                    who: AccessPrincipal::Guest,
                    rule,
                } => self
                    .request(Method::Post, url, "/api/v1/guest/rules")
                    .json(rule_json(rule)),
                AccessAction::ReplaceRule {
                    who: AccessPrincipal::Guest,
                    id,
                    rule,
                } => self
                    .request(Method::Put, url, &format!("/api/v1/guest/rules/{id}"))
                    .json(rule_json(rule)),
                AccessAction::DeleteRule {
                    who: AccessPrincipal::Guest,
                    id,
                } => self.request(Method::Delete, url, &format!("/api/v1/guest/rules/{id}")),
                AccessAction::Preview {
                    who: AccessPrincipal::Guest,
                    database,
                } => {
                    let mut path = "/api/v1/guest/effective-rules".to_string();
                    if let Some(database) = database {
                        path = format!(
                            "{path}?database={}",
                            locate64_core::percent_encode_component(database)
                        );
                    }
                    self.request(Method::Get, url, &path)
                }
                AccessAction::ListDatabases => self.request(Method::Get, url, "/api/v1/databases"),
                AccessAction::ListRules {
                    who: AccessPrincipal::User(user),
                } => self.request(Method::Get, url, &rules_path(user)),
                AccessAction::AddRule {
                    who: AccessPrincipal::User(user),
                    rule,
                } => self
                    .request(Method::Post, url, &rules_path(user))
                    .json(rule_json(rule)),
                AccessAction::ReplaceRule {
                    who: AccessPrincipal::User(user),
                    id,
                    rule,
                } => self
                    .request(Method::Put, url, &format!("{}/{id}", rules_path(user)))
                    .json(rule_json(rule)),
                AccessAction::DeleteRule {
                    who: AccessPrincipal::User(user),
                    id,
                } => self.request(Method::Delete, url, &format!("{}/{id}", rules_path(user))),
                AccessAction::Preview {
                    who: AccessPrincipal::User(user),
                    database,
                } => {
                    let mut path = format!(
                        "/api/v1/users/{}/effective-rules",
                        locate64_core::percent_encode_component(user)
                    );
                    if let Some(database) = database {
                        path = format!(
                            "{path}?database={}",
                            locate64_core::percent_encode_component(database)
                        );
                    }
                    self.request(Method::Get, url, &path)
                }
                AccessAction::BrowseDirectories { database, query } => self
                    .request(Method::Post, url, "/api/v1/search")
                    .json(json!({
                        "query": query,
                        "databases": [database],
                        "sort": "path",
                        "stream": false,
                    })),
            },
            AdminAction::Databases(action) => self.database_request(url, action),
            AdminAction::Credentials(action) => {
                let base = |user: &str, what: &str| {
                    format!(
                        "/api/v1/users/{}/{what}",
                        locate64_core::percent_encode_component(user)
                    )
                };
                match action {
                    CredentialAction::ListTokens { user } => {
                        self.request(Method::Get, url, &base(user, "tokens"))
                    }
                    CredentialAction::RevokeToken { user, id } => self.request(
                        Method::Delete,
                        url,
                        &format!("{}/{id}", base(user, "tokens")),
                    ),
                    CredentialAction::ListSessions { user } => {
                        self.request(Method::Get, url, &base(user, "sessions"))
                    }
                    CredentialAction::EndSession { user, id } => self.request(
                        Method::Delete,
                        url,
                        &format!("{}/{id}", base(user, "sessions")),
                    ),
                    CredentialAction::CreateSignInLink { user } => {
                        self.request(Method::Post, url, &base(user, "sign-in-link"))
                    }
                }
            }
        }
        .bearer(&token);
        let response = self
            .transport
            .send(&request)
            .map_err(|_| AdminFailure::Unreachable)?;
        match response.status {
            200 | 201 | 202 | 204 => {}
            400 if matches!(action, AdminAction::PublicUrl(_)) => {
                return Err(match response.body["args"]["reason"].as_str() {
                    Some("not_a_url") => AdminFailure::PublicUrlNotAUrl,
                    Some("scheme") => AdminFailure::PublicUrlScheme,
                    Some("query_or_fragment") => AdminFailure::PublicUrlQueryOrFragment,
                    _ => AdminFailure::Invalid,
                });
            }
            400 => {
                let problems = field_problems(&response.body);
                return if matches!(action, AdminAction::Databases(_)) && !problems.is_empty() {
                    Ok(AdminOutcome::Rejected(problems))
                } else {
                    Err(AdminFailure::Invalid)
                };
            }
            401 => return Err(AdminFailure::NotSignedIn),
            403 => return Err(AdminFailure::NotAllowed),
            // listing a User that is not there makes no sense: the Server is odd
            404 if !is_list => return Err(AdminFailure::NotFound),
            409 if matches!(action, AdminAction::PublicUrl(_)) => {
                return Err(match response.body["code"].as_str() {
                    Some("locked") => AdminFailure::PublicUrlLocked,
                    _ => AdminFailure::ServerError,
                });
            }
            409 => {
                return Err(match response.body["code"].as_str() {
                    Some("user_exists") => AdminFailure::UserExists,
                    Some("admin_protected") => AdminFailure::AdminProtected,
                    Some("database_exists") => AdminFailure::DatabaseExists,
                    Some("update_already_running") => AdminFailure::UpdateRunning,
                    Some("database_busy") => AdminFailure::DatabaseBusy,
                    Some("exclude_managed") => AdminFailure::ExcludeManaged,
                    Some("locked") => AdminFailure::GuestAccessLocked,
                    _ => AdminFailure::ServerError,
                });
            }
            _ => return Err(AdminFailure::ServerError),
        }
        if let AdminAction::Access(access) = action {
            return match access {
                AccessAction::BrowseDirectories { .. } => {
                    self.browse_pages(url, &token, &response.body)
                }
                other => access_outcome(other, &response.body),
            };
        }
        if let AdminAction::GuestAccess(_) = action {
            return self.guest_access_outcome(url, &response.body);
        }
        if let AdminAction::PublicUrl(_) = action {
            let body = &response.body;
            if !body["public_url"].is_null() && !body["public_url"].is_string() {
                return Err(AdminFailure::ServerError);
            }
            return Ok(AdminOutcome::PublicUrl {
                url: body["public_url"].as_str().map(str::to_string),
                locked: body["locked"].as_bool().unwrap_or(false),
                warning_http: body["warning"].as_str() == Some("http"),
            });
        }
        if let AdminAction::Databases(db) = action {
            return database_outcome(db, &response.body);
        }
        if let AdminAction::Credentials(action) = action {
            return credential_outcome(action, &response.body);
        }
        if !is_list {
            return Ok(AdminOutcome::Done);
        }
        let users = response
            .body
            .as_array()
            .ok_or(AdminFailure::ServerError)?
            .iter()
            .filter_map(|u| {
                Some(ListedUser {
                    name: u["name"].as_str()?.to_string(),
                    is_admin: u["is_admin"].as_bool().unwrap_or(false),
                    disabled: u["disabled"].as_bool().unwrap_or(false),
                    managed: ManagedUser {
                        password: managed_by(&u["managed"]["password"]),
                        disabled: managed_by(&u["managed"]["disabled"]),
                        rules: managed_by(&u["managed"]["rules"]),
                        exists: managed_by(&u["managed"]["exists"]),
                    },
                })
            })
            .collect();
        Ok(AdminOutcome::Users(users))
    }

    /// The Guest access switch as the Server says it, and (from the public
    /// `server-info`, read afterwards) whether the Guest sees any Database.
    fn guest_access_outcome(&self, url: &str, body: &Value) -> Result<AdminOutcome, AdminFailure> {
        let enabled = body["enabled"].as_bool().ok_or(AdminFailure::ServerError)?;
        let has_access = self
            .transport
            .send(&self.request(Method::Get, url, "/api/v1/server-info"))
            .ok()
            .filter(|r| r.status == 200)
            .and_then(|r| r.body["guest_has_access"].as_bool());
        Ok(AdminOutcome::GuestAccess {
            enabled,
            locked: body["locked"].as_bool().unwrap_or(false),
            has_access,
        })
    }

    /// The request of a Databases call.
    fn database_request(&self, url: &str, action: &ServerDatabaseAction) -> crate::server::Request {
        let database = |name: &str| {
            format!(
                "/api/v1/admin/databases/{}",
                locate64_core::percent_encode_component(name)
            )
        };
        match action {
            ServerDatabaseAction::List => self.request(Method::Get, url, "/api/v1/admin/databases"),
            ServerDatabaseAction::Status => self.request(Method::Get, url, "/api/v1/databases"),
            ServerDatabaseAction::GetExclude => {
                self.request(Method::Get, url, "/api/v1/admin/exclude")
            }
            ServerDatabaseAction::SetExclude(patterns) => self
                .request(Method::Put, url, "/api/v1/admin/exclude")
                .json(json!({"patterns": patterns})),
            ServerDatabaseAction::Create(spec) => self
                .request(Method::Post, url, "/api/v1/admin/databases")
                .json(spec_json(spec)),
            ServerDatabaseAction::Replace(spec) => self
                .request(Method::Put, url, &database(&spec.name))
                .json(spec_json(spec)),
            ServerDatabaseAction::Delete { name } => {
                self.request(Method::Delete, url, &database(name))
            }
            ServerDatabaseAction::TriggerUpdate { name } => {
                self.request(Method::Post, url, &format!("{}/update", database(name)))
            }
            ServerDatabaseAction::StopUpdate { name } => {
                self.request(Method::Delete, url, &format!("{}/update", database(name)))
            }
            ServerDatabaseAction::History { name } => {
                self.request(Method::Get, url, &format!("{}/updates", database(name)))
            }
            ServerDatabaseAction::SetRemapSuggestions { name, rules } => self
                .request(
                    Method::Put,
                    url,
                    &format!("{}/remap-suggestions", database(name)),
                )
                .json(json!({
                    "rules": rules.iter().map(|r| json!({"from": r.from, "to": r.to}))
                        .collect::<Vec<_>>(),
                })),
        }
    }

    /// The directory Hits of a picker search: the first page and then, up to
    /// `BROWSE_PAGES` pages in all, the later pages of the stored result
    /// (`GET /api/v1/search/{id}?offset=`). `truncated` when Hits remain.
    fn browse_pages(
        &self,
        url: &str,
        token: &str,
        first: &Value,
    ) -> Result<AdminOutcome, AdminFailure> {
        let mut paths = Vec::new();
        let mut page = first.clone();
        for n in 1..=BROWSE_PAGES {
            let hits = page["hits"].as_array().ok_or(AdminFailure::ServerError)?;
            paths.extend(
                hits.iter()
                    .filter(|h| h["type"].as_str() == Some("dir"))
                    .filter_map(|h| h["path"].as_str().map(String::from)),
            );
            let offset = page["offset"].as_u64().unwrap_or(0) + hits.len() as u64;
            let more = !hits.is_empty() && page["total"].as_u64().unwrap_or(0) > offset;
            // a capped result has more Hits than the Server kept
            let capped = page["capped"].as_bool().unwrap_or(false);
            let id = page["result_id"].as_str().filter(|_| more);
            let Some(id) = id else {
                return Ok(AdminOutcome::Directories {
                    paths,
                    truncated: more || capped,
                });
            };
            if n == BROWSE_PAGES {
                break;
            }
            let request = self
                .request(
                    Method::Get,
                    url,
                    &format!(
                        "/api/v1/search/{}?offset={offset}",
                        locate64_core::percent_encode_component(id)
                    ),
                )
                .bearer(token);
            let response = self
                .transport
                .send(&request)
                .map_err(|_| AdminFailure::Unreachable)?;
            match response.status {
                200 => page = response.body,
                // the stored result went away: what was read will do
                410 => break,
                401 => return Err(AdminFailure::NotSignedIn),
                _ => return Err(AdminFailure::ServerError),
            }
        }
        Ok(AdminOutcome::Directories {
            paths,
            truncated: true,
        })
    }

    fn revoke(&self, url: &str, token_id: i64, storage: TokenStorage) -> Result<(), RevokeFailure> {
        let token = self
            .secrets
            .token(url, storage)
            .ok_or(RevokeFailure::ServerError)?;
        let request = self
            .request(Method::Delete, url, &format!("/api/v1/tokens/{token_id}"))
            .bearer(&token);
        match self.transport.send(&request) {
            Err(_) => Err(RevokeFailure::Unreachable),
            // a token the Server no longer knows is as good as revoked
            Ok(r) if matches!(r.status, 200 | 204 | 404) => Ok(()),
            Ok(_) => Err(RevokeFailure::ServerError),
        }
    }
}

/// The body of a Database call.
fn spec_json(spec: &ServerDatabaseSpec) -> Value {
    json!({
        "name": spec.name,
        "transform": spec.transform,
        "one_filesystem": spec.one_filesystem,
        "schedule": spec.schedule,
        "roots": spec.roots.iter().map(|r| json!({
            "scan_path": r.scan_path,
            "published_path": r.published_path,
            "exclude": r.exclude,
            "global_exclude": r.global_exclude,
        })).collect::<Vec<_>>(),
    })
}

/// The field errors of an `invalid_web_links` body: `links[i].prefix` or
/// `links[i].url` with `invalid_prefix`, `invalid_url` or `duplicate_prefix`.
/// An entry that is none of these is left out.
fn web_link_field_errors(body: &Value) -> Vec<WebLinkFieldError> {
    field_problems(body)
        .into_iter()
        .filter_map(|e| {
            let rest = e.field.strip_prefix("links[")?;
            let (index, field) = rest.split_once("].")?;
            Some(WebLinkFieldError {
                index: index.parse().ok()?,
                field: match field {
                    "prefix" => WebLinkField::Prefix,
                    "url" => WebLinkField::Url,
                    _ => return None,
                },
                problem: match e.problem.as_str() {
                    "invalid_prefix" => WebLinkProblem::InvalidPrefix,
                    "invalid_url" => WebLinkProblem::InvalidUrl,
                    "duplicate_prefix" => WebLinkProblem::DuplicatePrefix,
                    _ => return None,
                },
            })
        })
        .collect()
}

/// The field problems of a 400 error body (`args.errors`).
fn field_problems(body: &Value) -> Vec<ServerFieldProblem> {
    body["args"]["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            Some(ServerFieldProblem {
                field: e["field"].as_str()?.to_string(),
                problem: e["problem"].as_str()?.to_string(),
            })
        })
        .collect()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(String::from))
        .collect()
}

/// What a successful Databases call returned, from the response body.
fn database_outcome(
    action: &ServerDatabaseAction,
    body: &Value,
) -> Result<AdminOutcome, AdminFailure> {
    let items = || body.as_array().ok_or(AdminFailure::ServerError);
    match action {
        ServerDatabaseAction::List => Ok(AdminOutcome::ServerDatabases(
            items()?
                .iter()
                .filter_map(|d| {
                    Some(ServerDatabase {
                        spec: ServerDatabaseSpec {
                            name: d["name"].as_str()?.to_string(),
                            transform: d["transform"].as_str().map(String::from),
                            one_filesystem: d["one_filesystem"].as_bool().unwrap_or(true),
                            schedule: d["schedule"].as_str().map(String::from),
                            roots: d["roots"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|r| {
                                    Some(ServerRootSpec {
                                        scan_path: r["scan_path"].as_str()?.to_string(),
                                        published_path: r["published_path"].as_str()?.to_string(),
                                        exclude: strings(&r["exclude"]),
                                        global_exclude: r["global_exclude"]
                                            .as_bool()
                                            .unwrap_or(true),
                                    })
                                })
                                .collect(),
                        },
                        managed_by: managed_by(&d["managed_by"]),
                        schedule_managed_by: managed_by(&d["schedule_managed_by"]),
                        remap_suggestions: remap_rules(&d["remap_suggestions"]),
                    })
                })
                .collect(),
        )),
        ServerDatabaseAction::GetExclude | ServerDatabaseAction::SetExclude(_) => {
            Ok(AdminOutcome::ServerExclusions(ServerGlobalExclusions {
                patterns: strings(&body["patterns"]),
                managed_by: managed_by(&body["managed_by"]),
            }))
        }
        ServerDatabaseAction::Status => Ok(AdminOutcome::ServerDatabaseStatuses(
            items()?
                .iter()
                .filter_map(|d| {
                    Some(ServerDatabaseStatus {
                        name: d["name"].as_str()?.to_string(),
                        state: ServerUpdateState::from_wire(d["update_state"].as_str()?)?,
                        last_updated: d["last_updated"].as_u64(),
                        entries: d["entries"].as_u64().unwrap_or(0),
                        progress: crate::update_host::progress_report(
                            &d["update_progress"],
                            std::time::SystemTime::now(),
                        ),
                    })
                })
                .collect(),
        )),
        ServerDatabaseAction::TriggerUpdate { .. } => Ok(AdminOutcome::UpdateStarted(
            body["state"]
                .as_str()
                .and_then(ServerUpdateState::from_wire)
                .ok_or(AdminFailure::ServerError)?,
        )),
        ServerDatabaseAction::History { name } => Ok(AdminOutcome::ServerUpdateHistory {
            name: name.clone(),
            records: items()?
                .iter()
                .filter_map(|u| {
                    let outcome = match u["state"].as_str()? {
                        "succeeded" => ServerUpdateOutcome::Succeeded {
                            entries: u["entries"].as_u64().unwrap_or(0),
                            error_count: u["error_count"].as_u64().unwrap_or(0),
                            excluded_dirs: u["excluded_dirs"].as_u64().unwrap_or(0),
                            errors: u["errors"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|e| {
                                    Some(ServerPathProblem {
                                        path: e["path"].as_str()?.to_string(),
                                        message: e["message"].as_str()?.to_string(),
                                    })
                                })
                                .collect(),
                        },
                        "failed" => ServerUpdateOutcome::Failed {
                            why: u["failure"].as_str().unwrap_or_default().to_string(),
                        },
                        _ => return None,
                    };
                    Some(ServerUpdateRecord {
                        started: u["started"].as_u64()?,
                        finished: u["finished"].as_u64()?,
                        duration_ms: u["duration_ms"].as_u64().unwrap_or(0),
                        trigger: ServerUpdateTrigger::from_wire(
                            u["trigger"].as_str().unwrap_or_default(),
                        ),
                        outcome,
                        error_list: u["error_list"].as_bool().unwrap_or(false),
                    })
                })
                .collect(),
        }),
        _ => Ok(AdminOutcome::Done),
    }
}

fn managed_by(v: &Value) -> Option<ManagedBy> {
    v.as_str().and_then(ManagedBy::from_wire)
}

fn remap_rules(v: &Value) -> Vec<ServerRemapSuggestion> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(ServerRemapSuggestion {
                from: r["from"].as_str()?.to_string(),
                to: r["to"].as_str()?.to_string(),
            })
        })
        .collect()
}

/// Pages of a picker search that are read at most.
const BROWSE_PAGES: usize = 10;

/// The body of a rule call.
fn rule_json(rule: &RuleSpec) -> Value {
    json!({
        "database": rule.database,
        "path": rule.path,
        "effect": match rule.effect {
            AccessEffect::Allow => "allow",
            AccessEffect::Deny => "deny",
        },
        "permission": permission_name(rule.permission),
    })
}

fn permission_name(p: AccessPermission) -> &'static str {
    match p {
        AccessPermission::Metadata => "metadata",
        AccessPermission::Content => "content",
    }
}

fn permission_of(v: &Value) -> Option<AccessPermission> {
    match v.as_str()? {
        "content" => Some(AccessPermission::Content),
        "metadata" => Some(AccessPermission::Metadata),
        _ => None,
    }
}

/// What a successful tokens, sessions or sign-in link call returned, from the
/// response body.
fn credential_outcome(
    action: &CredentialAction,
    body: &Value,
) -> Result<AdminOutcome, AdminFailure> {
    let items = || body.as_array().ok_or(AdminFailure::ServerError);
    match action {
        CredentialAction::ListTokens { .. } => Ok(AdminOutcome::Tokens(
            items()?
                .iter()
                .filter_map(|t| {
                    Some(ListedToken {
                        id: t["id"].as_i64()?,
                        name: t["name"].as_str()?.to_string(),
                        created: t["created"].as_u64()?,
                    })
                })
                .collect(),
        )),
        CredentialAction::ListSessions { .. } => Ok(AdminOutcome::Sessions(
            items()?
                .iter()
                .filter_map(|s| {
                    Some(ListedSession {
                        id: s["id"].as_i64()?,
                        expires: s["expires"].as_u64()?,
                    })
                })
                .collect(),
        )),
        CredentialAction::CreateSignInLink { .. } => Ok(AdminOutcome::SignInLink {
            path: body["path"]
                .as_str()
                .ok_or(AdminFailure::ServerError)?
                .to_string(),
            // with a Public URL the Server also returns the complete link
            url: body["url"].as_str().map(str::to_string),
            expires: body["expires"].as_u64().ok_or(AdminFailure::ServerError)?,
        }),
        CredentialAction::RevokeToken { .. } | CredentialAction::EndSession { .. } => {
            Ok(AdminOutcome::Done)
        }
    }
}

/// What a successful Access rules call returned, from the response body.
fn access_outcome(action: &AccessAction, body: &Value) -> Result<AdminOutcome, AdminFailure> {
    let items = || body.as_array().ok_or(AdminFailure::ServerError);
    match action {
        AccessAction::ListDatabases => Ok(AdminOutcome::Databases(
            items()?
                .iter()
                .filter_map(|d| d["name"].as_str().map(String::from))
                .collect(),
        )),
        AccessAction::ListRules { .. } => Ok(AdminOutcome::Rules(
            items()?
                .iter()
                .filter_map(|r| {
                    Some(ListedRule {
                        id: r["id"].as_i64()?,
                        rule: RuleSpec {
                            database: r["database"].as_str()?.to_string(),
                            path: r["path"].as_str().map(String::from),
                            effect: match r["effect"].as_str()? {
                                "allow" => AccessEffect::Allow,
                                "deny" => AccessEffect::Deny,
                                _ => return None,
                            },
                            permission: permission_of(&r["permission"])?,
                        },
                    })
                })
                .collect(),
        )),
        AccessAction::Preview { .. } => Ok(AdminOutcome::Preview(
            items()?
                .iter()
                .filter_map(|d| {
                    Some(DatabasePreview {
                        database: d["database"].as_str()?.to_string(),
                        access: match d["access"].as_str()? {
                            "none" => PreviewAccess::None,
                            "full" => PreviewAccess::Full,
                            "restricted" => PreviewAccess::Restricted,
                            _ => return None,
                        },
                        allow: d["allow"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|a| {
                                Some(PreviewAllow {
                                    path: a["path"].as_str()?.to_string(),
                                    permission: permission_of(&a["permission"])?,
                                })
                            })
                            .collect(),
                        deny: d["deny"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|p| p.as_str().map(String::from))
                            .collect(),
                        entries: d["entries"].as_u64(),
                    })
                })
                .collect(),
        )),
        // a rule change (the picker's search is read in `browse_pages`):
        // nothing in the body is used
        _ => Ok(AdminOutcome::Done),
    }
}

/// The config file's text for the Settings model. A file that is not there is
/// an empty config; one that cannot be read is an error, so that a save never
/// overwrites what could not be read.
pub fn read_config_text(path: &std::path::Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// This machine's name, for naming API tokens.
pub fn device_name() -> Option<String> {
    gethostname::gethostname()
        .into_string()
        .ok()
        .filter(|n| !n.trim().is_empty())
}
