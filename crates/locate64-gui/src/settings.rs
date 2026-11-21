//! Executes the commands of the settings model: config writes, Server calls
//! and token storage. HTTP sits behind [`Transport`], so this is testable
//! without a network or a keychain.

use crate::desktop::DesktopPlatform;
use crate::secrets::SecretStore;
use crate::server::{Method, Request, TokenStore, Transport, endpoint};
use locate64_core::TokenStorage;
use locate64_core::settings_window::{
    ConnectionFailure, ConnectionInfo, RevokeFailure, Secret, SettingsWindowCommand,
    SettingsWindowEvent, SignInFailure,
};
use locate64_core::{WriteMode as Mode, replace_user_file};
use serde_json::json;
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
        }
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
            // TODO(settings-window/08, first checkbox; needs server/16): the
            // OIDC browser flow with a loopback listener; until then the answer
            // says SSO is not available so the form is released.
            SettingsWindowCommand::SsoSignIn { .. } => {
                vec![SettingsWindowEvent::SignInFailed {
                    reason: SignInFailure::SsoUnavailable,
                }]
            }
            SettingsWindowCommand::CancelSsoSignIn { .. } => Vec::new(),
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
            // The window closes itself (settings_app.rs); the host has nothing to do.
            SettingsWindowCommand::CloseWindow => Vec::new(),
            // TODO(export-sync): Synced indexes do not exist yet, so there is nothing to delete.
            SettingsWindowCommand::DeleteSyncedIndexes { .. } => Vec::new(),
            // TODO(settings-window/16): run the Update and answer UpdateProgress / UpdateFinished.
            SettingsWindowCommand::StartUpdate { .. } => Vec::new(),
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
                (Some(token_id), Some(token)) => {
                    *self.minted.lock().unwrap() = Some(Minted {
                        url: url.clone(),
                        token_id,
                        token: Secret::new(token),
                    });
                    SettingsWindowEvent::SignInSucceeded {
                        url,
                        username: signed_in_as,
                        token_id,
                        token: Secret::new(token),
                    }
                }
                _ => failed(SignInFailure::ServerError),
            },
            Ok(_) => failed(SignInFailure::ServerError),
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
            }),
            (401, _) => Err(ConnectionFailure::Unauthorized),
            // the model has no "Server error" failure: anything else the
            // Server cannot serve counts as not reachable
            _ => Err(ConnectionFailure::Unreachable),
        }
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
