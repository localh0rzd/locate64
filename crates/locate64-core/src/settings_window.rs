//! The settings model: all Settings-window behaviour, free of I/O and UI.
//!
//! Same shape as the search-window model: the host feeds it
//! [`SettingsWindowEvent`]s, reads the [`ViewState`] and drains [`SettingsWindowCommand`]s.
//! Edits go to a format-preserving TOML document so that comments, key order
//! and unknown keys survive; validation is the core [`Config`] module's.

pub use crate::message::{Message, MessageArg};
use crate::server_token::normalise_server_url;
use crate::{Config, ConfigError, ServerDef, TokenStorage};
use std::path::PathBuf;
use toml_edit::{DocumentMut, Item};

/// The API token name used when the host gives no device name.
pub const DEFAULT_TOKEN_NAME: &str = "locate64";

/// Platform inputs. Later issues add native/web, Admin, etc.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Platform {
    /// Whether the host has an OS keychain to store API tokens in.
    pub keychain: bool,
    /// A name for this device, shown in the Server's token list.
    pub device_name: Option<String>,
    /// Where the config file is, for "open config file"; `None` where there
    /// is no file (web).
    pub config_path: Option<PathBuf>,
}

/// A password or API token: `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Wraps a secret value.
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    /// The secret itself; only for the host's I/O.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

/// Why a sign-in failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInFailure {
    /// The Server rejected the user name or password.
    InvalidCredentials,
    /// Too many attempts; try again after this many seconds.
    TooManyAttempts {
        /// Seconds until the next attempt is allowed.
        retry_after: u64,
    },
    /// The Server could not be reached.
    Unreachable,
    /// The Server answered with an error or something unexpected.
    ServerError,
}

/// Why revoking an API token failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RevokeFailure {
    /// The Server could not be reached.
    Unreachable,
    /// The Server answered with an error.
    ServerError,
}

/// Why a connection test failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionFailure {
    /// The Server could not be reached.
    Unreachable,
    /// The Server answered but rejected the stored token.
    Unauthorized,
}

/// What a successful connection test found out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionInfo {
    /// The Server's version; `None` for Servers without `/api/v1/version`.
    pub version: Option<String>,
    /// The User the stored token belongs to.
    pub username: String,
}

/// The state of a Server's connection test.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ConnectionStatus {
    /// Not tested yet.
    #[default]
    Untested,
    /// A test is running.
    Testing,
    /// The Server answered.
    Reachable(ConnectionInfo),
    /// The test failed.
    Failed(ConnectionFailure),
}

/// Opaque identity of a Database row, stable across edits and Applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DatabaseRowId(u32);

/// A field the user can edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldId {
    /// The name of a Database row.
    DatabaseName(DatabaseRowId),
}

/// Something that happened, reported by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsWindowEvent {
    /// A field was edited to a new value.
    FieldEdited {
        /// The field.
        field: FieldId,
        /// Its new value.
        value: String,
    },
    /// Apply the edits.
    Apply,
    /// Discard the edits since the last Apply.
    Cancel,
    /// The user submitted the add-Server form.
    SignInSubmitted {
        /// The Server's base URL, as typed.
        url: String,
        /// The User name.
        username: String,
        /// The password; only ever forwarded in [`SettingsWindowCommand::SignIn`].
        password: Secret,
    },
    /// The host exchanged the password for an API token.
    SignInSucceeded {
        /// The Server's base URL, as in the `SignIn` command.
        url: String,
        /// The signed-in User.
        username: String,
        /// The API token's id, for revoking it later.
        token_id: i64,
        /// The API token's value.
        token: Secret,
    },
    /// The sign-in did not succeed.
    SignInFailed {
        /// Why.
        reason: SignInFailure,
    },
    /// The user asked to test a Server's connection.
    TestConnectionRequested {
        /// The Server's base URL.
        url: String,
    },
    /// The host's connection test finished.
    ConnectionTested {
        /// The Server's base URL.
        url: String,
        /// What it found.
        result: Result<ConnectionInfo, ConnectionFailure>,
    },
    /// The user asked to remove a Server (asks for confirmation).
    RemoveServerRequested {
        /// The Server's base URL.
        url: String,
    },
    /// The user confirmed the pending removal.
    RemoveServerConfirmed {
        /// Whether to also delete the Server's Synced indexes.
        delete_synced_indexes: bool,
    },
    /// The user backed out of the removal confirmation, or abandoned a
    /// sign-out / removal whose revoke failed.
    RemoveServerCancelled,
    /// The user asked to sign out of a Server (keeps the entry and Synced indexes).
    SignOutRequested {
        /// The Server's base URL.
        url: String,
    },
    /// The host's answer to `RevokeToken`. The host answers every
    /// `RevokeToken`; answers matching no revoke the model waits for are
    /// ignored. A token the Server no longer knows (404) counts as `Ok`.
    TokenRevoked {
        /// The Server's base URL.
        url: String,
        /// The id of the token that was revoked.
        token_id: i64,
        /// Whether the revoke worked.
        result: Result<(), RevokeFailure>,
    },
    /// After a failed revoke, sign out / remove anyway.
    ProceedWithoutRevoking,
    /// The host could not write the config file. A failed Apply is taken back;
    /// after a failed Server change the model keeps its state and Apply
    /// retries the write.
    ConfigWriteFailed {
        /// The `id` of the `WriteConfig` command.
        id: u64,
    },
    /// The user asked to close the window.
    CloseRequested,
    /// The user confirmed closing with unapplied changes: they are discarded.
    CloseConfirmed,
    /// The user backed out of the close confirmation.
    CloseCancelled,
    /// The config file changed on disk (the host watches it); `text` is its
    /// new content. The host may also report the model's own writes.
    ConfigReloaded {
        /// The file's new content.
        text: String,
    },
    /// After an external change while dirty: discard the edits and take the
    /// file's content.
    ExternalChangeReload,
    /// After an external change while dirty: keep the edits; the next Apply
    /// writes them over the file's content.
    ExternalChangeOverwrite,
    /// The user asked to open the config file in their editor.
    OpenConfigFileRequested,
    /// The host wrote the config file.
    ConfigWritten {
        /// The `id` of the `WriteConfig` command.
        id: u64,
    },
    /// The host could not store the API token of the sign-in that just
    /// succeeded: the Server is left (or put) signed out.
    SecretStoreFailed {
        /// The Server's base URL.
        url: String,
    },
}

