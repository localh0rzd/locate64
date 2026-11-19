//! The state store: SQLite under the data directory.
use crate::{Seed, StartError};
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::Mutex;

pub struct Store {
    conn: Mutex<Connection>,
    /// Verified against when a user does not exist, so that unknown and
    /// known users cost the same time.
    dummy_hash: String,
}

/// A failure of the store itself (as opposed to "not found").
#[derive(Debug)]
pub struct StoreError(pub String);

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError(e.to_string())
    }
}

pub const ADMIN: &str = "admin";

pub fn hash_password(password: &str) -> Result<String, String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS users (
                 name TEXT PRIMARY KEY,
                 password_hash TEXT NOT NULL,
                 is_admin INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS databases (name TEXT PRIMARY KEY);",
        )?;
        let dummy_hash = hash_password("dummy password for unknown users").map_err(StoreError)?;
        Ok(Store {
            conn: Mutex::new(conn),
            dummy_hash,
        })
    }

    /// Idempotent reconcile of the seed into the store.
    pub fn seed(&self, seed: &Seed) -> Result<(), StartError> {
        let store_err = |e: rusqlite::Error| StartError::Store(e.to_string());
        let hash = hash_password(&seed.admin_password).map_err(|problem| StartError::Seed {
            entity: "admin".into(),
            problem,
        })?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO users (name, password_hash, is_admin) VALUES (?1, ?2, 1)
             ON CONFLICT(name) DO UPDATE SET password_hash = excluded.password_hash",
            params![ADMIN, hash],
        )
        .map_err(store_err)?;
        for db in &seed.databases {
            conn.execute(
                "INSERT OR IGNORE INTO databases (name) VALUES (?1)",
                params![db.name],
            )
            .map_err(store_err)?;
        }
        Ok(())
    }

    /// The stored user name when `password` is right for `user`, else `None`.
    pub fn verify_password(
        &self,
        user: &str,
        password: &str,
    ) -> Result<Option<String>, StoreError> {
        let row: Option<(String, String)> = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT name, password_hash FROM users WHERE name = ?1",
                params![user],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (name, hash) = match &row {
            Some((n, h)) => (Some(n), h.as_str()),
            None => (None, self.dummy_hash.as_str()),
        };
        let ok = Argon2::default()
            .verify_password(password.as_bytes(), hash)
            .is_ok();
        Ok(name.filter(|_| ok).cloned())
    }

    pub fn database_names(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT name FROM databases ORDER BY rowid")?;
        let names = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(names)
    }
}
