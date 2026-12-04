//! Where API tokens are kept: the OS keychain, or a `0600` file in the config
//! directory (`token_file_path`).

use crate::server::TokenStore;
use locate64_core::{TokenStorage, token_file_path};
use locate64_core::{WriteMode as Mode, replace_user_file};
use std::path::PathBuf;

/// An OS keychain holding one API token per Server URL.
pub trait Keychain: Send + Sync {
    /// The token stored for `url`; `Ok(None)` when there is none.
    fn get(&self, url: &str) -> Result<Option<String>, String>;
    /// Stores (or replaces) the token for `url`.
    fn set(&self, url: &str, secret: &str) -> Result<(), String>;
    /// Deletes the token for `url`; deleting a missing one is fine.
    fn delete(&self, url: &str) -> Result<(), String>;
}

/// Reads, writes and deletes API tokens in either place.
pub struct SecretStore {
    config_dir: PathBuf,
    keychain: Option<Box<dyn Keychain>>,
}

impl SecretStore {
    /// Token files live under `config_dir`; `keychain` is `None` where the
    /// platform has none.
    pub fn new(config_dir: PathBuf, keychain: Option<Box<dyn Keychain>>) -> SecretStore {
        SecretStore {
            config_dir,
            keychain,
        }
    }

    /// Whether tokens can be kept in an OS keychain.
    pub fn has_keychain(&self) -> bool {
        self.keychain.is_some()
    }

    /// Stores `secret` for the Server at `url`.
    pub fn write(&self, url: &str, secret: &str, storage: TokenStorage) -> Result<(), String> {
        match storage {
            TokenStorage::Keychain => self.keychain()?.set(url, secret),
            TokenStorage::File => {
                let path = token_file_path(&self.config_dir, url);
                replace_user_file(&path, secret.as_bytes(), Mode::Private)
                    .map_err(|e| e.to_string())
            }
        }
    }

    /// Deletes the stored token; one that is not there is fine.
    pub fn delete(&self, url: &str, storage: TokenStorage) -> Result<(), String> {
        match storage {
            TokenStorage::Keychain => self.keychain()?.delete(url),
            TokenStorage::File => {
                match std::fs::remove_file(token_file_path(&self.config_dir, url)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                    _ => Ok(()),
                }
            }
        }
    }

    fn keychain(&self) -> Result<&dyn Keychain, String> {
        self.keychain
            .as_deref()
            .ok_or_else(|| "no OS keychain on this platform".to_string())
    }
}

impl TokenStore for SecretStore {
    fn token(&self, url: &str, storage: TokenStorage) -> Option<String> {
        match storage {
            TokenStorage::File => {
                let text = std::fs::read_to_string(token_file_path(&self.config_dir, url)).ok()?;
                let token = text.trim();
                (!token.is_empty()).then(|| token.to_string())
            }
            TokenStorage::Keychain => self
                .keychain
                .as_ref()?
                .get(url)
                .ok()
                .flatten()
                .filter(|t| !t.is_empty()),
        }
    }
}

/// The OS keychain of this machine, if this build has a backend for it and it
/// can be reached: Secret Service on Linux, Credential Manager on Windows
/// (macOS is out of scope).
pub fn system_keychain() -> Option<Box<dyn Keychain>> {
    #[cfg(target_os = "linux")]
    {
        let store = zbus_secret_service_keyring_store::Store::new().ok()?;
        keyring_core::set_default_store(store);
        Some(Box::new(SystemKeychain))
    }
    #[cfg(windows)]
    {
        Some(Box::new(crate::secrets_windows::WindowsKeychain))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
struct SystemKeychain;

#[cfg(target_os = "linux")]
impl SystemKeychain {
    fn entry(url: &str) -> Result<keyring_core::Entry, String> {
        keyring_core::Entry::new("locate64", url).map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "linux")]
impl Keychain for SystemKeychain {
    fn get(&self, url: &str) -> Result<Option<String>, String> {
        match Self::entry(url)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, url: &str, secret: &str) -> Result<(), String> {
        Self::entry(url)?
            .set_password(secret)
            .map_err(|e| e.to_string())
    }

    fn delete(&self, url: &str) -> Result<(), String> {
        match Self::entry(url)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}
