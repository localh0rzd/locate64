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

/// The hash under which a session or API token secret is stored.
pub fn hash_secret(secret: &str) -> String {
    use sha2::{Digest, Sha256};
    crate::auth::to_hex(&Sha256::digest(secret.as_bytes()))
}

/// An API token as listed: never its value.
pub struct TokenInfo {
    pub id: i64,
    pub name: String,
    pub created: u64,
}

/// The latest schema version (`PRAGMA user_version`).
const SCHEMA_VERSION: i64 = 3;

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
        // NOTE: nothing referenced `users` yet at this version (and no
        // table of a later version exists when this step runs), so a plain
        // rebuild is safe. A later rebuild of `users` (sessions and
        // api_tokens reference it, with foreign keys ON) must follow
        // SQLite's 12-step recipe: `PRAGMA foreign_keys = OFF` outside the
        // transaction, and `PRAGMA foreign_key_check` before commit.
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
    if version < 3 {
        // Sessions and API tokens, kept only as SHA-256 hashes of their
        // (high-entropy, random) secrets. They follow their User: deleting
        // one revokes them, renaming one carries them over.
        tx.execute_batch(
            "CREATE TABLE sessions (
                 hash TEXT PRIMARY KEY,
                 username TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE,
                 expires INTEGER NOT NULL
             );
             CREATE TABLE api_tokens (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 username TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE,
                 name TEXT NOT NULL,
                 hash TEXT NOT NULL UNIQUE,
                 created INTEGER NOT NULL
             );
             PRAGMA user_version = 3;",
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
        // per connection, and a no-op inside a transaction, so before migrating
        conn.pragma_update(None, "foreign_keys", true)?;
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

    pub fn create_session(
        &self,
        user: &str,
        secret_hash: &str,
        expires: u64,
    ) -> Result<(), StoreError> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO sessions (hash, username, expires) VALUES (?1, ?2, ?3)",
            params![secret_hash, user, expires as i64],
        )?;
        Ok(())
    }

    /// The user of a live (unexpired) session.
    pub fn session_user(&self, secret_hash: &str, now: u64) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT username FROM sessions WHERE hash = ?1 AND expires > ?2",
                params![secret_hash, now as i64],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn purge_expired_sessions(&self, now: u64) -> Result<(), StoreError> {
        self.conn.lock().unwrap().execute(
            "DELETE FROM sessions WHERE expires <= ?1",
            params![now as i64],
        )?;
        Ok(())
    }

    pub fn delete_session(&self, secret_hash: &str) -> Result<(), StoreError> {
        self.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM sessions WHERE hash = ?1", params![secret_hash])?;
        Ok(())
    }

    pub fn create_api_token(
        &self,
        user: &str,
        name: &str,
        secret_hash: &str,
        now: u64,
    ) -> Result<TokenInfo, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO api_tokens (username, name, hash, created) VALUES (?1, ?2, ?3, ?4)",
            params![user, name, secret_hash, now as i64],
        )?;
        Ok(TokenInfo {
            id: conn.last_insert_rowid(),
            name: name.to_string(),
            created: now,
        })
    }

    pub fn api_token_user(&self, secret_hash: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT username FROM api_tokens WHERE hash = ?1",
                params![secret_hash],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn list_api_tokens(&self, user: &str) -> Result<Vec<TokenInfo>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT id, name, created FROM api_tokens WHERE username = ?1 ORDER BY id")?;
        let tokens = stmt
            .query_map(params![user], |r| {
                Ok(TokenInfo {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    created: r.get::<_, i64>(2)? as u64,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tokens)
    }

    /// Revokes one of `user`'s tokens; `false` when they have no such token.
    pub fn delete_api_token(&self, user: &str, id: i64) -> Result<bool, StoreError> {
        let n = self.conn.lock().unwrap().execute(
            "DELETE FROM api_tokens WHERE id = ?1 AND username = ?2",
            params![id, user],
        )?;
        Ok(n == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_with_kid() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.sqlite3")).unwrap();
        store.insert_user_for_test("kid", false);
        store
            .create_session("kid", &hash_secret("s"), 1000)
            .unwrap();
        store
            .create_api_token("kid", "t", &hash_secret("t"), 0)
            .unwrap();
        (dir, store)
    }

    fn exec(store: &Store, sql: &str) {
        store.conn.lock().unwrap().execute(sql, []).unwrap();
    }

    #[test]
    fn deleting_a_user_revokes_their_sessions_and_tokens() {
        let (_dir, store) = store_with_kid();
        assert!(store.session_user(&hash_secret("s"), 0).unwrap().is_some());
        exec(&store, "DELETE FROM users WHERE name = 'kid'");
        assert_eq!(store.session_user(&hash_secret("s"), 0).unwrap(), None);
        assert_eq!(store.api_token_user(&hash_secret("t")).unwrap(), None);
    }

    #[test]
    fn renaming_a_user_carries_their_sessions_and_tokens_over() {
        let (_dir, store) = store_with_kid();
        exec(&store, "UPDATE users SET name = 'child' WHERE name = 'kid'");
        assert_eq!(
            store.session_user(&hash_secret("s"), 0).unwrap().as_deref(),
            Some("child")
        );
        assert_eq!(
            store.api_token_user(&hash_secret("t")).unwrap().as_deref(),
            Some("child")
        );
    }
}
