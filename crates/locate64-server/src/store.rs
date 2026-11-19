//! The state store: SQLite under the data directory.
use crate::{Seed, StartError};
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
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

/// The latest schema version (`PRAGMA user_version`).
const SCHEMA_VERSION: i64 = 2;

/// Brings the database up to [`SCHEMA_VERSION`] in one immediate
/// transaction (so two starts cannot migrate at once); the version is read
/// again inside it, and each step bumps it.
fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(StoreError(format!(
            "the state store has schema version {version}, newer than this Server understands ({SCHEMA_VERSION})"
        )));
    }
    if version < 1 {
        // server/01 schema
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS users (
                 name TEXT PRIMARY KEY,
                 password_hash TEXT NOT NULL,
                 is_admin INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS databases (name TEXT PRIMARY KEY);
             PRAGMA user_version = 1;",
        )?;
    }
    if version < 2 {
        // Nullable password (the Admin exists before it has one), and the
        // Database definitions.
        // NOTE: nothing references `users` yet, so a plain rebuild is safe.
        // Once tables do (server/03), a rebuild must follow SQLite's 12-step
        // recipe: `PRAGMA foreign_keys = OFF` outside the transaction, and
        // `PRAGMA foreign_key_check` before commit.
        tx.execute_batch(
            "CREATE TABLE users_new (
                 name TEXT PRIMARY KEY,
                 password_hash TEXT,
                 is_admin INTEGER NOT NULL
             );
             INSERT INTO users_new (name, password_hash, is_admin)
                 SELECT name, password_hash, is_admin FROM users;
             DROP TABLE users;
             ALTER TABLE users_new RENAME TO users;
             ALTER TABLE databases ADD COLUMN transform TEXT;
             ALTER TABLE databases ADD COLUMN one_filesystem INTEGER NOT NULL DEFAULT 1;
             ALTER TABLE databases ADD COLUMN roots TEXT NOT NULL DEFAULT '[]';
             PRAGMA user_version = 2;",
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// A Root as persisted (JSON in `databases.roots`). Separate from the
/// public seed type so that the stored format changes only on purpose.
#[derive(Serialize, Deserialize)]
pub struct StoredRoot {
    pub scan_path: PathBuf,
    pub published_path: String,
    pub exclude: Vec<String>,
}

/// A Database definition as persisted.
pub struct StoredDatabase {
    pub name: String,
    pub transform: Option<String>,
    pub one_filesystem: bool,
    pub roots: Vec<StoredRoot>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        let mut conn = Connection::open(path)?;
        migrate(&mut conn)?;
        let dummy_hash = hash_password("dummy password for unknown users").map_err(StoreError)?;
        Ok(Store {
            conn: Mutex::new(conn),
            dummy_hash,
        })
    }

    /// Idempotent reconcile of the seed into the store: what the seed
    /// defines is made to match, what it leaves out is left alone.
    ///
    /// Note for the Admin password: while a seeded or environment password
    /// is configured, it is re-applied on every start, so a later password
    /// change through the API is reverted by the next restart. Remove the
    /// seeded password to let the stored one stand.
    pub fn seed(&self, seed: &Seed) -> Result<(), StartError> {
        let store_err = |e: rusqlite::Error| StartError::Store(e.to_string());
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO users (name, password_hash, is_admin) VALUES (?1, NULL, 1)",
            params![ADMIN],
        )
        .map_err(store_err)?;
        if let Some(password) = &seed.admin_password {
            let current: Option<String> = conn
                .query_row(
                    "SELECT password_hash FROM users WHERE name = ?1",
                    params![ADMIN],
                    |r| r.get(0),
                )
                .map_err(store_err)?;
            let unchanged = current.as_deref().is_some_and(|h| {
                Argon2::default()
                    .verify_password(password.as_bytes(), h)
                    .is_ok()
            });
            if !unchanged {
                let hash = hash_password(password).map_err(|problem| StartError::Seed {
                    entity: "admin".into(),
                    problem,
                })?;
                conn.execute(
                    "UPDATE users SET password_hash = ?2 WHERE name = ?1",
                    params![ADMIN, hash],
                )
                .map_err(store_err)?;
            }
        }
        for db in &seed.databases {
            let stored: Vec<StoredRoot> = db
                .roots
                .iter()
                .map(|r| StoredRoot {
                    scan_path: r.scan_path.clone(),
                    published_path: r.published_path.clone(),
                    exclude: r.exclude.clone(),
                })
                .collect();
            let roots =
                serde_json::to_string(&stored).map_err(|e| StartError::Store(e.to_string()))?;
            conn.execute(
                "INSERT INTO databases (name, transform, one_filesystem, roots) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(name) DO UPDATE SET transform = excluded.transform,
                     one_filesystem = excluded.one_filesystem, roots = excluded.roots",
                params![db.name, db.transform, db.one_filesystem, roots],
            )
            .map_err(store_err)?;
        }
        Ok(())
    }

    pub fn admin_has_password(&self) -> Result<bool, StoreError> {
        let has: bool = self.conn.lock().unwrap().query_row(
            "SELECT password_hash IS NOT NULL FROM users WHERE name = ?1",
            params![ADMIN],
            |r| r.get(0),
        )?;
        Ok(has)
    }

    /// Sets the Admin's password only while it has none; `false` when it
    /// already had one.
    pub fn set_admin_password_if_unset(&self, hash: &str) -> Result<bool, StoreError> {
        let changed = self.conn.lock().unwrap().execute(
            "UPDATE users SET password_hash = ?2 WHERE name = ?1 AND password_hash IS NULL",
            params![ADMIN, hash],
        )?;
        Ok(changed == 1)
    }

    /// Every Database's definition, in registration order.
    pub fn database_definitions(&self) -> Result<Vec<StoredDatabase>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT name, transform, one_filesystem, roots FROM databases ORDER BY rowid",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(name, transform, one_filesystem, roots)| {
                let roots = serde_json::from_str(&roots).map_err(|e| {
                    StoreError(format!("corrupt roots stored for database `{name}`: {e}"))
                })?;
                Ok(StoredDatabase {
                    name,
                    transform,
                    one_filesystem,
                    roots,
                })
            })
            .collect()
    }

    pub fn is_admin(&self, user: &str) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT is_admin FROM users WHERE name = ?1",
                params![user],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    #[cfg(test)]
    pub fn insert_user_for_test(&self, name: &str, is_admin: bool) {
        self.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO users (name, password_hash, is_admin) VALUES (?1, NULL, ?2)",
                params![name, is_admin],
            )
            .unwrap();
    }

    /// The stored user name when `password` is right for `user`, else `None`.
    pub fn verify_password(
        &self,
        user: &str,
        password: &str,
    ) -> Result<Option<String>, StoreError> {
        let row: Option<(String, Option<String>)> = self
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
            Some((n, Some(h))) => (Some(n), h.as_str()),
            // no such user, or one without a password: nothing can match
            Some((_, None)) | None => (None, self.dummy_hash.as_str()),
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
