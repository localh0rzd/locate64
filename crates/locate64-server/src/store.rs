//! The state store: SQLite under the data directory.
use crate::access::{Effect, Permission, Rule, StoredRule, normalise_path};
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
    /// The migration removed a User that held the Guest's reserved id;
    /// reported once by [`Store::seed`], which has a log.
    replaced_guest_id_holder: bool,
}

/// A failure of the store itself (as opposed to "not found").
#[derive(Debug)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError(e.to_string())
    }
}

pub const ADMIN: &str = "admin";

/// The internal id of the Guest's reserved row in `users`. A User name may
/// not contain a NUL, so no User can take it.
pub const GUEST: &str = "\u{0}guest";

/// The `server_settings` key of the guest access switch (`true` or `false`).
const GUEST_ACCESS_KEY: &str = "guest_access";

/// The `server_settings` key of the Public URL; absent when it is not set.
const PUBLIC_URL_KEY: &str = "public_url";

/// A User name: 1 to 200 characters, no surrounding spaces.
pub fn valid_user_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= crate::auth::MAX_NAME_CHARS
        && !name.contains('\0')
}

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

/// A session as an Admin sees it: an id and the expiry, never the secret or
/// its hash. The id is stable and never reused.
pub struct SessionInfo {
    pub id: i64,
    pub expires: u64,
}

/// An account Saved search; `view_settings` is the JSON text as stored.
pub struct SavedSearch {
    pub id: i64,
    pub name: String,
    pub query: String,
    pub view_settings: String,
    pub created: u64,
    pub updated: u64,
}

fn saved_search_row(r: &rusqlite::Row) -> rusqlite::Result<SavedSearch> {
    Ok(SavedSearch {
        id: r.get(0)?,
        name: r.get(1)?,
        query: r.get(2)?,
        view_settings: r.get(3)?,
        created: from_sql(r.get(4)?),
        updated: from_sql(r.get(5)?),
    })
}

const SAVED_SEARCH_COLUMNS: &str = "id, name, query, view_settings, created, updated";

/// A User an external sign-in resolved to.
pub struct ExternalUser {
    pub name: String,
    /// The sign-in created the User just now.
    pub created: bool,
}

/// A User as listed.
pub struct UserInfo {
    pub name: String,
    pub is_admin: bool,
    pub disabled: bool,
}

/// What to change on a User; `None` leaves a field alone.
#[derive(Default)]
pub struct UserChange {
    pub new_name: Option<String>,
    pub disabled: Option<bool>,
    /// A new password; it ends the User's sessions, all but `keep_session`.
    pub password_hash: Option<String>,
    /// The hash of the session making the change, kept when an Admin
    /// changes their own password.
    pub keep_session: Option<String>,
}

pub enum UserChanged {
    Done,
    NotFound,
    NameTaken,
}

/// The latest schema version (`PRAGMA user_version`).
const SCHEMA_VERSION: i64 = 15;

/// Brings the database up to [`SCHEMA_VERSION`] in one immediate
/// transaction (so two starts cannot migrate at once); the version is read
/// again inside it, and each step bumps it.
fn migrate(conn: &mut Connection) -> Result<bool, StoreError> {
    let mut replaced_guest_id_holder = false;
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
    if version < 4 {
        // Disabled Users, and Access rules. A NULL path is a rule on the
        // whole Database. Rules follow their User like sessions do.
        tx.execute_batch(
            "ALTER TABLE users ADD COLUMN disabled INTEGER NOT NULL DEFAULT 0;
             CREATE TABLE access_rules (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 username TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE,
                 database TEXT NOT NULL,
                 path TEXT,
                 effect TEXT NOT NULL CHECK (effect IN ('allow', 'deny')),
                 permission TEXT NOT NULL CHECK (permission IN ('metadata', 'content'))
             );
             CREATE INDEX access_rules_by_user ON access_rules (username);
             PRAGMA user_version = 4;",
        )?;
    }
    if version < 5 {
        // Update schedule and suggested Remap rules (JSON) per Database.
        tx.execute_batch(
            "ALTER TABLE databases ADD COLUMN schedule TEXT;
             ALTER TABLE databases ADD COLUMN remap_suggestions TEXT NOT NULL DEFAULT '[]';
             PRAGMA user_version = 5;",
        )?;
    }
    if version < 6 {
        // Update history: one row per finished Update, newest last.
        // `succeeded = 0` with a NULL `failure` is a cancelled Update (a
        // failed one always has a message, possibly empty).
        tx.execute_batch(
            "CREATE TABLE updates (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 database TEXT NOT NULL,
                 started INTEGER NOT NULL,
                 finished INTEGER NOT NULL,
                 duration_ms INTEGER NOT NULL,
                 trigger TEXT NOT NULL,
                 schedule TEXT,
                 succeeded INTEGER NOT NULL,
                 entries INTEGER,
                 error_count INTEGER NOT NULL,
                 errors TEXT NOT NULL,
                 failure TEXT
             );
             CREATE INDEX updates_by_database ON updates (database, id);
             PRAGMA user_version = 6;",
        )?;
    }
    if version < 7 {
        // Account Saved searches; the view settings are an opaque JSON
        // object kept as text. They follow their User like sessions do.
        tx.execute_batch(
            "CREATE TABLE saved_searches (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 username TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE,
                 name TEXT NOT NULL,
                 query TEXT NOT NULL,
                 view_settings TEXT NOT NULL,
                 created INTEGER NOT NULL,
                 updated INTEGER NOT NULL
             );
             CREATE INDEX saved_searches_by_user ON saved_searches (username, id);
             PRAGMA user_version = 7;",
        )?;
    }
    if version < 8 {
        // Sessions get a stable id (never reused) so an Admin can end one
        // by id; nothing references `sessions`, so the rebuild is plain.
        // One-time sign-in links an Admin made for a User, kept only as
        // hashes. They follow their User like sessions do.
        tx.execute_batch(
            "CREATE TABLE sessions_new (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 hash TEXT NOT NULL UNIQUE,
                 username TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE,
                 expires INTEGER NOT NULL
             );
             INSERT INTO sessions_new (hash, username, expires)
                 SELECT hash, username, expires FROM sessions ORDER BY rowid;
             DROP TABLE sessions;
             ALTER TABLE sessions_new RENAME TO sessions;
             CREATE TABLE sign_in_links (
                 hash TEXT PRIMARY KEY,
                 username TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE,
                 expires INTEGER NOT NULL
             );
             PRAGMA user_version = 8;",
        )?;
    }
    if version < 9 {
        // Server-wide settings as key/value text; the Global exclusion list
        // is a JSON array under `global_exclude`.
        tx.execute_batch(
            "CREATE TABLE server_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             PRAGMA user_version = 9;",
        )?;
    }
    if version < 10 {
        // Directories the Exclusions skipped, per Update.
        tx.execute_batch(
            "ALTER TABLE updates ADD COLUMN excluded_dirs INTEGER NOT NULL DEFAULT 0;
             PRAGMA user_version = 10;",
        )?;
    }
    if version < 11 {
        // The Guest: a reserved row that cannot sign in (disabled, no
        // password), so that its Access rules are stored like a User's.
        // A User an older version let take the id is removed first, with
        // everything of theirs (sessions, tokens, Saved searches, sign-in
        // links and rules go with the row), so the Guest starts bare.
        replaced_guest_id_holder =
            tx.execute("DELETE FROM users WHERE name = ?1", params![GUEST])? > 0;
        tx.execute(
            "INSERT INTO users (name, password_hash, is_admin, disabled)
             VALUES (?1, NULL, 0, 1)",
            params![GUEST],
        )?;
        tx.execute_batch("PRAGMA user_version = 11;")?;
    }
    if version < 12 {
        // Web links (ADR-0016): the Admin's (NULL owner) and each User's own.
        // A User's follow the User like sessions do. Unique per owner and
        // prefix; the expression makes NULL owners collide too.
        tx.execute_batch(
            "CREATE TABLE web_links (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 prefix TEXT NOT NULL,
                 url TEXT NOT NULL,
                 owner TEXT REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE
             );
             CREATE UNIQUE INDEX web_links_unique ON web_links (COALESCE(owner, ''), prefix);
             PRAGMA user_version = 12;",
        )?;
    }
    if version < 13 {
        // The raw ID token of a browser OIDC sign-in, kept with its session
        // so the sign-out can send it to the provider as `id_token_hint`.
        // It goes with the session; NULL for every other kind of session.
        tx.execute_batch(
            "ALTER TABLE sessions ADD COLUMN id_token TEXT;
             PRAGMA user_version = 13;",
        )?;
    }
    if version < 14 {
        // The provider account behind an admin-group OIDC sign-in (the
        // session itself is the User `admin`), for the header. It goes with
        // the session; NULL for every other kind of session.
        tx.execute_batch(
            "ALTER TABLE sessions ADD COLUMN oidc_account TEXT;
             PRAGMA user_version = 14;",
        )?;
    }
    if version < 15 {
        // The Index version a succeeded Update produced, to tell which
        // record the stored Error list belongs to. SQLite's integers are
        // signed: the u64 is stored with the same bits.
        tx.execute_batch(
            "ALTER TABLE updates ADD COLUMN index_version INTEGER;
             PRAGMA user_version = 15;",
        )?;
    }
    tx.commit()?;
    Ok(replaced_guest_id_holder)
}