/// A side effect the host should perform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsWindowCommand {
    /// Write the config file (atomically) with this document.
    WriteConfig {
        /// Identifies the write in `ConfigWritten` / `ConfigWriteFailed`.
        id: u64,
        /// The whole TOML document.
        text: String,
    },
    /// Sign in (`POST /api/v1/session`, which sets a session cookie), then
    /// create an API token named `token_name` (`POST /api/v1/tokens`, which
    /// needs the cookie and an `X-Locate64-Csrf` header) and end the session
    /// (`DELETE /api/v1/session`, same headers). Answer with `SignInSucceeded`
    /// or `SignInFailed`.
    SignIn {
        /// The Server's base URL, normalised.
        url: String,
        /// The User name.
        username: String,
        /// The password: carried by this command and no other.
        password: Secret,
        /// The name for the new API token.
        token_name: String,
    },
    /// Store the API token (in the OS keychain or the `0600` token file).
    StoreSecret {
        /// The Server's base URL (the entry's key).
        url: String,
        /// The API token.
        secret: Secret,
        /// Where to put it.
        storage: TokenStorage,
    },
    /// Delete the stored API token.
    DeleteSecret {
        /// The Server's base URL.
        url: String,
        /// Where it is kept.
        storage: TokenStorage,
    },
    /// Test reachability and the User with the stored token: `GET
    /// /api/v1/version` (public; absent on older Servers, then the version is
    /// unknown) and `GET /api/v1/user`. Answer with `ConnectionTested`.
    TestConnection {
        /// The Server's base URL.
        url: String,
        /// Where the token is kept.
        storage: TokenStorage,
    },
    /// Revoke an API token (`DELETE /api/v1/tokens/{id}`), authenticating
    /// with the stored token. Do this before any `StoreSecret` or
    /// `DeleteSecret` that follows. Always answer with `TokenRevoked`; when
    /// the revoke was issued because of a repeated sign-in the model ignores
    /// the answer.
    RevokeToken {
        /// The Server's base URL.
        url: String,
        /// The id of the token to revoke.
        token_id: i64,
        /// Where the token used to authenticate is kept.
        storage: TokenStorage,
    },
    /// Close the Settings window.
    CloseWindow,
    /// Open the config file in the user's editor.
    OpenInEditor {
        /// The config file.
        path: PathBuf,
    },
    /// Delete every Synced index of this Server.
    DeleteSyncedIndexes {
        /// The Server's base URL.
        url: String,
    },
}

/// One Server of the Servers section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerView {
    /// The Server's base URL.
    pub url: String,
    /// The User signed in as (or last signed in as).
    pub username: String,
    /// Whether the Server has an API token.
    pub signed_in: bool,
    /// The last connection test.
    pub connection: ConnectionStatus,
    /// Whether "Test connection" can be used now.
    pub test_enabled: bool,
    /// Whether "Sign out" can be used now.
    pub sign_out_enabled: bool,
    /// Whether "Remove" can be used now.
    pub remove_enabled: bool,
}

