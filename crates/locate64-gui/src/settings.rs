//! Executes the commands of the settings model: config writes, Server calls
//! and token storage. HTTP sits behind [`Transport`], so this is testable
//! without a network or a keychain.

use crate::clock::{Clock, SystemClock};
use crate::desktop::DesktopPlatform;
use crate::exists::ExistenceChecker;
use crate::secrets::SecretStore;
use crate::server::{CancelSignal, Method, Request, TokenStore, Transport, endpoint};
use crate::sso::{SIGN_IN_TIMEOUT, SsoFlow};
use locate64_core::TokenStorage;
use locate64_core::settings_window::{
    AccessAction, AccessEffect, AccessPermission, AccessPrincipal, AdminAction, AdminFailure,
    AdminOutcome, ConnectionFailure, ConnectionInfo, CredentialAction, DatabasePreview,
    GuestAccessAction, ListedRule, ListedSession, ListedToken, ListedUser, ManagedBy, ManagedUser,
    PreviewAccess, PreviewAllow, RemapRuleText, RemapSuggestionsFailure, RevokeFailure, RuleSpec,
    Secret, ServerDatabase, ServerDatabaseAction, ServerDatabaseSpec, ServerDatabaseStatus,
    ServerFieldProblem, ServerGlobalExclusions, ServerInfo, ServerPathProblem,
    ServerRemapSuggestion, ServerRootSpec, ServerUpdateOutcome, ServerUpdateRecord,
    ServerUpdateState, ServerUpdateTrigger, SettingsWindowCommand, SettingsWindowEvent,
    SignInFailure,
};
use locate64_core::{WriteMode as Mode, replace_user_file};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Time allowed for one Settings request.
const TIMEOUT: Duration = Duration::from_secs(15);
const CSRF_HEADER: &str = "X-Locate64-Csrf";

/// Asks the user for a folder with the platform's native dialog.
pub trait FolderDialog: Send + Sync {
    /// Blocks until the user picked a folder (`None` when cancelled or when
    /// no dialog is available).
    fn pick_folder(&self) -> Option<PathBuf>;
}

/// The platform's folder dialog (the XDG portal on Linux).
pub struct NativeFolderDialog;

impl FolderDialog for NativeFolderDialog {
    #[cfg(target_os = "linux")]
    fn pick_folder(&self) -> Option<PathBuf> {
        rfd::FileDialog::new().pick_folder()
    }
    // TODO(settings-window/16 per-OS): Windows and macOS dialogs.
    #[cfg(not(target_os = "linux"))]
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
    /// The token and id of the last sign-in, until it is stored.
    minted: Mutex<Option<Minted>>,
    folder_dialog: Option<Arc<dyn FolderDialog>>,
    platform: Option<Arc<dyn DesktopPlatform + Send + Sync>>,
    /// How long an SSO sign-in waits for the browser.
    sso_timeout: Duration,
    /// The time the sign-in timeout is counted in.
    sso_clock: Arc<dyn Clock>,
    /// The SSO sign-in in progress for each Server, to cancel it.
    sso: Mutex<HashMap<String, CancelSignal>>,
    /// Looks at Remap targets without hanging on a dead share.
    checker: ExistenceChecker,
}

struct Minted {
    url: String,
    token_id: i64,
    token: Secret,
}