fn to_sql(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn from_sql(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

/// How many finished Updates of a Database are kept.
pub const HISTORY_LIMIT: i64 = 100;

/// What started an Update.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trigger {
    Manual,
    Schedule,
}

impl Trigger {
    pub fn name(self) -> &'static str {
        match self {
            Trigger::Manual => "manual",
            Trigger::Schedule => "schedule",
        }
    }

    fn parse(text: &str) -> Trigger {
        match text {
            "schedule" => Trigger::Schedule,
            "manual" => Trigger::Manual,
            // The history is informational, so a value this version does
            // not know (written by another version) is shown as manual
            // rather than making the history unreadable.
            _ => Trigger::Manual,
        }
    }
}

/// How an Update ended.
pub enum UpdateOutcome {
    Succeeded {
        /// Entries of the new Index.
        entries: u64,
        /// How many paths could not be read (the Update still succeeded).
        error_count: u64,
        /// Directories the Exclusions skipped (their contents are not counted).
        excluded_dirs: u64,
        /// The first of them: Scan path and message.
        errors: Vec<PathProblem>,
    },
    /// The previous Index stayed in place.
    Failed { why: String },
    /// An Admin stopped it; the previous Index stayed in place. Stored as an
    /// unsuccessful Update without a failure message.
    Cancelled,
}

/// What the history keeps of an outcome, field by field.
pub struct OutcomeFacts<'a> {
    pub entries: Option<u64>,
    pub error_count: u64,
    /// `None` when the Update did not finish scanning.
    pub excluded_dirs: Option<u64>,
    pub errors: &'a [PathProblem],
    pub failure: Option<&'a str>,
}

impl UpdateOutcome {
    pub fn facts(&self) -> OutcomeFacts<'_> {
        match self {
            UpdateOutcome::Succeeded {
                entries,
                error_count,
                excluded_dirs,
                errors,
            } => OutcomeFacts {
                entries: Some(*entries),
                error_count: *error_count,
                excluded_dirs: Some(*excluded_dirs),
                errors,
                failure: None,
            },
            UpdateOutcome::Failed { why } => OutcomeFacts {
                entries: None,
                error_count: 0,
                excluded_dirs: None,
                errors: &[],
                failure: Some(why),
            },
            UpdateOutcome::Cancelled => OutcomeFacts {
                entries: None,
                error_count: 0,
                excluded_dirs: None,
                errors: &[],
                failure: None,
            },
        }
    }
}

/// One finished Update, as kept in the history.
pub struct UpdateRecord {
    pub database: String,
    /// Clock seconds when the Update started and finished.
    pub started: u64,
    pub finished: u64,
    pub duration_ms: u64,
    pub trigger: Trigger,
    /// The Database's schedule when the Update started.
    pub schedule: Option<String>,
    pub outcome: UpdateOutcome,
    /// The Index version the Update produced: `None` unless it succeeded,
    /// and for records from before it was kept.
    pub index_version: Option<u64>,
}

impl UpdateRecord {
    pub fn succeeded(&self) -> bool {
        matches!(self.outcome, UpdateOutcome::Succeeded { .. })
    }
}

#[derive(Serialize, Deserialize)]
pub struct PathProblem {
    pub path: String,
    pub message: String,
}

/// A Web link as stored and as the API shows it (ADR-0016).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredWebLink {
    pub prefix: String,
    pub url: String,
}

/// A Root as persisted (JSON in `databases.roots`). Separate from the
/// public seed type so that the stored format changes only on purpose.
#[derive(Serialize, Deserialize)]
pub struct StoredRoot {
    pub scan_path: PathBuf,
    pub published_path: String,
    pub exclude: Vec<String>,
    /// Whether the Global exclusion list applies to the Root (stored Roots
    /// from before the list existed have it).
    #[serde(default = "crate::definitions::default_global_exclude")]
    pub global_exclude: bool,
}

/// A suggested Remap rule (ADR-0006): a prefix of a Published path and the
/// path where the Admin suggests clients reach the same files. Only
/// Published paths are stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredRemap {
    pub from: String,
    pub to: String,
}

/// A Database definition as persisted.
pub struct StoredDatabase {
    pub name: String,
    pub transform: Option<String>,
    pub one_filesystem: bool,
    pub roots: Vec<StoredRoot>,
    /// The Update schedule as the Admin wrote it, e.g. `every 6h`.
    pub schedule: Option<String>,
    pub remap_suggestions: Vec<StoredRemap>,
}

/// The `server_settings` key of the Global exclusion list.
const GLOBAL_EXCLUDE_KEY: &str = "global_exclude";
/// The Web links list the seed last applied (JSON), to tell a changed seed
/// from a restart with the seed unchanged.
const WEB_LINKS_SEEDED_KEY: &str = "web_links_seeded";

const DATABASE_COLUMNS: &str =
    "name, transform, one_filesystem, roots, schedule, remap_suggestions";

fn database_row(r: &rusqlite::Row) -> rusqlite::Result<StoredDatabase> {
    let name: String = r.get(0)?;
    let corrupt = |what: &str, e: serde_json::Error| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("corrupt {what} stored for database `{name}`: {e}").into(),
        )
    };
    let roots: String = r.get(3)?;
    let remap: String = r.get(5)?;
    Ok(StoredDatabase {
        transform: r.get(1)?,
        one_filesystem: r.get(2)?,
        roots: serde_json::from_str(&roots).map_err(|e| corrupt("roots", e))?,
        schedule: r.get(4)?,
        remap_suggestions: serde_json::from_str(&remap).map_err(|e| corrupt("remap rules", e))?,
        name,
    })
}