/// One Database row of the Databases section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatabaseView {
    /// The row's identity, for edits.
    pub id: DatabaseRowId,
    /// The name as currently edited.
    pub name: String,
    /// What is wrong with this Database, if anything.
    pub error: Option<Message>,
}

/// Everything a UI renders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewState {
    /// Databases in config-file order.
    pub databases: Vec<DatabaseView>,
    /// Problems with the document as a whole.
    pub form_errors: Vec<Message>,
    /// Whether there are edits not yet applied.
    pub dirty: bool,
    /// Whether Apply would do something (dirty and valid).
    pub apply_enabled: bool,
    /// Servers in URL order.
    pub servers: Vec<ServerView>,
    /// A sign-in is waiting for the host.
    pub server_sign_in_pending: bool,
    /// Why the last sign-in failed.
    pub server_sign_in_error: Option<Message>,
    /// What is wrong with the URL of the last submit.
    pub server_url_error: Option<Message>,
    /// Shown on the add-Server form when there is no keychain, so tokens go
    /// to a file.
    pub token_storage_note: Option<Message>,
    /// The Server whose removal awaits confirmation.
    pub pending_server_removal: Option<String>,
    /// The Server being signed out of or removed, waiting for its revoke.
    pub server_leaving: Option<String>,
    /// Why that revoke failed; offer "proceed anyway".
    pub server_revoke_error: Option<Message>,
    /// Whether the add-Server form can be submitted now.
    pub sign_in_enabled: bool,
    /// Why the last config write failed.
    pub config_write_error: Option<Message>,
    /// Closing with unapplied changes awaits confirmation (discard / keep editing).
    pub pending_close_confirmation: bool,
    /// The config file changed on disk while there are unapplied changes:
    /// offer "reload" (discards the edits) and "overwrite" (keeps them).
    pub pending_external_change: bool,
    /// The last reload of the config file was not valid TOML and was not taken.
    pub external_config_error: Option<Message>,
    /// Whether "open config file" can be used (the host has a config path).
    pub open_config_enabled: bool,
}

struct DatabaseDraft {
    id: DatabaseRowId,
    /// Name in the last applied document.
    applied: String,
    /// Name as edited.
    name: String,
}

/// The settings model.
pub struct SettingsWindow {
    applied: DocumentMut,
    databases: Vec<DatabaseDraft>,
    commands: Vec<SettingsWindowCommand>,
    /// The Servers of `applied`, parsed from its `[servers]` table alone.
    server_defs: Vec<ServerDef>,
    keychain: bool,
    token_name: String,
    connections: Vec<(String, ConnectionStatus)>,
    /// The (normalised) URL of the sign-in the host is working on.
    sign_in_pending: Option<String>,
    sign_in_error: Option<Message>,
    url_error: Option<Message>,
    /// The Server whose removal awaits confirmation.
    pending_removal: Option<String>,
    leaving: Option<Leaving>,
    /// The last sign-in whose token the host is storing: the URL and whether
    /// the Server was already known.
    storing: Option<(String, bool)>,
    /// Config writes the host has not answered yet, oldest first.
    pending_writes: Vec<PendingWrite>,
    next_write_id: u64,
    write_error: Option<Message>,
    next_row_id: u32,
    config_path: Option<PathBuf>,
    pending_close: bool,
    /// The document the file changed to while there were unapplied edits.
    pending_external_doc: Option<DocumentMut>,
    external_error: Option<Message>,
}

/// A `WriteConfig` in flight. An Apply remembers the state before it, to go
/// back to if it fails; Server changes have side effects that already
/// happened, so they are never taken back.
struct PendingWrite {
    id: u64,
    /// The document written, to recognise its echo from the file watcher.
    text: String,
    before_apply: Option<Snapshot>,
}

struct Snapshot {
    applied: DocumentMut,
    names: Vec<(DatabaseRowId, String)>,
}

#[derive(Clone, Copy)]
enum LeaveKind {
    SignOut,
    Remove { delete_synced_indexes: bool },
}

/// A sign-out or removal in progress.
struct Leaving {
    url: String,
    kind: LeaveKind,
    /// The token being revoked.
    token_id: Option<i64>,
    revoke_failed: bool,
}

impl Leaving {
    fn matches(&self, url: &str, token_id: i64) -> bool {
        self.url == url && self.token_id == Some(token_id)
    }
}