impl SettingsHost {
    /// A host that writes `config_path` and keeps tokens in `secrets`.
    pub fn new(
        transport: Box<dyn Transport>,
        secrets: Arc<SecretStore>,
        config_path: PathBuf,
    ) -> SettingsHost {
        SettingsHost {
            transport,
            secrets,
            config_path,
            data_dir: None,
            minted: Mutex::new(None),
            folder_dialog: None,
            platform: None,
            sso_timeout: SIGN_IN_TIMEOUT,
            sso_clock: Arc::new(SystemClock),
            sso: Mutex::new(HashMap::new()),
            checker: ExistenceChecker::native(),
        }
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

    /// Runs one command (blocking) and returns the events to feed back.
    pub fn execute(&self, command: SettingsWindowCommand) -> Vec<SettingsWindowEvent> {
        match command {
            SettingsWindowCommand::WriteConfig { id, text } => {
                match replace_user_file(&self.config_path, text.as_bytes(), Mode::KeepExisting) {
                    Ok(()) => vec![SettingsWindowEvent::ConfigWritten { id }],
                    Err(e) => {
                        eprintln!("locate64-gui: writing the config failed: {e}");
                        vec![SettingsWindowEvent::ConfigWriteFailed { id }]
                    }
                }
            }
            SettingsWindowCommand::SignIn {
                url,
                username,
                password,
                token_name,
                // TODO(settings-window/16, pass 7): the GUI transport speaks plain
                // HTTP only; pinned TLS (and CertificateUntrusted / CertificateChanged
                // answers) waits for it.
                pin: _,
            } => vec![self.sign_in(url, &username, &password, &token_name)],
            // The GUI transport speaks plain HTTP only (see `SignIn` above): a
            // pinned or https Server cannot sign in through SSO either yet.
            SettingsWindowCommand::SsoSignIn {
                url,
                token_name,
                pin: _,
            } => self.sso_sign_in(url, &token_name),
            SettingsWindowCommand::CancelSsoSignIn { url } => {
                if let Some(cancel) = self.sso.lock().unwrap().get(&url) {
                    cancel.cancel();
                }
                Vec::new()
            }
            SettingsWindowCommand::StoreSecret {
                url,
                secret,
                storage,
            } => {
                match self.secrets.write(&url, secret.expose(), storage) {
                    Ok(()) => Vec::new(),
                    Err(e) => {
                        eprintln!("locate64-gui: storing the API token failed: {e}");
                        // the token is useless unstored: take it back
                        let minted = self.minted.lock().unwrap().take();
                        if let Some(m) = minted.filter(|m| m.url == url) {
                            self.discard_token(&m.url, m.token_id, &m.token);
                        }
                        vec![SettingsWindowEvent::SecretStoreFailed { url }]
                    }
                }
            }
            SettingsWindowCommand::DeleteSecret { url, storage } => {
                if let Err(e) = self.secrets.delete(&url, storage) {
                    eprintln!("locate64-gui: deleting the API token failed: {e}");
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
                vec![self.connect_as_guest(url)]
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
                if let Some(dir) = &self.data_dir {
                    for file in locate64_core::index_files(dir, &database) {
                        match std::fs::remove_file(&file) {
                            Ok(()) => {}
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            Err(e) => {
                                eprintln!("locate64-gui: deleting {} failed: {e}", file.display())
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
                    eprintln!("locate64-gui: cannot open {}: {e:?}", path.display());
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
                    None => Err(RemapSuggestionsFailure::NotSignedIn),
                };
                vec![SettingsWindowEvent::RemapSuggestionsReported { server, result }]
            }
            SettingsWindowCommand::AdminRequest {
                server,
                storage,
                // TODO(settings-window/16, pass 7): the GUI transport speaks plain HTTP only (see
                // `SignIn` above), so a pin is not used yet.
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
            // The windows' colours follow in settings_app.rs.
            // TODO(settings-window/16): re-localise the open windows, and clear the saved
            // search History (stored by the search-window host).
            SettingsWindowCommand::ThemeChanged { .. }
            | SettingsWindowCommand::ColorSchemeChanged { .. }
            | SettingsWindowCommand::LanguageChanged { .. }
            | SettingsWindowCommand::ClearHistory => Vec::new(),
            // The window closes itself (settings_app.rs); the host has nothing to do.
            SettingsWindowCommand::CloseWindow => Vec::new(),
            SettingsWindowCommand::CheckProtocolRegistration
            | SettingsWindowCommand::SetProtocolRegistration { .. } => std::env::current_exe()
                .ok()
                .and_then(|exe| {
                    crate::protocol::answer_settings_command(
                        &crate::desktop::NativePlatform::default(),
                        &exe,
                        &command,
                    )
                })
                .into_iter()
                .collect(),
            // TODO(export-sync): Synced indexes do not exist yet, so there is nothing to delete.
            SettingsWindowCommand::DeleteSyncedIndexes { .. } => Vec::new(),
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
            // TODO(settings-window/16): run `locate64 schedule install|remove|status` and answer
            // ScheduleChanged / ScheduleStatusReported.
            SettingsWindowCommand::InstallSchedule { .. }
            | SettingsWindowCommand::RemoveSchedule
            | SettingsWindowCommand::QuerySchedule => Vec::new(),
        }
    }

    fn request(&self, method: Method, base: &str, path: &str) -> Request {
        Request::new(method, endpoint(base, path), TIMEOUT)
    }

    /// Revokes a freshly minted token that will not be kept (the Settings
    /// window went away, or it could not be stored), authenticating with it.
    pub fn discard_token(&self, url: &str, token_id: i64, token: &Secret) {
        let request = self
            .request(Method::Delete, url, &format!("/api/v1/tokens/{token_id}"))
            .bearer(token.expose());
        if self.transport.send(&request).is_err() {
            eprintln!("locate64-gui: could not revoke an unused API token on {url}");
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
        let Some(platform) = &self.platform else {
            return vec![SettingsWindowEvent::SignInFailed {
                reason: SignInFailure::SsoUnavailable,
            }];
        };
        let cancel = CancelSignal::default();
        if let Some(older) = self.sso.lock().unwrap().insert(url.clone(), cancel.clone()) {
            older.cancel();
        }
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

    /// Keeps a freshly minted token until it is stored, and reports the sign-in.
    fn signed_in(
        &self,
        url: String,
        username: String,
        token_id: i64,
        token: &str,
    ) -> SettingsWindowEvent {
        *self.minted.lock().unwrap() = Some(Minted {
            url: url.clone(),
            token_id,
            token: Secret::new(token),
        });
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
            (200, Some(guest_access)) => Ok(ServerInfo { guest_access }),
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

    /// The suggested Remap rules of every Database of the Server, in Database
    /// order (the model keeps the first rule of a prefix).
    fn remap_suggestions(
        &self,
        url: &str,
        storage: TokenStorage,
    ) -> Result<Vec<RemapRuleText>, RemapSuggestionsFailure> {
        let token = self
            .secrets
            .token(url, storage)
            .ok_or(RemapSuggestionsFailure::NotSignedIn)?;
        let get = |path: &str| {
            let request = self.request(Method::Get, url, path).bearer(&token);
            match self.transport.send(&request) {
                Ok(r) if r.status == 200 => Ok(r.body),
                Ok(r) => Err(RemapSuggestionsFailure::Status(r.status)),
                Err(_) => Err(RemapSuggestionsFailure::Unreachable),
            }
        };
        let databases = get("/api/v1/databases")?;
        let mut rules: Vec<RemapRuleText> = Vec::new();
        for name in databases
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| d["name"].as_str())
        {
            let body = get(&format!("/api/v1/databases/{name}/remap-suggestions"))?;
            rules.extend(
                remap_rules(&body["rules"])
                    .into_iter()
                    .map(|r| RemapRuleText::new(&r.from, &r.to)),
            );
        }
        Ok(rules)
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
/// an empty config; one that cannot be read is an error, so that Apply never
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