fn database_in(conn: &Connection, name: &str) -> Result<Option<StoredDatabase>, StoreError> {
    Ok(conn
        .query_row(
            &format!("SELECT {DATABASE_COLUMNS} FROM databases WHERE name = ?1"),
            params![name],
            database_row,
        )
        .optional()?)
}

fn write_database(conn: &Connection, db: &StoredDatabase) -> Result<usize, StoreError> {
    let roots = serde_json::to_string(&db.roots).map_err(|e| StoreError(e.to_string()))?;
    let remap =
        serde_json::to_string(&db.remap_suggestions).map_err(|e| StoreError(e.to_string()))?;
    Ok(conn.execute(
        "INSERT INTO databases (name, transform, one_filesystem, roots, schedule, remap_suggestions)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(name) DO UPDATE SET transform = excluded.transform,
             one_filesystem = excluded.one_filesystem, roots = excluded.roots,
             schedule = excluded.schedule, remap_suggestions = excluded.remap_suggestions",
        params![db.name, db.transform, db.one_filesystem, roots, db.schedule, remap],
    )?)
}

fn web_links_in(conn: &Connection, owner: Option<&str>) -> rusqlite::Result<Vec<StoredWebLink>> {
    let mut stmt = conn
        .prepare("SELECT prefix, url FROM web_links WHERE COALESCE(owner, '') = ?1 ORDER BY id")?;
    stmt.query_map(params![owner.unwrap_or("")], |r| {
        Ok(StoredWebLink {
            prefix: r.get(0)?,
            url: r.get(1)?,
        })
    })?
    .collect()
}

fn replace_web_links_in(
    conn: &Connection,
    owner: Option<&str>,
    links: &[StoredWebLink],
) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM web_links WHERE COALESCE(owner, '') = ?1",
        params![owner.unwrap_or("")],
    )?;
    for link in links {
        conn.execute(
            "INSERT INTO web_links (prefix, url, owner) VALUES (?1, ?2, ?3)",
            params![link.prefix, link.url, owner],
        )?;
    }
    Ok(())
}

/// Stores a `server_settings` value, replacing an earlier one.
fn set_setting(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO server_settings (key, value) VALUES (?2, ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![value, key],
    )?;
    Ok(())
}

fn user_exists_in(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM users WHERE name = ?1 AND name <> ?2",
            params![name, GUEST],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn database_exists_in(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM databases WHERE name = ?1",
            params![name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Disables a User and deletes their sessions and API tokens, so enabling
/// them again does not revive either.
fn disable_user(conn: &Connection, name: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE users SET disabled = 1 WHERE name = ?1",
        params![name],
    )?;
    conn.execute("DELETE FROM sessions WHERE username = ?1", params![name])?;
    conn.execute("DELETE FROM api_tokens WHERE username = ?1", params![name])?;
    Ok(())
}

/// Inserts a rule for an existing User; 0 rows when there is no such User.
fn insert_rule(conn: &Connection, user: &str, rule: &Rule) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO access_rules (username, database, path, effect, permission)
         SELECT name, ?2, ?3, ?4, ?5 FROM users WHERE name = ?1",
        params![
            user,
            rule.database,
            rule.path,
            rule.effect.as_str(),
            rule.permission.as_str()
        ],
    )
}