impl SettingsWindow {
    /// A model over the config document `config_text`.
    pub fn new(config_text: &str, platform: Platform) -> Result<SettingsWindow, ConfigError> {
        let applied: DocumentMut = config_text
            .parse()
            .map_err(|e: toml_edit::TomlError| ConfigError::Syntax(e.to_string()))?;
        let databases: Vec<DatabaseDraft> = database_names(&applied)
            .into_iter()
            .zip(0u32..)
            .map(|(n, i)| DatabaseDraft {
                id: DatabaseRowId(i),
                applied: n.clone(),
                name: n,
            })
            .collect();
        Ok(SettingsWindow {
            next_row_id: databases.len() as u32,
            config_path: platform.config_path,
            pending_close: false,
            pending_external_doc: None,
            external_error: None,
            server_defs: parse_servers(&applied),
            applied,
            databases,
            commands: Vec::new(),
            keychain: platform.keychain,
            token_name: match platform.device_name.as_deref().map(str::trim) {
                Some(d) if !d.is_empty() => format!("{DEFAULT_TOKEN_NAME} ({d})"),
                _ => DEFAULT_TOKEN_NAME.to_string(),
            },
            connections: Vec::new(),
            sign_in_pending: None,
            sign_in_error: None,
            url_error: None,
            pending_removal: None,
            leaving: None,
            storing: None,
            pending_writes: Vec::new(),
            next_write_id: 1,
            write_error: None,
        })
    }

    /// Feeds one event to the model.
    pub fn send(&mut self, event: SettingsWindowEvent) {
        match event {
            SettingsWindowEvent::FieldEdited {
                field: FieldId::DatabaseName(row),
                value,
            } => {
                if let Some(d) = self.databases.iter_mut().find(|d| d.id == row) {
                    d.name = value;
                }
            }
            SettingsWindowEvent::Apply => {
                let doc = self.edited_document();
                let problems = self.validate(&doc);
                if !(self.dirty() || self.write_error.is_some()) || problems.any() {
                    return;
                }
                let before = self.snapshot();
                // applying is overwriting whatever changed on disk meanwhile
                self.pending_external_doc = None;
                self.push_write(doc.to_string(), Some(before));
                self.set_applied(doc);
                for d in &mut self.databases {
                    d.applied = d.name.clone();
                }
            }
            SettingsWindowEvent::Cancel => {
                self.discard_edits();
                if let Some(doc) = self.pending_external_doc.take() {
                    self.load(doc);
                }
            }
            SettingsWindowEvent::CloseRequested => {
                if self.dirty() {
                    self.pending_close = true;
                } else {
                    self.commands.push(SettingsWindowCommand::CloseWindow);
                }
            }
            SettingsWindowEvent::CloseConfirmed => {
                if std::mem::take(&mut self.pending_close) {
                    self.discard_edits();
                    self.pending_external_doc = None;
                    self.external_error = None;
                    self.commands.push(SettingsWindowCommand::CloseWindow);
                }
            }
            SettingsWindowEvent::CloseCancelled => self.pending_close = false,
            SettingsWindowEvent::ConfigReloaded { text } => self.config_reloaded(&text),
            SettingsWindowEvent::ExternalChangeReload => {
                if let Some(doc) = self.pending_external_doc.take() {
                    self.discard_edits();
                    self.load(doc);
                }
            }
            SettingsWindowEvent::ExternalChangeOverwrite => self.pending_external_doc = None,
            SettingsWindowEvent::OpenConfigFileRequested => {
                if let Some(path) = self.config_path.clone() {
                    self.commands
                        .push(SettingsWindowCommand::OpenInEditor { path });
                }
            }
            SettingsWindowEvent::SignInSubmitted {
                url,
                username,
                password,
            } => self.sign_in_submitted(&url, username, password),
            SettingsWindowEvent::SignInSucceeded {
                url,
                username,
                token_id,
                token,
            } => self.sign_in_succeeded(url, &username, token_id, token),
            SettingsWindowEvent::SignInFailed { reason } => {
                if self.sign_in_pending.take().is_some() {
                    self.sign_in_error = Some(sign_in_failure_message(reason));
                }
            }
            SettingsWindowEvent::TestConnectionRequested { url } => {
                let Some(server) = self.signed_in_server(&url) else {
                    return;
                };
                self.set_connection(&url, ConnectionStatus::Testing);
                self.commands.push(SettingsWindowCommand::TestConnection {
                    url,
                    storage: server.token_storage,
                });
            }
            SettingsWindowEvent::ConnectionTested { url, result } => {
                let testing = self
                    .connections
                    .iter()
                    .any(|(u, c)| *u == url && *c == ConnectionStatus::Testing);
                if !testing || self.signed_in_server(&url).is_none() {
                    return;
                }
                let status = match result {
                    Ok(info) => ConnectionStatus::Reachable(info),
                    Err(failure) => ConnectionStatus::Failed(failure),
                };
                self.set_connection(&url, status);
            }
            SettingsWindowEvent::RemoveServerRequested { url } => {
                if !self.busy() && self.server(&url).is_some() {
                    self.pending_removal = Some(url);
                }
            }
            SettingsWindowEvent::RemoveServerConfirmed {
                delete_synced_indexes,
            } => {
                if self.sign_in_pending.is_none()
                    && self.leaving.is_none()
                    && let Some(url) = self.pending_removal.take()
                {
                    self.start_leaving(
                        url,
                        LeaveKind::Remove {
                            delete_synced_indexes,
                        },
                    );
                }
            }
            SettingsWindowEvent::RemoveServerCancelled => {
                self.pending_removal = None;
                if self.leaving.as_ref().is_some_and(|l| l.revoke_failed) {
                    self.leaving = None;
                }
            }
            SettingsWindowEvent::SignOutRequested { url } => {
                if !self.busy() && self.server(&url).is_some() {
                    self.start_leaving(url, LeaveKind::SignOut);
                }
            }
            SettingsWindowEvent::TokenRevoked {
                url,
                token_id,
                result,
            } => match (&mut self.leaving, result) {
                (Some(l), Ok(())) if l.matches(&url, token_id) => self.finish_leaving(),
                (Some(l), Err(_)) if l.matches(&url, token_id) => l.revoke_failed = true,
                _ => {}
            },
            SettingsWindowEvent::ProceedWithoutRevoking => {
                if self.leaving.as_ref().is_some_and(|l| l.revoke_failed) {
                    self.finish_leaving();
                }
            }
            SettingsWindowEvent::ConfigWritten { id } => {
                let Some(i) = self.pending_writes.iter().position(|w| w.id == id) else {
                    return;
                };
                // the answers come in order: older ones are as good as answered
                self.pending_writes.drain(..=i);
                if self.pending_writes.is_empty() {
                    self.write_error = None;
                }
            }
            SettingsWindowEvent::ConfigWriteFailed { id } => self.config_write_failed(id),
            SettingsWindowEvent::SecretStoreFailed { url } => self.secret_store_failed(&url),
        }
    }

    fn discard_edits(&mut self) {
        for d in &mut self.databases {
            d.name = d.applied.clone();
        }
    }

    fn config_reloaded(&mut self, text: &str) {
        let doc: DocumentMut = match text.parse() {
            Ok(doc) => doc,
            Err(_) => {
                self.external_error =
                    Some(Message::plain("settings-error-external-config-invalid"));
                return;
            }
        };
        self.external_error = None;
        // our own write coming back (any of those in flight), or a touch that
        // changed nothing
        let echo =
            text == self.applied.to_string() || self.pending_writes.iter().any(|w| w.text == text);
        if echo {
            self.pending_external_doc = None;
        } else if self.dirty() {
            self.pending_external_doc = Some(doc);
        } else {
            self.pending_external_doc = None;
            self.load(doc);
        }
    }

    /// Takes `doc` as the applied document. Rows of Databases that keep their
    /// name keep their identity.
    fn load(&mut self, doc: DocumentMut) {
        let old: Vec<(String, DatabaseRowId)> = self
            .databases
            .iter()
            .map(|d| (d.applied.clone(), d.id))
            .collect();
        let mut databases = Vec::new();
        for name in database_names(&doc) {
            let id = match old.iter().find(|(n, _)| *n == name) {
                Some((_, id)) => *id,
                None => {
                    let id = DatabaseRowId(self.next_row_id);
                    self.next_row_id += 1;
                    id
                }
            };
            databases.push(DatabaseDraft {
                id,
                applied: name.clone(),
                name,
            });
        }
        self.databases = databases;
        self.set_applied(doc);
        // the file's content wins over writes still in flight, so a failure
        // of one must not restore an older snapshot; a write error stays
        // (it may be a Server change that still wants its retry)
        for w in &mut self.pending_writes {
            w.before_apply = None;
        }
        let urls: Vec<String> = self.server_defs.iter().map(|s| s.url.clone()).collect();
        self.connections.retain(|(u, _)| urls.contains(u));
    }