fn rules_in(conn: &Connection, user: &str) -> Result<Vec<StoredRule>, StoreError> {
    let mut stmt = conn.prepare(
        "SELECT id, database, path, effect, permission FROM access_rules
         WHERE username = ?1 ORDER BY id",
    )?;
    let rows = stmt
        .query_map(params![user], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(id, database, path, effect, permission)| {
            Ok(StoredRule {
                id,
                rule: Rule {
                    database,
                    path,
                    effect: Effect::parse(&effect)
                        .ok_or_else(|| StoreError(format!("corrupt effect `{effect}`")))?,
                    permission: Permission::parse(&permission)
                        .ok_or_else(|| StoreError(format!("corrupt permission `{permission}`")))?,
                },
            })
        })
        .collect()
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        let mut conn = Connection::open(path)?;
        // per connection, and a no-op inside a transaction, so before migrating
        conn.pragma_update(None, "foreign_keys", true)?;
        let replaced_guest_id_holder = migrate(&mut conn)?;
        let dummy_hash = hash_password("dummy password for unknown users").map_err(StoreError)?;
        Ok(Store {
            conn: Mutex::new(conn),
            dummy_hash,
            replaced_guest_id_holder,
        })
    }

    /// Idempotent reconcile of the seed into the store: what the seed
    /// defines is made to match, what it leaves out is left alone.
    ///
    /// A seeded User's `disabled` flag and `rules` are reconciled only when
    /// the seed states them: a stated value wins on every start (so an Admin's
    /// later change through the API is reverted by the next restart), an
    /// absent one leaves the stored state alone. Changes are logged.
    ///
    /// A stated `web_links` list is different: it is stored only when it
    /// differs from the list the seed last applied (kept under
    /// `web_links_seeded`), so an Admin's later edit survives a restart with
    /// the seed unchanged, and a changed seed list replaces the stored one.
    ///
    /// Renaming a seed-defined User through the API makes the next start
    /// create the seed's original name again (the renamed User stays too).
    ///
    /// Note for the Admin password: while a seeded or environment password
    /// is configured, it is re-applied on every start, so a later password
    /// change through the API is reverted by the next restart. Remove the
    /// seeded password to let the stored one stand.
    pub fn seed(&self, seed: &Seed) -> Result<(), StartError> {
        let store_err = |e: rusqlite::Error| StartError::Store(e.to_string());
        if self.replaced_guest_id_holder {
            tracing::warn!(
                "warning: a User held the id reserved for the Guest; it was removed with its sessions, tokens, Saved searches and rules",
            );
        }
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
                // a seeded password that replaces another ends the sessions
                if current.is_some() {
                    conn.execute("DELETE FROM sessions WHERE username = ?1", params![ADMIN])
                        .map_err(store_err)?;
                }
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
                    global_exclude: r.global_exclude,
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
            // A seed built in code is checked here; `ServerOptions::resolve`
            // checks its own earlier, to name the setting at fault.
            if let Some(schedule) = &db.schedule {
                let schedule =
                    crate::definitions::check_schedule(schedule).map_err(|e| StartError::Seed {
                        entity: format!("database `{}`", db.name),
                        problem: e.problem,
                    })?;
                conn.execute(
                    "UPDATE databases SET schedule = ?2 WHERE name = ?1",
                    params![db.name, schedule],
                )
                .map_err(store_err)?;
            }
        }
        if let Some(on) = seed.guest_access {
            set_setting(&conn, GUEST_ACCESS_KEY, &on.to_string()).map_err(store_err)?;
        }
        if let Some(url) = &seed.public_url {
            let checked =
                crate::definitions::check_public_url(url).map_err(|reason| StartError::Seed {
                    entity: "public_url".into(),
                    problem: format!(
                        "`{url}` is not usable ({})",
                        crate::seed::public_url_reason(reason)
                    ),
                })?;
            set_setting(&conn, PUBLIC_URL_KEY, &checked.url).map_err(store_err)?;
        }
        if let Some(list) = &seed.web_links {
            let checked = crate::seed::check_seed_web_links(list)?;
            // applied when the seed's list changed since it was last applied,
            // so a later Admin edit survives a restart with the seed unchanged
            let text =
                serde_json::to_string(&checked).map_err(|e| StartError::Store(e.to_string()))?;
            let last: Option<String> = conn
                .query_row(
                    "SELECT value FROM server_settings WHERE key = ?1",
                    params![WEB_LINKS_SEEDED_KEY],
                    |r| r.get(0),
                )
                .optional()
                .map_err(store_err)?;
            if last.as_deref() != Some(text.as_str()) {
                replace_web_links_in(&conn, None, &checked).map_err(store_err)?;
                set_setting(&conn, WEB_LINKS_SEEDED_KEY, &text).map_err(store_err)?;
            }
        }
        if let Some(list) = &seed.exclude {
            // a seed built in code is checked here; `resolve` checks its own earlier
            locate64_core::compile_exclusions(list).map_err(|e| StartError::Seed {
                entity: "global exclusion list".into(),
                problem: e.to_string(),
            })?;
            let text = serde_json::to_string(list).map_err(|e| StartError::Store(e.to_string()))?;
            set_setting(&conn, GLOBAL_EXCLUDE_KEY, &text).map_err(store_err)?;
        }
        for user in &seed.users {
            let entity = format!("user `{}`", user.name);
            conn.execute(
                "INSERT OR IGNORE INTO users (name, password_hash, is_admin) VALUES (?1, NULL, 0)",
                params![user.name],
            )
            .map_err(store_err)?;
            if let Some(disabled) = user.disabled {
                let current: bool = conn
                    .query_row(
                        "SELECT disabled FROM users WHERE name = ?1",
                        params![user.name],
                        |r| r.get(0),
                    )
                    .map_err(store_err)?;
                if current != disabled {
                    if disabled {
                        disable_user(&conn, &user.name).map_err(store_err)?;
                    } else {
                        conn.execute(
                            "UPDATE users SET disabled = 0 WHERE name = ?1",
                            params![user.name],
                        )
                        .map_err(store_err)?;
                    }
                    tracing::info!(
                        "seed: user `{}` is now {}",
                        user.name,
                        if disabled { "disabled" } else { "enabled" }
                    );
                }
            }
            if let Some(password) = &user.password {
                let current: Option<String> = conn
                    .query_row(
                        "SELECT password_hash FROM users WHERE name = ?1",
                        params![user.name],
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
                        entity: entity.clone(),
                        problem,
                    })?;
                    conn.execute(
                        "UPDATE users SET password_hash = ?2 WHERE name = ?1",
                        params![user.name, hash],
                    )
                    .map_err(store_err)?;
                    // a seeded password that replaces another ends the sessions
                    if current.is_some() {
                        conn.execute(
                            "DELETE FROM sessions WHERE username = ?1",
                            params![user.name],
                        )
                        .map_err(store_err)?;
                    }
                }
            }
            // the seed defines the User's rules only when it has a `rules` key
            let Some(rules) = &user.rules else {
                continue;
            };
            let mut wanted = Vec::new();
            for rule in rules {
                let known = database_exists_in(&conn, &rule.database).map_err(store_err)?;
                if !known {
                    return Err(StartError::Seed {
                        entity,
                        problem: format!("a rule names the unknown database `{}`", rule.database),
                    });
                }
                let path = rule
                    .path
                    .as_deref()
                    .map(normalise_path)
                    .transpose()
                    .map_err(|e| StartError::Seed {
                        entity: entity.clone(),
                        problem: e.to_string(),
                    })?;
                wanted.push(Rule {
                    database: rule.database.clone(),
                    path,
                    effect: rule.effect,
                    permission: rule.permission,
                });
            }
            let stored = rules_in(&conn, &user.name).map_err(|e| StartError::Store(e.0))?;
            if stored.iter().map(|r| &r.rule).ne(wanted.iter()) {
                conn.execute(
                    "DELETE FROM access_rules WHERE username = ?1",
                    params![user.name],
                )
                .map_err(store_err)?;
                for rule in &wanted {
                    insert_rule(&conn, &user.name, rule).map_err(store_err)?;
                }
                tracing::info!(
                    "seed: the rules of user `{}` were changed to match the seed ({} rules)",
                    user.name,
                    wanted.len()
                );
            }
        }
        Ok(())
    }

    /// The stored Web links of `owner` (`None`: the Admin's), in the order
    /// they were stored.
    pub fn web_links(&self, owner: Option<&str>) -> Result<Vec<StoredWebLink>, StoreError> {
        Ok(web_links_in(&self.conn.lock().unwrap(), owner)?)
    }

    /// The Web link rules that apply to `username`: the Admin's, then their own.
    pub fn web_link_rules(
        &self,
        username: &str,
    ) -> Result<Vec<locate64_core::WebLinkRule>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut rules = Vec::new();
        for (own, owner) in [(false, None), (true, Some(username))] {
            for link in web_links_in(&conn, owner)? {
                // stored rows were validated on the way in; one that no
                // longer is (a hand-edited store) is skipped, not fatal
                if let Ok(rule) = locate64_core::WebLinkRule::new(link.prefix, link.url, own) {
                    rules.push(rule);
                }
            }
        }
        Ok(rules)
    }

    /// Replaces the Web links of `owner` (`None`: the Admin's) with `links`,
    /// which must already be checked (normalised prefixes, no duplicates).
    pub fn replace_web_links(
        &self,
        owner: Option<&str>,
        links: &[StoredWebLink],
    ) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        replace_web_links_in(&tx, owner, links)?;
        tx.commit()?;
        Ok(())
    }

    /// Whether guest access is on (off until a seed or an Admin turns it on).
    pub fn guest_access(&self) -> Result<bool, StoreError> {
        let text: Option<String> = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT value FROM server_settings WHERE key = ?1",
                params![GUEST_ACCESS_KEY],
                |r| r.get(0),
            )
            .optional()?;
        Ok(text.as_deref() == Some("true"))
    }

    /// Turns guest access on or off.
    pub fn set_guest_access(&self, on: bool) -> Result<(), StoreError> {
        set_setting(
            &self.conn.lock().unwrap(),
            GUEST_ACCESS_KEY,
            &on.to_string(),
        )?;
        Ok(())
    }

    /// The Public URL (already checked), when one is set.
    pub fn public_url(&self) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT value FROM server_settings WHERE key = ?1",
                params![PUBLIC_URL_KEY],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Sets the Public URL, or clears it with `None`.
    pub fn set_public_url(&self, url: Option<&str>) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        match url {
            Some(url) => set_setting(&conn, PUBLIC_URL_KEY, url)?,
            None => {
                conn.execute(
                    "DELETE FROM server_settings WHERE key = ?1",
                    params![PUBLIC_URL_KEY],
                )?;
            }
        }
        Ok(())
    }

    /// The Server's Global exclusion list (empty when none was set).
    pub fn global_exclude(&self) -> Result<Vec<String>, StoreError> {
        let text: Option<String> = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT value FROM server_settings WHERE key = ?1",
                params![GLOBAL_EXCLUDE_KEY],
                |r| r.get(0),
            )
            .optional()?;
        match text {
            None => Ok(Vec::new()),
            Some(t) => serde_json::from_str(&t)
                .map_err(|e| StoreError(format!("corrupt global exclusion list: {e}"))),
        }
    }

    /// Replaces the Server's Global exclusion list (not validated here).
    pub fn set_global_exclude(&self, patterns: &[String]) -> Result<(), StoreError> {
        let text = serde_json::to_string(patterns).map_err(|e| StoreError(e.to_string()))?;
        set_setting(&self.conn.lock().unwrap(), GLOBAL_EXCLUDE_KEY, &text)?;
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
        let mut stmt = conn.prepare(&format!(
            "SELECT {DATABASE_COLUMNS} FROM databases ORDER BY rowid"
        ))?;
        let rows = stmt
            .query_map([], database_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn database_definition(&self, name: &str) -> Result<Option<StoredDatabase>, StoreError> {
        database_in(&self.conn.lock().unwrap(), name)
    }

    /// Registers a new Database; `false` when the name is taken.
    pub fn create_database(&self, db: &StoredDatabase) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        if database_exists_in(&conn, &db.name)? {
            return Ok(false);
        }
        write_database(&conn, db)?;
        Ok(true)
    }

    /// Reads, changes and writes one Database's definition in one
    /// transaction. `None` when there is no such Database; the change is
    /// kept only when `change` succeeds. Returns the stored definition.
    pub fn change_database<E>(
        &self,
        name: &str,
        change: impl FnOnce(&mut StoredDatabase) -> Result<(), E>,
    ) -> Result<Option<Result<StoredDatabase, E>>, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let Some(mut db) = database_in(&tx, name)? else {
            return Ok(None);
        };
        match change(&mut db) {
            Ok(()) => {
                write_database(&tx, &db)?;
                tx.commit()?;
                Ok(Some(Ok(db)))
            }
            Err(e) => Ok(Some(Err(e))),
        }
    }

    /// Deletes a Database definition and the Access rules that name it, so a
    /// later Database of the same name starts without them.
    pub fn delete_database(&self, name: &str) -> Result<bool, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM access_rules WHERE database = ?1",
            params![name],
        )?;
        tx.execute("DELETE FROM updates WHERE database = ?1", params![name])?;
        let n = tx.execute("DELETE FROM databases WHERE name = ?1", params![name])?;
        tx.commit()?;
        Ok(n == 1)
    }

    /// Records a finished Update, if the Database still exists, and keeps
    /// only the newest [`HISTORY_LIMIT`] of its Updates.
    pub fn record_update(&self, u: &UpdateRecord) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let facts = u.outcome.facts();
        let errors = serde_json::to_string(facts.errors).map_err(|e| StoreError(e.to_string()))?;
        let n = tx.execute(
            "INSERT INTO updates (database, started, finished, duration_ms, trigger, schedule,
                                  succeeded, entries, error_count, errors, failure, excluded_dirs,
                                  index_version)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13
             WHERE EXISTS (SELECT 1 FROM databases WHERE name = ?1)",
            params![
                u.database,
                to_sql(u.started),
                to_sql(u.finished),
                to_sql(u.duration_ms),
                u.trigger.name(),
                u.schedule,
                u.succeeded(),
                facts.entries.map(to_sql),
                to_sql(facts.error_count),
                errors,
                facts.failure,
                to_sql(facts.excluded_dirs.unwrap_or(0)),
                u.index_version.map(u64::cast_signed)
            ],
        )?;
        if n == 1 {
            tx.execute(
                "DELETE FROM updates WHERE database = ?1 AND id NOT IN
                     (SELECT id FROM updates WHERE database = ?1 ORDER BY id DESC LIMIT ?2)",
                params![u.database, HISTORY_LIMIT],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The Database's finished Updates, newest first.
    pub fn update_history(
        &self,
        database: &str,
        limit: usize,
    ) -> Result<Vec<UpdateRecord>, StoreError> {
        self.updates_where(database, "", limit)
    }

    /// The Database's newest finished Update.
    pub fn last_update(&self, database: &str) -> Result<Option<UpdateRecord>, StoreError> {
        Ok(self.updates_where(database, "", 1)?.pop())
    }

    /// The Database's newest Update that a schedule started.
    pub fn last_scheduled_update(
        &self,
        database: &str,
    ) -> Result<Option<UpdateRecord>, StoreError> {
        Ok(self
            .updates_where(database, "AND trigger = 'schedule'", 1)?
            .pop())
    }

    /// The Database's newest successful Update.
    pub fn last_successful_update(
        &self,
        database: &str,
    ) -> Result<Option<UpdateRecord>, StoreError> {
        Ok(self.updates_where(database, "AND succeeded = 1", 1)?.pop())
    }

    fn updates_where(
        &self,
        database: &str,
        condition: &str,
        limit: usize,
    ) -> Result<Vec<UpdateRecord>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT database, started, finished, duration_ms, trigger, schedule, succeeded,
                    entries, error_count, errors, failure, excluded_dirs,
                    index_version
             FROM updates WHERE database = ?1 {condition} ORDER BY id DESC LIMIT ?2"
        ))?;
        let rows = stmt
            .query_map(params![database, limit as i64], |r| {
                let succeeded: bool = r.get(6)?;
                let errors: String = r.get(9)?;
                let outcome = if succeeded {
                    UpdateOutcome::Succeeded {
                        entries: from_sql(r.get::<_, Option<i64>>(7)?.unwrap_or(0)),
                        error_count: from_sql(r.get(8)?),
                        excluded_dirs: from_sql(r.get(11)?),
                        errors: serde_json::from_str(&errors).unwrap_or_default(),
                    }
                } else {
                    // failed rows always have a message; none means cancelled
                    match r.get::<_, Option<String>>(10)? {
                        Some(why) => UpdateOutcome::Failed { why },
                        None => UpdateOutcome::Cancelled,
                    }
                };
                Ok(UpdateRecord {
                    database: r.get(0)?,
                    started: from_sql(r.get(1)?),
                    finished: from_sql(r.get(2)?),
                    duration_ms: from_sql(r.get(3)?),
                    trigger: Trigger::parse(&r.get::<_, String>(4)?),
                    schedule: r.get(5)?,
                    outcome,
                    index_version: r.get::<_, Option<i64>>(12)?.map(i64::cast_unsigned),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn user_exists(&self, name: &str) -> Result<bool, StoreError> {
        Ok(user_exists_in(&self.conn.lock().unwrap(), name)?)
    }

    pub fn list_users(&self) -> Result<Vec<UserInfo>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT name, is_admin, disabled FROM users WHERE name <> ?1 ORDER BY rowid",
        )?;
        let users = stmt
            .query_map(params![GUEST], |r| {
                Ok(UserInfo {
                    name: r.get(0)?,
                    is_admin: r.get(1)?,
                    disabled: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(users)
    }

    /// The User an external sign-in (a trusted header, OIDC) names, when
    /// they may use the Server: an existing enabled User, or, with
    /// `auto_create`, a new passwordless non-Admin one. A disabled User, an
    /// unknown one without `auto_create` and a name that is no User name
    /// give `None`.
    pub fn external_user(
        &self,
        name: &str,
        auto_create: bool,
    ) -> Result<Option<ExternalUser>, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let disabled_in = |c: &rusqlite::Connection| -> Result<Option<bool>, StoreError> {
            Ok(c.query_row(
                "SELECT disabled FROM users WHERE name = ?1 AND name <> ?2",
                params![name, GUEST],
                |r| r.get(0),
            )
            .optional()?)
        };
        // a plain read, so a User who exists costs no write lock
        let mut disabled = disabled_in(&conn)?;
        let mut created = false;
        if disabled.is_none() && auto_create && valid_user_name(name) {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            disabled = disabled_in(&tx)?;
            if disabled.is_none() {
                tx.execute(
                    "INSERT INTO users (name, password_hash, is_admin) VALUES (?1, NULL, 0)",
                    params![name],
                )?;
                disabled = Some(false);
                created = true;
            }
            tx.commit()?;
        }
        Ok((disabled == Some(false)).then(|| ExternalUser {
            name: name.to_string(),
            created,
        }))
    }

    /// Creates a (non-Admin) User; `false` when the name is taken.
    pub fn create_user(&self, name: &str, password_hash: &str) -> Result<bool, StoreError> {
        let n = self.conn.lock().unwrap().execute(
            "INSERT OR IGNORE INTO users (name, password_hash, is_admin) VALUES (?1, ?2, 0)",
            params![name, password_hash],
        )?;
        Ok(n == 1)
    }

    /// Changes a User in one transaction.
    pub fn change_user(&self, name: &str, change: &UserChange) -> Result<UserChanged, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        if !user_exists_in(&tx, name)? {
            return Ok(UserChanged::NotFound);
        }
        if let Some(disabled) = change.disabled {
            if disabled {
                disable_user(&tx, name)?;
            } else {
                tx.execute(
                    "UPDATE users SET disabled = 0 WHERE name = ?1",
                    params![name],
                )?;
            }
        }
        if let Some(hash) = &change.password_hash {
            tx.execute(
                "UPDATE users SET password_hash = ?2 WHERE name = ?1",
                params![name, hash],
            )?;
            // a password reset is how an Admin answers a stolen account
            tx.execute(
                "DELETE FROM sessions WHERE username = ?1 AND hash IS NOT ?2",
                params![name, change.keep_session],
            )?;
        }
        if let Some(new_name) = &change.new_name
            && new_name != name
        {
            if user_exists_in(&tx, new_name)? {
                return Ok(UserChanged::NameTaken);
            }
            tx.execute(
                "UPDATE users SET name = ?2 WHERE name = ?1",
                params![name, new_name],
            )?;
        }
        tx.commit()?;
        Ok(UserChanged::Done)
    }

    /// Deletes a User with their sessions, tokens, rules and Saved searches.
    pub fn delete_user(&self, name: &str) -> Result<bool, StoreError> {
        let n = self.conn.lock().unwrap().execute(
            "DELETE FROM users WHERE name = ?1 AND name <> ?2",
            params![name, GUEST],
        )?;
        Ok(n == 1)
    }

    /// The User's Access rules, in creation order.
    pub fn rules_of(&self, user: &str) -> Result<Vec<StoredRule>, StoreError> {
        rules_in(&self.conn.lock().unwrap(), user)
    }

    /// Adds a rule for `user`; `None` when there is no such User.
    pub fn add_rule(&self, user: &str, rule: &Rule) -> Result<Option<i64>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = insert_rule(&conn, user, rule)?;
        Ok((n == 1).then(|| conn.last_insert_rowid()))
    }

    /// Replaces one of `user`'s rules; `false` when they have no such rule.
    pub fn replace_rule(&self, user: &str, id: i64, rule: &Rule) -> Result<bool, StoreError> {
        let n = self.conn.lock().unwrap().execute(
            "UPDATE access_rules SET database = ?3, path = ?4, effect = ?5, permission = ?6
             WHERE id = ?2 AND username = ?1",
            params![
                user,
                id,
                rule.database,
                rule.path,
                rule.effect.as_str(),
                rule.permission.as_str()
            ],
        )?;
        Ok(n == 1)
    }

    /// Deletes one of `user`'s rules and returns it; `None` when they have
    /// no such rule.
    pub fn delete_rule(&self, user: &str, id: i64) -> Result<Option<Rule>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let Some(rule) = rules_in(&conn, user)?.into_iter().find(|r| r.id == id) else {
            return Ok(None);
        };
        let n = conn.execute(
            "DELETE FROM access_rules WHERE id = ?2 AND username = ?1",
            params![user, id],
        )?;
        Ok((n == 1).then_some(rule.rule))
    }

    pub fn database_exists(&self, name: &str) -> Result<bool, StoreError> {
        Ok(database_exists_in(&self.conn.lock().unwrap(), name)?)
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
                "SELECT name, CASE WHEN disabled = 0 THEN password_hash END FROM users
                 WHERE name = ?1 AND name <> ?2",
                params![user, GUEST],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (name, hash) = match &row {
            Some((n, Some(h))) => (Some(n), h.as_str()),
            // no such user, a disabled one, or one without a password:
            // nothing can match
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

    /// Like [`Store::create_session`], keeping the ID token of the OIDC
    /// sign-in that made it (a credential: it is read only to sign out at
    /// the provider, and goes with the session).
    ///
    /// `oidc_account` is the provider account of an admin-group sign-in
    /// (the session is the User `admin`), shown in the header.
    pub fn create_oidc_session(
        &self,
        user: &str,
        secret_hash: &str,
        expires: u64,
        id_token: &str,
        oidc_account: Option<&str>,
    ) -> Result<(), StoreError> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO sessions (hash, username, expires, id_token, oidc_account)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![secret_hash, user, expires as i64, id_token, oidc_account],
        )?;
        Ok(())
    }

    /// The provider account an admin-group OIDC session was started by.
    pub fn session_oidc_account(&self, secret_hash: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT oidc_account FROM sessions WHERE hash = ?1",
                params![secret_hash],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Ends a session and returns the ID token it kept, in one statement.
    pub fn take_session(&self, secret_hash: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "DELETE FROM sessions WHERE hash = ?1 RETURNING id_token",
                params![secret_hash],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// The user of a live (unexpired) session.
    pub fn session_user(&self, secret_hash: &str, now: u64) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT username FROM sessions JOIN users ON users.name = sessions.username
                 WHERE sessions.hash = ?1 AND sessions.expires > ?2 AND users.disabled = 0",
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

    /// `user`'s live (unexpired) sessions, oldest first.
    pub fn list_sessions(&self, user: &str, now: u64) -> Result<Vec<SessionInfo>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, expires FROM sessions
             WHERE username = ?1 AND expires > ?2 ORDER BY id",
        )?;
        let sessions = stmt
            .query_map(params![user, to_sql(now)], |r| {
                Ok(SessionInfo {
                    id: r.get(0)?,
                    expires: from_sql(r.get(1)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(sessions)
    }

    /// Ends one of `user`'s live sessions; `false` when they have no such one.
    pub fn delete_session_by_id(&self, user: &str, id: i64, now: u64) -> Result<bool, StoreError> {
        let n = self.conn.lock().unwrap().execute(
            "DELETE FROM sessions WHERE id = ?1 AND username = ?2 AND expires > ?3",
            params![id, user, to_sql(now)],
        )?;
        Ok(n == 1)
    }

    /// Stores a one-time sign-in link for `user` (also dropping expired
    /// links); `false` when the User no longer exists.
    pub fn create_sign_in_link(
        &self,
        user: &str,
        secret_hash: &str,
        now: u64,
        expires: u64,
    ) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM sign_in_links WHERE expires <= ?1",
            params![to_sql(now)],
        )?;
        match conn.execute(
            "INSERT INTO sign_in_links (hash, username, expires) VALUES (?1, ?2, ?3)",
            params![secret_hash, user, to_sql(expires)],
        ) {
            Ok(_) => Ok(true),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY =>
            {
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Spends a live link and returns its (enabled) User. A link is gone
    /// after this, whether or not the User could sign in.
    pub fn redeem_sign_in_link(
        &self,
        secret_hash: &str,
        now: u64,
    ) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let spent: Option<(String, i64)> = conn
            .query_row(
                "DELETE FROM sign_in_links WHERE hash = ?1 RETURNING username, expires",
                params![secret_hash],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((user, expires)) = spent else {
            return Ok(None);
        };
        if from_sql(expires) <= now {
            return Ok(None);
        }
        Ok(conn
            .query_row(
                "SELECT name FROM users WHERE name = ?1 AND disabled = 0 AND is_admin = 0",
                params![user],
                |r| r.get(0),
            )
            .optional()?)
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
                "SELECT username FROM api_tokens JOIN users ON users.name = api_tokens.username
                 WHERE api_tokens.hash = ?1 AND users.disabled = 0",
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

    pub fn create_saved_search(
        &self,
        user: &str,
        name: &str,
        query: &str,
        view_settings: &str,
        now: u64,
    ) -> Result<SavedSearch, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO saved_searches (username, name, query, view_settings, created, updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![user, name, query, view_settings, to_sql(now)],
        )?;
        Ok(SavedSearch {
            id: conn.last_insert_rowid(),
            name: name.to_string(),
            query: query.to_string(),
            view_settings: view_settings.to_string(),
            created: now,
            updated: now,
        })
    }

    /// The User's Saved searches, in creation order.
    pub fn list_saved_searches(&self, user: &str) -> Result<Vec<SavedSearch>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {SAVED_SEARCH_COLUMNS} FROM saved_searches WHERE username = ?1 ORDER BY id"
        ))?;
        Ok(stmt
            .query_map(params![user], saved_search_row)?
            .collect::<Result<Vec<_>, _>>()?)
    }

    /// One of `user`'s Saved searches; `None` when they have no such one.
    pub fn saved_search(&self, user: &str, id: i64) -> Result<Option<SavedSearch>, StoreError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                &format!(
                    "SELECT {SAVED_SEARCH_COLUMNS} FROM saved_searches
                     WHERE id = ?1 AND username = ?2"
                ),
                params![id, user],
                saved_search_row,
            )
            .optional()?)
    }

    /// Replaces the name, Query and view settings of one of `user`'s Saved
    /// searches; `None` when they have no such one.
    pub fn update_saved_search(
        &self,
        user: &str,
        id: i64,
        name: &str,
        query: &str,
        view_settings: &str,
        now: u64,
    ) -> Result<Option<SavedSearch>, StoreError> {
        // One lock for the update and the re-read, so a concurrent delete
        // cannot turn a successful update into a "not found".
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE saved_searches SET name = ?3, query = ?4, view_settings = ?5, updated = ?6
             WHERE id = ?1 AND username = ?2",
            params![id, user, name, query, view_settings, to_sql(now)],
        )?;
        if n == 0 {
            return Ok(None);
        }
        Ok(Some(conn.query_row(
            &format!("SELECT {SAVED_SEARCH_COLUMNS} FROM saved_searches WHERE id = ?1"),
            params![id],
            saved_search_row,
        )?))
    }

    /// Deletes one of `user`'s Saved searches; `false` when they have none.
    pub fn delete_saved_search(&self, user: &str, id: i64) -> Result<bool, StoreError> {
        let n = self.conn.lock().unwrap().execute(
            "DELETE FROM saved_searches WHERE id = ?1 AND username = ?2",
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
    fn migrating_to_version_11_neutralises_an_old_user_that_has_the_guests_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.sqlite3");
        {
            let store = Store::open(&path).unwrap();
            // as a version-10 store that once let a User take the id
            exec(&store, "DELETE FROM users WHERE name = char(0) || 'guest'");
            exec(
                &store,
                "INSERT INTO users (name, password_hash, is_admin, disabled)
                 VALUES (char(0) || 'guest', 'x', 1, 0)",
            );
            store
                .create_session(GUEST, &hash_secret("s"), 10_000)
                .unwrap();
            store
                .create_api_token(GUEST, "t", &hash_secret("t"), 0)
                .unwrap();
            store.create_saved_search(GUEST, "n", "q", "{}", 0).unwrap();
            store
                .create_sign_in_link(GUEST, &hash_secret("l"), 0, 10_000)
                .unwrap();
            store
                .add_rule(
                    GUEST,
                    &Rule {
                        database: "main".into(),
                        path: None,
                        effect: Effect::Allow,
                        permission: Permission::Content,
                    },
                )
                .unwrap();
            exec(&store, "DROP TABLE web_links");
            exec(&store, "ALTER TABLE sessions DROP COLUMN oidc_account");
            exec(&store, "ALTER TABLE sessions DROP COLUMN id_token");
            exec(&store, "ALTER TABLE updates DROP COLUMN index_version");
            exec(&store, "PRAGMA user_version = 10");
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.session_user(&hash_secret("s"), 0).unwrap(), None);
        assert_eq!(store.api_token_user(&hash_secret("t")).unwrap(), None);
        assert!(store.list_saved_searches(GUEST).unwrap().is_empty());
        assert!(store.rules_of(GUEST).unwrap().is_empty());
        assert_eq!(
            store.redeem_sign_in_link(&hash_secret("l"), 0).unwrap(),
            None
        );
        assert!(!store.is_admin(GUEST).unwrap());
        let conn = store.conn.lock().unwrap();
        let (hash, disabled): (Option<String>, bool) = conn
            .query_row(
                "SELECT password_hash, disabled FROM users WHERE name = ?1",
                params![GUEST],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((hash, disabled), (None, true));
    }

    #[test]
    fn the_guest_row_never_signs_in_even_if_it_were_enabled_with_a_password() {
        let (_dir, store) = store_with_kid();
        let hash = hash_password("pw").unwrap();
        exec(
            &store,
            &format!(
                "UPDATE users SET disabled = 0, password_hash = '{hash}' WHERE name = char(0) || 'guest'"
            ),
        );
        assert_eq!(store.verify_password(GUEST, "pw").unwrap(), None);
        assert!(store.external_user(GUEST, false).unwrap().is_none());
        assert!(store.external_user(GUEST, true).unwrap().is_none());
    }

    #[test]
    fn migrating_from_version_9_gives_old_updates_an_excluded_count_of_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.sqlite3");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE users (name TEXT PRIMARY KEY, password_hash TEXT,
                     is_admin INTEGER NOT NULL, disabled INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE sessions (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     hash TEXT NOT NULL UNIQUE,
                     username TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE,
                     expires INTEGER NOT NULL);
                 CREATE TABLE databases (name TEXT PRIMARY KEY, transform TEXT,
                     one_filesystem INTEGER NOT NULL DEFAULT 1,
                     roots TEXT NOT NULL DEFAULT '[]', schedule TEXT,
                     remap_suggestions TEXT NOT NULL DEFAULT '[]');
                 CREATE TABLE updates (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     database TEXT NOT NULL,
                     started INTEGER NOT NULL,
                     finished INTEGER NOT NULL,
                     duration_ms INTEGER NOT NULL,
                     trigger TEXT NOT NULL,
                     schedule TEXT,
                     succeeded INTEGER NOT NULL,
                     entries INTEGER,
                     error_count INTEGER NOT NULL,
                     errors TEXT NOT NULL,
                     failure TEXT
                 );
                 CREATE TABLE server_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO databases (name) VALUES ('main');
                 INSERT INTO updates (database, started, finished, duration_ms, trigger,
                                      succeeded, entries, error_count, errors)
                     VALUES ('main', 1, 2, 3, 'manual', 1, 7, 0, '[]');
                 PRAGMA user_version = 9;",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let history = store.update_history("main", 10).unwrap();
        assert_eq!(history.len(), 1);
        assert!(matches!(
            history[0].outcome,
            UpdateOutcome::Succeeded {
                entries: 7,
                excluded_dirs: 0,
                ..
            }
        ));
    }

    #[test]
    fn migrating_from_version_7_keeps_sessions_valid_and_gives_them_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.sqlite3");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE users (name TEXT PRIMARY KEY, password_hash TEXT,
                     is_admin INTEGER NOT NULL, disabled INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE sessions (hash TEXT PRIMARY KEY,
                     username TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE,
                     expires INTEGER NOT NULL);
                 CREATE TABLE updates (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     database TEXT NOT NULL,
                     started INTEGER NOT NULL,
                     finished INTEGER NOT NULL,
                     duration_ms INTEGER NOT NULL,
                     trigger TEXT NOT NULL,
                     schedule TEXT,
                     succeeded INTEGER NOT NULL,
                     entries INTEGER,
                     error_count INTEGER NOT NULL,
                     errors TEXT NOT NULL,
                     failure TEXT
                 );
                 INSERT INTO users (name, password_hash, is_admin) VALUES ('kid', NULL, 0);
                 INSERT INTO sessions VALUES ('h1', 'kid', 1000), ('h2', 'kid', 2000);
                 PRAGMA user_version = 7;",
            )
            .unwrap();
        }
        let mut conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut conn).unwrap();
        drop(conn);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.session_user("h1", 0).unwrap().as_deref(), Some("kid"));
        let sessions = store.list_sessions("kid", 0).unwrap();
        let ids: Vec<i64> = sessions.iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), 2);
        // a deleted newest session's id is not handed out again
        assert!(store.delete_session_by_id("kid", ids[1], 0).unwrap());
        store.create_session("kid", "h3", 3000).unwrap();
        let newest = store.list_sessions("kid", 0).unwrap().pop().unwrap().id;
        assert!(newest > ids[1]);
    }

    #[test]
    fn taking_a_session_ends_it_and_returns_its_id_token() {
        let (_dir, store) = store_with_kid();
        store
            .create_oidc_session("kid", &hash_secret("o"), 5000, "the.id.token", None)
            .unwrap();
        assert_eq!(
            store.take_session(&hash_secret("o")).unwrap().as_deref(),
            Some("the.id.token")
        );
        assert_eq!(store.session_user(&hash_secret("o"), 0).unwrap(), None);
        assert_eq!(store.take_session(&hash_secret("o")).unwrap(), None);
        assert_eq!(store.take_session(&hash_secret("s")).unwrap(), None);
        assert_eq!(store.session_user(&hash_secret("s"), 0).unwrap(), None);
    }

    #[test]
    fn purging_expired_sessions_drops_their_id_tokens() {
        let (_dir, store) = store_with_kid();
        store
            .create_oidc_session("kid", &hash_secret("old"), 2000, "old.id.token", None)
            .unwrap();
        store
            .create_oidc_session("kid", &hash_secret("new"), 9000, "new.id.token", None)
            .unwrap();
        store.purge_expired_sessions(3000).unwrap();
        let kept: Vec<String> = {
            let conn = store.conn.lock().unwrap();
            let mut stmt = conn
                .prepare("SELECT id_token FROM sessions WHERE id_token IS NOT NULL")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert_eq!(kept, ["new.id.token"]);
    }

    #[test]
    fn migrating_from_version_12_adds_the_id_token_column_and_keeps_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.sqlite3");
        {
            let store = Store::open(&path).unwrap();
            store.insert_user_for_test("kid", false);
            store
                .create_session("kid", &hash_secret("s"), 10_000)
                .unwrap();
            exec(&store, "ALTER TABLE sessions DROP COLUMN oidc_account");
            exec(&store, "ALTER TABLE sessions DROP COLUMN id_token");
            exec(&store, "ALTER TABLE updates DROP COLUMN index_version");
            exec(&store, "PRAGMA user_version = 12");
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.session_user(&hash_secret("s"), 0).unwrap().as_deref(),
            Some("kid")
        );
        assert_eq!(store.take_session(&hash_secret("s")).unwrap(), None);
    }

    #[test]
    fn migrating_from_version_13_adds_the_oidc_account_column_and_keeps_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.sqlite3");
        {
            let store = Store::open(&path).unwrap();
            store.insert_user_for_test("kid", false);
            store
                .create_session("kid", &hash_secret("s"), 10_000)
                .unwrap();
            exec(&store, "ALTER TABLE sessions DROP COLUMN oidc_account");
            exec(&store, "ALTER TABLE updates DROP COLUMN index_version");
            exec(&store, "PRAGMA user_version = 13");
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.session_user(&hash_secret("s"), 0).unwrap().as_deref(),
            Some("kid")
        );
        assert_eq!(store.session_oidc_account(&hash_secret("s")).unwrap(), None);
    }

    #[test]
    fn migrating_from_version_14_keeps_old_updates_without_an_index_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.sqlite3");
        {
            let store = Store::open(&path).unwrap();
            exec(&store, "INSERT INTO databases (name) VALUES ('main')");
            exec(&store, "ALTER TABLE updates DROP COLUMN index_version");
            exec(
                &store,
                "INSERT INTO updates (database, started, finished, duration_ms, trigger,
                                      succeeded, entries, error_count, errors)
                 VALUES ('main', 1, 2, 3, 'manual', 1, 7, 0, '[]')",
            );
            exec(&store, "PRAGMA user_version = 14");
        }
        let store = Store::open(&path).unwrap();
        // an Index version uses all 64 bits
        store
            .record_update(&UpdateRecord {
                database: "main".into(),
                started: 4,
                finished: 5,
                duration_ms: 6,
                trigger: Trigger::Manual,
                schedule: None,
                outcome: UpdateOutcome::Cancelled,
                index_version: Some(u64::MAX - 1),
            })
            .unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        let history = store.update_history("main", 10).unwrap();
        let versions: Vec<_> = history.iter().map(|u| u.index_version).collect();
        assert_eq!(versions, [Some(u64::MAX - 1), None]);
        assert!(history[1].succeeded());
    }

    #[test]
    fn a_sessions_oidc_account_goes_with_the_session() {
        let (_dir, store) = store_with_kid();
        store
            .create_oidc_session("kid", &hash_secret("o"), 5000, "t", Some("a"))
            .unwrap();
        assert_eq!(
            store
                .session_oidc_account(&hash_secret("o"))
                .unwrap()
                .as_deref(),
            Some("a")
        );
        store.purge_expired_sessions(6000).unwrap();
        assert_eq!(store.session_oidc_account(&hash_secret("o")).unwrap(), None);
    }

    #[test]
    fn a_sign_in_link_never_signs_in_an_admin() {
        let (_dir, store) = store_with_kid();
        store.insert_user_for_test("boss", true);
        assert!(
            store
                .create_sign_in_link("boss", &hash_secret("l"), 0, 100)
                .unwrap()
        );
        assert_eq!(
            store.redeem_sign_in_link(&hash_secret("l"), 1).unwrap(),
            None
        );
        assert!(
            !store
                .create_sign_in_link("nobody", &hash_secret("m"), 0, 100)
                .unwrap()
        );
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

    #[test]
    fn saved_searches_follow_a_user_rename_and_a_delete() {
        let (_dir, store) = store_with_kid();
        store.create_saved_search("kid", "n", "q", "{}", 1).unwrap();
        exec(&store, "UPDATE users SET name = 'child' WHERE name = 'kid'");
        assert_eq!(store.list_saved_searches("child").unwrap().len(), 1);
        assert!(store.list_saved_searches("kid").unwrap().is_empty());
        assert!(store.delete_user("child").unwrap());
        assert!(store.list_saved_searches("child").unwrap().is_empty());
    }
}