    fn sign_in_submitted(&mut self, url: &str, username: String, password: Secret) {
        if self.busy() {
            return;
        }
        self.sign_in_error = None;
        self.storing = None;
        let Some(url) = normalise_server_url(url) else {
            self.url_error = Some(Message::plain("settings-servers-error-invalid-url"));
            return;
        };
        self.url_error = None;
        self.sign_in_pending = Some(url.clone());
        self.commands.push(SettingsWindowCommand::SignIn {
            url,
            username,
            password,
            token_name: self.token_name.clone(),
        });
    }

    fn sign_in_succeeded(&mut self, url: String, username: &str, token_id: i64, token: Secret) {
        if self.sign_in_pending.as_deref() != Some(url.as_str()) {
            return;
        }
        self.sign_in_pending = None;
        self.storing = Some((url.clone(), self.server(&url).is_some()));
        // the old token goes first: the host authenticates the revoke with
        // the secret that StoreSecret is about to replace
        if let Some(old) = self.server(&url)
            && let Some(old_id) = old.token_id
        {
            self.commands.push(SettingsWindowCommand::RevokeToken {
                url: url.clone(),
                token_id: old_id,
                storage: old.token_storage,
            });
        }
        let storage = if self.keychain {
            TokenStorage::Keychain
        } else {
            TokenStorage::File
        };
        self.commands.push(SettingsWindowCommand::StoreSecret {
            url: url.clone(),
            secret: token,
            storage,
        });
        if let Some(old) = self.server(&url)
            && old.token_storage != storage
        {
            self.commands.push(SettingsWindowCommand::DeleteSecret {
                url: url.clone(),
                storage: old.token_storage,
            });
        }
        set_server(&mut self.applied, &url, username, Some(token_id), storage);
        self.connections.retain(|(u, _)| *u != url);
        self.write_applied();
    }

    fn secret_store_failed(&mut self, url: &str) {
        let Some((stored_url, existed)) = self.storing.take() else {
            return;
        };
        if stored_url != url || self.server(url).is_none() {
            return;
        }
        if existed {
            clear_token(&mut self.applied, url);
        } else {
            remove_server(&mut self.applied, url);
        }
        self.connections.retain(|(u, _)| u != url);
        self.sign_in_error = Some(Message::plain("settings-servers-error-store-secret"));
        self.write_applied();
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            applied: self.applied.clone(),
            names: self
                .databases
                .iter()
                .map(|d| (d.id, d.applied.clone()))
                .collect(),
        }
    }

    fn set_applied(&mut self, doc: DocumentMut) {
        self.applied = doc;
        self.server_defs = parse_servers(&self.applied);
    }

    fn push_write(&mut self, text: String, before_apply: Option<Snapshot>) {
        let id = self.next_write_id;
        self.next_write_id += 1;
        self.pending_writes.push(PendingWrite {
            id,
            text: text.clone(),
            before_apply,
        });
        self.commands
            .push(SettingsWindowCommand::WriteConfig { id, text });
    }

    fn config_write_failed(&mut self, id: u64) {
        let Some(i) = self.pending_writes.iter().position(|w| w.id == id) else {
            return;
        };
        let failed = self.pending_writes.remove(i);
        // a later write carries this one's state too: it decides
        if i < self.pending_writes.len() {
            return;
        }
        if let Some(before) = failed.before_apply {
            self.set_applied(before.applied);
            for d in &mut self.databases {
                if let Some((_, name)) = before.names.iter().find(|(id, _)| *id == d.id) {
                    d.applied = name.clone();
                }
            }
        }
        self.write_error = Some(Message::plain("settings-error-config-write-failed"));
    }

    fn start_leaving(&mut self, url: String, kind: LeaveKind) {
        self.storing = None;
        let Some(server) = self.server(&url) else {
            return;
        };
        let token_id = server.token_id;
        let storage = server.token_storage;
        self.leaving = Some(Leaving {
            url: url.clone(),
            kind,
            token_id,
            revoke_failed: false,
        });
        match token_id {
            Some(token_id) => self.commands.push(SettingsWindowCommand::RevokeToken {
                url,
                token_id,
                storage,
            }),
            None => self.finish_leaving(),
        }
    }

    /// The revoke is done (or skipped): clean up and write the config.
    fn finish_leaving(&mut self) {
        let Some(leaving) = self.leaving.take() else {
            return;
        };
        let url = leaving.url;
        let Some(storage) = self.server(&url).map(|s| s.token_storage) else {
            return;
        };
        self.commands.push(SettingsWindowCommand::DeleteSecret {
            url: url.clone(),
            storage,
        });
        match leaving.kind {
            LeaveKind::Remove {
                delete_synced_indexes,
            } => {
                if delete_synced_indexes {
                    self.commands
                        .push(SettingsWindowCommand::DeleteSyncedIndexes { url: url.clone() });
                }
                remove_server(&mut self.applied, &url);
            }
            LeaveKind::SignOut => clear_token(&mut self.applied, &url),
        }
        self.connections.retain(|(u, _)| *u != url);
        self.write_applied();
    }

    /// The Servers of the last applied document.
    fn servers(&self) -> Vec<ServerDef> {
        self.server_defs.clone()
    }

    fn server(&self, url: &str) -> Option<ServerDef> {
        self.server_defs.iter().find(|s| s.url == url).cloned()
    }

    /// Whether a Server operation is under way: sign-in, removal
    /// confirmation, or sign-out / removal.
    fn busy(&self) -> bool {
        self.sign_in_pending.is_some() || self.pending_removal.is_some() || self.leaving.is_some()
    }

    fn signed_in_server(&self, url: &str) -> Option<ServerDef> {
        self.server(url).filter(|s| s.token_id.is_some())
    }

    fn set_connection(&mut self, url: &str, status: ConnectionStatus) {
        match self.connections.iter_mut().find(|(u, _)| u == url) {
            Some((_, s)) => *s = status,
            None => self.connections.push((url.to_string(), status)),
        }
    }

    /// Writes the last applied document (without unapplied edits).
    fn write_applied(&mut self) {
        self.set_applied(self.applied.clone());
        self.push_write(self.applied.to_string(), None);
    }

    /// Takes the side effects queued since the last call.
    pub fn drain_commands(&mut self) -> Vec<SettingsWindowCommand> {
        std::mem::take(&mut self.commands)
    }

    /// The current view state.
    pub fn view(&self) -> ViewState {
        let problems = self.validate(&self.edited_document());
        let apply_enabled = (self.dirty() || self.write_error.is_some()) && !problems.any();
        ViewState {
            databases: self
                .databases
                .iter()
                .zip(problems.per_database)
                .map(|(d, error)| DatabaseView {
                    id: d.id,
                    name: d.name.clone(),
                    error,
                })
                .collect(),
            form_errors: problems.form,
            dirty: self.dirty(),
            apply_enabled,
            servers: self
                .servers()
                .into_iter()
                .map(|s| ServerView {
                    signed_in: s.token_id.is_some(),
                    test_enabled: s.token_id.is_some() && self.leaving.is_none(),
                    sign_out_enabled: s.token_id.is_some() && !self.busy(),
                    remove_enabled: !self.busy(),
                    connection: self
                        .connections
                        .iter()
                        .find(|(u, _)| *u == s.url)
                        .map(|(_, c)| c.clone())
                        .unwrap_or_default(),
                    url: s.url,
                    username: s.username,
                })
                .collect(),
            server_sign_in_pending: self.sign_in_pending.is_some(),
            server_sign_in_error: self.sign_in_error.clone(),
            server_url_error: self.url_error.clone(),
            token_storage_note: (!self.keychain)
                .then_some(Message::plain("settings-servers-token-in-file")),
            pending_server_removal: self.pending_removal.clone(),
            server_leaving: self.leaving.as_ref().map(|l| l.url.clone()),
            server_revoke_error: self
                .leaving
                .as_ref()
                .filter(|l| l.revoke_failed)
                .map(|_| Message::plain("settings-servers-error-revoke-failed")),
            sign_in_enabled: !self.busy(),
            config_write_error: self.write_error.clone(),
            pending_close_confirmation: self.pending_close,
            pending_external_change: self.pending_external_doc.is_some(),
            external_config_error: self.external_error.clone(),
            open_config_enabled: self.config_path.is_some(),
        }
    }

    fn dirty(&self) -> bool {
        self.databases.iter().any(|d| d.name != d.applied)
    }

    /// The applied document with the edits made. Rows whose edited name is
    /// shared with another row are left out: they cannot coexist in a TOML
    /// table, and [`Self::validate`] reports them separately.
    fn edited_document(&self) -> DocumentMut {
        let mut doc = self.applied.clone();
        let kept: Vec<&DatabaseDraft> = self
            .databases
            .iter()
            .filter(|d| !self.is_duplicate(d))
            .collect();
        rename_databases(&mut doc, &self.databases, &kept);
        doc
    }

    fn is_duplicate(&self, d: &DatabaseDraft) -> bool {
        self.databases
            .iter()
            .any(|o| o.id != d.id && o.name == d.name)
    }

    /// What is wrong with `doc` (from [`Self::edited_document`]).
    fn validate(&self, doc: &DocumentMut) -> Problems {
        let mut problems = Problems {
            per_database: vec![None; self.databases.len()],
            form: Vec::new(),
        };
        for (i, d) in self.databases.iter().enumerate() {
            if self.is_duplicate(d) {
                problems.per_database[i] = Some(Message {
                    id: "settings-error-duplicate-database-name",
                    args: vec![("name", MessageArg::Text(d.name.clone()))],
                });
            }
        }
        match Config::parse(&doc.to_string()) {
            Ok(_) => {}
            Err(ConfigError::Invalid {
                database, problem, ..
            }) => {
                if let Some(i) = self.databases.iter().position(|d| d.name == database) {
                    problems.per_database[i] = Some(config_problem(problem));
                }
            }
            Err(ConfigError::Syntax(msg)) => problems.form.push(config_problem(msg)),
        }
        problems
    }
}

struct Problems {
    per_database: Vec<Option<Message>>,
    form: Vec<Message>,
}

impl Problems {
    fn any(&self) -> bool {
        !self.form.is_empty() || self.per_database.iter().any(Option::is_some)
    }
}

/// A problem the core Config module reported, carried verbatim.
fn config_problem(problem: String) -> Message {
    Message {
        id: "settings-error-config-invalid",
        args: vec![("problem", MessageArg::Text(problem))],
    }
}

fn database_names(doc: &DocumentMut) -> Vec<String> {
    doc.get("databases")
        .and_then(Item::as_table_like)
        .map(|t| t.iter().map(|(k, _)| k.to_string()).collect())
        .unwrap_or_default()
}

/// Renames the Databases in one pass (so swaps work). Entries keep their
/// position and decoration; `kept` are the rows that stay in the table.
fn rename_databases(doc: &mut DocumentMut, all: &[DatabaseDraft], kept: &[&DatabaseDraft]) {
    let Some(table) = doc.get_mut("databases").and_then(Item::as_table_like_mut) else {
        return;
    };
    let mut entries = Vec::new();
    for d in all {
        if let Some(item) = table.remove(&d.applied)
            && kept.iter().any(|k| k.id == d.id)
        {
            entries.push((d.name.clone(), item));
        }
    }
    for (name, item) in entries {
        table.insert(&name, item);
    }
}

/// Adds or updates a Server entry in place.
fn set_server(
    doc: &mut DocumentMut,
    url: &str,
    username: &str,
    token_id: Option<i64>,
    storage: TokenStorage,
) {
    let root = doc.as_table_mut();
    if root.get("servers").is_none() {
        let mut t = toml_edit::Table::new();
        t.set_implicit(true);
        root.insert("servers", Item::Table(t));
    }
    let Some(servers) = root.get_mut("servers").and_then(Item::as_table_like_mut) else {
        return;
    };
    if servers.get(url).is_none() {
        servers.insert(url, Item::Table(toml_edit::Table::new()));
    }
    let Some(entry) = servers.get_mut(url).and_then(Item::as_table_like_mut) else {
        return;
    };
    entry.insert("username", toml_edit::value(username));
    match token_id {
        Some(id) => {
            entry.insert("token_id", toml_edit::value(id));
        }
        None => {
            entry.remove("token_id");
        }
    }
    entry.insert("token_storage", toml_edit::value(storage.as_str()));
}

/// Marks a Server signed out: the entry stays, its token id goes.
fn clear_token(doc: &mut DocumentMut, url: &str) {
    if let Some(entry) = doc
        .get_mut("servers")
        .and_then(Item::as_table_like_mut)
        .and_then(|t| t.get_mut(url))
        .and_then(Item::as_table_like_mut)
    {
        entry.remove("token_id");
    }
}

fn remove_server(doc: &mut DocumentMut, url: &str) {
    let Some(servers) = doc.get_mut("servers").and_then(Item::as_table_like_mut) else {
        return;
    };
    servers.remove(url);
    if servers.is_empty() {
        doc.remove("servers");
    }
}

/// The Servers in `doc`'s `[servers]` table; none when that table is bad.
fn parse_servers(doc: &DocumentMut) -> Vec<ServerDef> {
    Config::parse_servers(&doc.to_string()).unwrap_or_default()
}

fn sign_in_failure_message(reason: SignInFailure) -> Message {
    match reason {
        SignInFailure::InvalidCredentials => {
            Message::plain("settings-servers-error-invalid-credentials")
        }
        SignInFailure::TooManyAttempts { retry_after } => Message {
            id: "settings-servers-error-too-many-attempts",
            args: vec![("retry_after", MessageArg::Number(retry_after))],
        },
        SignInFailure::Unreachable => Message::plain("settings-servers-error-unreachable"),
        SignInFailure::ServerError => Message::plain("settings-servers-error-server"),
    }
}
