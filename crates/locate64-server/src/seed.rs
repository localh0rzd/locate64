//! Seed validation and the file side of seeding.
use crate::{Seed, StartError};
use std::path::Path;

/// The `bind` a Server listens on when no setting names one (ADR-0014).
pub const DEFAULT_BIND: &str = "127.0.0.1:26464";

/// How long a shutdown lets requests and Updates finish, unless set.
const DEFAULT_SHUTDOWN_GRACE_SECS: u64 = 10;

fn invalid(entity: String, problem: &str) -> StartError {
    StartError::Seed {
        entity,
        problem: problem.into(),
    }
}

/// Rejects names that core does not accept (they become file names in the
/// data directory) and index sources that are not files.
pub fn validate(seed: &Seed) -> Result<(), StartError> {
    for db in &seed.databases {
        let entity = format!("database `{}`", db.name);
        if !locate64_core::valid_database_name(&db.name) {
            return Err(invalid(
                entity,
                "the name must be letters, digits, `_`, `-` or `.`, and not start with `.`",
            ));
        }
        if let Some(src) = &db.index_source
            && !src.is_file()
        {
            return Err(invalid(entity, "the index source is not a file"));
        }
    }
    for user in &seed.users {
        let entity = format!("user `{}`", user.name);
        if !crate::store::valid_user_name(&user.name) {
            return Err(invalid(
                entity,
                "the name must be 1 to 200 characters, without surrounding spaces",
            ));
        }
        if user.name == crate::store::ADMIN {
            return Err(invalid(
                entity,
                "`admin` is the Admin's name, not a seedable User",
            ));
        }
        for rule in user.rules.iter().flatten() {
            if let Some(path) = &rule.path {
                crate::access::normalise_path(path)
                    .map_err(|e| invalid(entity.clone(), &e.to_string()))?;
            }
        }
    }
    Ok(())
}

/// Installs a Database's seeded Index where the Server reads it, only when
/// the Database has no Index yet: a restart must never replace an Index that
/// an Update has since made newer.
pub fn install_indexes(seed: &Seed, data_dir: &Path) -> Result<(), StartError> {
    for db in &seed.databases {
        let Some(src) = &db.index_source else {
            continue;
        };
        let dest = locate64_core::index_path(data_dir, &db.name);
        if dest.exists() {
            continue;
        }
        let tmp = dest.with_extension("l64.tmp");
        std::fs::copy(src, &tmp)?;
        std::fs::rename(&tmp, &dest)?;
    }
    Ok(())
}

fn seed_error(entity: &str, problem: impl std::fmt::Display) -> StartError {
    StartError::Seed {
        entity: entity.into(),
        problem: problem.to_string(),
    }
}

/// The part of an environment variable name that identifies a Database:
/// upper case, every character outside letters and digits becomes `_`.
fn env_key(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// The most Updates that may be configured to run at once.
const MAX_CONCURRENT_UPDATES_LIMIT: u64 = 64;

type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// A string from a table of the seed file, for `entity` (no environment
/// variable involved).
fn take_file_string(
    table: &mut toml::Table,
    key: &str,
    entity: &str,
) -> Result<Option<String>, StartError> {
    match table.remove(key) {
        None => Ok(None),
        Some(toml::Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(seed_error(entity, format!("`{key}` must be a string"))),
    }
}

fn take_string(
    table: &mut toml::Table,
    key: &str,
    env_name: &str,
    default: impl std::fmt::Display,
    rd: &mut Reader,
) -> Result<Option<String>, StartError> {
    take_string_as(table, key, env_name, Some(default.to_string()), rd, false)
}

/// Like [`take_string`], for a secret: the debug lines that show how a
/// setting was resolved say only whether it is set.
fn take_secret_string(
    table: &mut toml::Table,
    key: &str,
    env_name: &str,
    rd: &mut Reader,
) -> Result<Option<String>, StartError> {
    take_string_as(table, key, env_name, Some("unset".to_string()), rd, true)
}

fn take_string_as(
    table: &mut toml::Table,
    key: &str,
    env_name: &str,
    default: Option<String>,
    rd: &mut Reader,
    secret: bool,
) -> Result<Option<String>, StartError> {
    rd.note_taken(table, key, env_name, default, secret);
    let from_file = match table.remove(key) {
        None => None,
        Some(toml::Value::String(s)) => Some(s),
        Some(_) => return Err(seed_error("seed file", format!("`{key}` must be a string"))),
    };
    Ok(rd.var(env_name).or(from_file))
}

/// Where `key`/`env_name` would take their value from: the variable, else the
/// seed file's key, else the default. Call before the value is taken.
fn source_of(table: &toml::Table, key: &str, env_name: &str, env: Env) -> crate::SettingSource {
    if env(env_name).is_some() {
        crate::SettingSource::Env(env_name.to_string())
    } else if table.contains_key(key) {
        crate::SettingSource::SeedFile
    } else {
        crate::SettingSource::Default
    }
}

/// What an error names as the origin of a value: the variable when it is set,
/// else the seed file's key.
fn setting_origin(rd: &Reader, key: &str, var: &str) -> String {
    if rd.var(var).is_some() {
        var.to_string()
    } else {
        format!("seed file `{key}`")
    }
}

fn parse_bool(entity: &str, text: &str) -> Result<bool, StartError> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(seed_error(entity, "expected `true` or `false`")),
    }
}

/// Applies the `LOCATE64_DATABASE_<NAME>_*` variables of one Database to its
/// table of the seed file (created when the file does not define it).
/// Returns whether a variable of the Database's definition is set, and
/// whether its schedule variable is.
fn apply_database_env(
    databases: &mut toml::Table,
    name: &str,
    env: Env,
) -> Result<(bool, bool), StartError> {
    let key = env_key(name);
    let var = |suffix: &str| format!("LOCATE64_DATABASE_{key}_{suffix}");
    let roots = env(&var("ROOTS"));
    let exclude = env(&var("EXCLUDE"));
    let transform = env(&var("TRANSFORM"));
    let one_fs = env(&var("ONE_FILESYSTEM"));
    let schedule = env(&var("SCHEDULE"));
    let definition_set = [&roots, &exclude, &transform, &one_fs]
        .iter()
        .any(|v| v.is_some());
    let schedule_set = schedule.is_some();
    let db = databases
        .entry(name)
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or_else(|| seed_error(&format!("database `{name}`"), "must be a table"))?;
    if let Some(text) = roots {
        // `scan[=published]` entries separated by `;`
        let list = text
            .split(';')
            .filter(|e| !e.trim().is_empty())
            .map(|entry| {
                let mut t = toml::Table::new();
                match entry.split_once('=') {
                    Some((scan, published)) => {
                        t.insert("scan_path".into(), scan.trim().into());
                        t.insert("published_path".into(), published.trim().into());
                    }
                    None => {
                        t.insert("scan_path".into(), entry.trim().into());
                    }
                }
                toml::Value::Table(t)
            })
            .collect();
        db.insert("roots".into(), toml::Value::Array(list));
    }
    if let Some(text) = exclude {
        if !matches!(db.get("roots"), Some(toml::Value::Array(r)) if !r.is_empty()) {
            return Err(seed_error(
                &format!("database `{name}`"),
                format!("{} is set but the database has no roots", var("EXCLUDE")),
            ));
        }
        let globs: Vec<toml::Value> = text
            .split(',')
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(|g| g.into())
            .collect();
        if let Some(toml::Value::Array(roots)) = db.get_mut("roots") {
            for r in roots.iter_mut().filter_map(|r| r.as_table_mut()) {
                r.insert("exclude".into(), toml::Value::Array(globs.clone()));
            }
        }
    }
    if let Some(t) = transform {
        db.insert("transform".into(), t.into());
    }
    if let Some(text) = schedule {
        db.insert("schedule".into(), text.into());
    }
    if let Some(b) = one_fs {
        db.insert(
            "one_filesystem".into(),
            parse_bool(&format!("database `{name}`"), &b)?.into(),
        );
    }
    Ok((definition_set, schedule_set))
}

fn entity_of(e: &locate64_core::ConfigError) -> (String, String) {
    use locate64_core::ConfigError::*;
    match e {
        Syntax(msg) => ("seed file".into(), msg.clone()),
        InvalidRemap { server, .. } => (format!("server `{server}`"), e.to_string()),
        InvalidGlobalExclusion { .. } => ("global exclusion list".into(), e.to_string()),
        Invalid {
            database,
            root: None,
            problem,
            ..
        } => (format!("database `{database}`"), problem.clone()),
        Invalid {
            database,
            root: Some(root),
            problem,
            ..
        } => (
            format!("database `{database}`, root `{root}`"),
            problem.clone(),
        ),
    }
}

/// `[users.<name>]` tables of the seed file: `password`, `disabled`, and
/// `[[users.<name>.rules]]` with `database`, optional `path` (a Published
/// path; absent means the whole Database), `effect` (`allow` or `deny`,
/// default `allow`) and `permission` (`metadata` or `content`, default
/// `metadata`).
fn take_users(table: &mut toml::Table) -> Result<Vec<crate::SeedUser>, StartError> {
    use crate::{Effect, Permission, SeedRule, SeedUser};
    let users = match table.remove("users") {
        None => return Ok(Vec::new()),
        Some(toml::Value::Table(t)) => t,
        Some(_) => return Err(seed_error("seed file", "`users` must be a table")),
    };
    let mut out = Vec::new();
    for (name, value) in users {
        let entity = format!("user `{name}`");
        let toml::Value::Table(mut t) = value else {
            return Err(seed_error(&entity, "must be a table"));
        };
        let password = take_file_string(&mut t, "password", &entity)?.filter(|p| !p.is_empty());
        let disabled = match t.remove("disabled") {
            None => None,
            Some(toml::Value::Boolean(b)) => Some(b),
            Some(_) => return Err(seed_error(&entity, "`disabled` must be true or false")),
        };
        let rules = match t.remove("rules") {
            None => None,
            Some(toml::Value::Array(list)) => {
                let mut rules = Vec::new();
                for rule in list {
                    let toml::Value::Table(mut r) = rule else {
                        return Err(seed_error(&entity, "each rule must be a table"));
                    };
                    let database = take_file_string(&mut r, "database", &entity)?
                        .ok_or_else(|| seed_error(&entity, "a rule needs a `database`"))?;
                    let path = take_file_string(&mut r, "path", &entity)?;
                    let effect = match take_file_string(&mut r, "effect", &entity)?.as_deref() {
                        None => Effect::Allow,
                        Some(e) => Effect::parse(e).ok_or_else(|| {
                            seed_error(&entity, "`effect` must be `allow` or `deny`")
                        })?,
                    };
                    let permission =
                        match take_file_string(&mut r, "permission", &entity)?.as_deref() {
                            None => Permission::Metadata,
                            Some(p) => Permission::parse(p).ok_or_else(|| {
                                seed_error(&entity, "`permission` must be `metadata` or `content`")
                            })?,
                        };
                    rules.push(SeedRule {
                        database,
                        path,
                        effect,
                        permission,
                    });
                }
                Some(rules)
            }
            Some(_) => return Err(seed_error(&entity, "`rules` must be an array of tables")),
        };
        out.push(SeedUser {
            name,
            password,
            disabled,
            rules,
        });
    }
    Ok(out)
}

/// A positive whole number from the seed file or its variable.
fn take_count(
    table: &mut toml::Table,
    key: &str,
    env_name: &str,
    default: impl std::fmt::Display,
    rd: &mut Reader,
) -> Result<Option<u64>, StartError> {
    take_whole(table, key, env_name, default.to_string(), rd, false)
}

/// A positive whole number of at most `max`; `unit` names what it counts in
/// the error for a larger one.
fn take_capped_count(
    table: &mut toml::Table,
    key: &str,
    env_name: &str,
    default: impl std::fmt::Display,
    rd: &mut Reader,
    max: u64,
    unit: &str,
) -> Result<Option<u64>, StartError> {
    let from_env = rd.var(env_name).is_some();
    let n = take_count(table, key, env_name, default, rd)?;
    match n {
        Some(n) if n > max => Err(seed_error(
            if from_env { env_name } else { key },
            format!("{n} is above the limit of {max} {unit}"),
        )),
        n => Ok(n),
    }
}

/// A whole number, zero included, from the seed file or its variable.
fn take_count_or_zero(
    table: &mut toml::Table,
    key: &str,
    env_name: &str,
    default: impl std::fmt::Display,
    rd: &mut Reader,
) -> Result<Option<u64>, StartError> {
    take_whole(table, key, env_name, default.to_string(), rd, true)
}

fn take_whole(
    table: &mut toml::Table,
    key: &str,
    env_name: &str,
    default: String,
    rd: &mut Reader,
    allow_zero: bool,
) -> Result<Option<u64>, StartError> {
    rd.note_taken(table, key, env_name, Some(default), false);
    let (entity, text) = match (rd.var(env_name), table.remove(key)) {
        (Some(v), _) => (env_name.to_string(), v),
        (None, Some(toml::Value::Integer(n))) => (format!("seed file `{key}`"), n.to_string()),
        (None, Some(_)) => {
            return Err(seed_error(
                "seed file",
                format!("`{key}` must be a whole number"),
            ));
        }
        (None, None) => return Ok(None),
    };
    match text.trim().parse::<u64>() {
        Ok(n) if n > 0 || allow_zero => Ok(Some(n)),
        _ if allow_zero => Err(seed_error(&entity, "expected a whole number")),
        _ => Err(seed_error(&entity, "expected a positive whole number")),
    }
}

/// A true/false setting from the seed file or its variable.
fn take_bool(
    table: &mut toml::Table,
    key: &str,
    env_name: &str,
    default: bool,
    rd: &mut Reader,
) -> Result<Option<bool>, StartError> {
    rd.note_taken(
        table,
        key,
        env_name,
        Some(if default { "on" } else { "off" }.to_string()),
        false,
    );
    match (rd.var(env_name), table.remove(key)) {
        (Some(v), _) => parse_bool(env_name, &v).map(Some),
        (None, Some(toml::Value::Boolean(b))) => Ok(Some(b)),
        (None, Some(_)) => Err(seed_error(
            "seed file",
            format!("`{key}` must be true or false"),
        )),
        (None, None) => Ok(None),
    }
}

/// The forward-auth settings: `trusted_header`, `trusted_proxies`
/// (comma-separated addresses and CIDR ranges; empty trusts nobody) and
/// `trusted_header_auto_create`.
fn take_header_auth(
    table: &mut toml::Table,
    rd: &mut Reader,
) -> Result<(crate::HeaderAuth, crate::TrustedProxies), StartError> {
    let header = take_string(
        table,
        "trusted_header",
        "LOCATE64_TRUSTED_HEADER",
        "none",
        rd,
    )?
    .map(|h| h.trim().to_string())
    .filter(|h| !h.is_empty());
    let proxies = take_string(
        table,
        "trusted_proxies",
        "LOCATE64_TRUSTED_PROXIES",
        "none",
        rd,
    )?;
    let auto_create = take_bool(
        table,
        "trusted_header_auto_create",
        "LOCATE64_TRUSTED_HEADER_AUTO_CREATE",
        false,
        rd,
    )?;
    let trusted = match proxies {
        None => crate::TrustedProxies::default(),
        Some(list) => {
            crate::TrustedProxies::parse(&list).map_err(|e| seed_error("trusted_proxies", e))?
        }
    };
    let header_auth = crate::HeaderAuth::new(header.as_deref(), auto_create.unwrap_or(false))
        .map_err(|e| seed_error("trusted_header", e))?;
    Ok((header_auth, trusted))
}

/// A trimmed, non-empty string setting.
fn trimmed(
    table: &mut toml::Table,
    key: &str,
    var: &str,
    default: &str,
    rd: &mut Reader,
) -> Result<Option<String>, StartError> {
    Ok(take_string(table, key, var, default, rd)?
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty()))
}

pub(crate) fn public_url_reason(reason: &str) -> &'static str {
    match reason {
        "scheme" => "it must start with http:// or https://",
        "query_or_fragment" => "it must have no query or fragment",
        _ => "it must be a complete address such as https://example.com/files",
    }
}

/// The OIDC settings: `oidc_issuer` switches OIDC on and needs
/// `oidc_client_id`; the callback address comes from `oidc_redirect_url`, the
/// Public URL or the request; the rest is optional. `None` when no issuer is set.
fn take_oidc(
    table: &mut toml::Table,
    rd: &mut Reader,
    base_path: &crate::BasePath,
) -> Result<Option<crate::OidcSettings>, StartError> {
    let issuer = trimmed(table, "oidc_issuer", "LOCATE64_OIDC_ISSUER", "none", rd)?;
    let client_id = trimmed(
        table,
        "oidc_client_id",
        "LOCATE64_OIDC_CLIENT_ID",
        "none",
        rd,
    )?;
    let client_secret = take_secret_string(
        table,
        "oidc_client_secret",
        "LOCATE64_OIDC_CLIENT_SECRET",
        rd,
    )?;
    let external_url = trimmed(
        table,
        "oidc_external_url",
        "LOCATE64_OIDC_EXTERNAL_URL",
        "none",
        rd,
    )?;
    let redirect_url = trimmed(
        table,
        "oidc_redirect_url",
        "LOCATE64_OIDC_REDIRECT_URL",
        "none",
        rd,
    )?;
    let scopes = trimmed(table, "oidc_scopes", "LOCATE64_OIDC_SCOPES", "none", rd)?;
    let user_claim = trimmed(
        table,
        "oidc_user_claim",
        "LOCATE64_OIDC_USER_CLAIM",
        "none",
        rd,
    )?;
    let admin_group = trimmed(
        table,
        "oidc_admin_group",
        "LOCATE64_OIDC_ADMIN_GROUP",
        "none",
        rd,
    )?;
    let auto_create = take_bool(
        table,
        "oidc_auto_create",
        "LOCATE64_OIDC_AUTO_CREATE",
        false,
        rd,
    )?;
    let ca_file = trimmed(table, "oidc_ca_file", "LOCATE64_OIDC_CA_FILE", "none", rd)?;
    let allow_http = take_bool(
        table,
        "oidc_allow_http",
        "LOCATE64_OIDC_ALLOW_HTTP",
        false,
        rd,
    )?;
    let provider_logout = take_bool(
        table,
        "oidc_provider_logout",
        "LOCATE64_OIDC_PROVIDER_LOGOUT",
        true,
        rd,
    )?;
    let Some(issuer) = issuer else {
        let stray = client_id.is_some()
            || client_secret.is_some()
            || external_url.is_some()
            || redirect_url.is_some()
            || scopes.is_some()
            || user_claim.is_some()
            || admin_group.is_some()
            || ca_file.is_some()
            || allow_http == Some(true)
            || auto_create == Some(true)
            // stray means set away from the default: on for the switches that
            // default off, off for this one that defaults on
            || provider_logout == Some(false);
        return if stray {
            Err(seed_error(
                "oidc_issuer",
                "OIDC settings are present but `oidc_issuer` is not set",
            ))
        } else {
            Ok(None)
        };
    };
    let settings = crate::OidcSettings {
        issuer,
        client_id: client_id.unwrap_or_default(),
        client_secret: client_secret.filter(|s| !s.is_empty()),
        external_url,
        redirect_url,
        scopes: scopes
            .map(|s| {
                s.split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|p| !p.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        user_claim: user_claim.unwrap_or_default(),
        admin_group: admin_group.unwrap_or_default(),
        auto_create: auto_create.unwrap_or(false),
        allow_http: allow_http.unwrap_or(false),
        ca_file: ca_file.map(Into::into),
        provider_logout: provider_logout.unwrap_or(true),
    };
    settings
        .validate(base_path)
        .map_err(|e| seed_error("oidc", e))?;
    Ok(Some(settings))
}

/// The Cloudflare Access settings: `cloudflare_access_team` switches it on
/// and needs `cloudflare_access_aud`, and the reverse. `None` when neither
/// is set.
fn take_cloudflare_access(
    table: &mut toml::Table,
    rd: &mut Reader,
) -> Result<Option<crate::CloudflareAccessSettings>, StartError> {
    let team = trimmed(
        table,
        "cloudflare_access_team",
        "LOCATE64_CLOUDFLARE_ACCESS_TEAM",
        "none",
        rd,
    )?;
    let audience = trimmed(
        table,
        "cloudflare_access_aud",
        "LOCATE64_CLOUDFLARE_ACCESS_AUD",
        "none",
        rd,
    )?;
    let auto_create = take_bool(
        table,
        "cloudflare_access_auto_create",
        "LOCATE64_CLOUDFLARE_ACCESS_AUTO_CREATE",
        false,
        rd,
    )?;
    let (team, audience) = match (team, audience) {
        (Some(team), Some(audience)) => (team, audience),
        (None, None) => {
            if auto_create.is_some() {
                tracing::warn!(
                    "warning: `cloudflare_access_auto_create` is set but Cloudflare Access is off (no team and audience), so it does nothing",
                );
            }
            return Ok(None);
        }
        (None, Some(_)) => {
            return Err(seed_error(
                "cloudflare_access_aud",
                "`cloudflare_access_aud` is set but `cloudflare_access_team` is not; they are set together",
            ));
        }
        (_, None) => {
            return Err(seed_error(
                "cloudflare_access_aud",
                "`cloudflare_access_team` is set but `cloudflare_access_aud` is not; they are set together",
            ));
        }
    };
    let settings = crate::CloudflareAccessSettings {
        team,
        audience,
        auto_create: auto_create.unwrap_or(false),
        certs_url: None,
    };
    // the team is checked and lower-cased when the Server starts
    Ok(Some(settings))
}

/// The TLS setting: `off` serves plain HTTP; `tls_cert` and `tls_key` name
/// the PEM files to use; with neither, a self-signed certificate is kept in
/// the data directory.
fn take_tls(table: &mut toml::Table, rd: &mut Reader) -> Result<crate::Tls, StartError> {
    let mode = take_string(table, "tls", "LOCATE64_TLS", "self-signed", rd)?;
    let cert = take_string(table, "tls_cert", "LOCATE64_TLS_CERT", "none", rd)?;
    let key = take_string(table, "tls_key", "LOCATE64_TLS_KEY", "none", rd)?;
    if let Some(mode) = &mode {
        if mode.trim().eq_ignore_ascii_case("off") {
            if cert.is_some() || key.is_some() {
                return Err(seed_error(
                    "tls",
                    "`tls` is `off`, so `tls_cert` and `tls_key` would be ignored; remove one side",
                ));
            }
            return Ok(crate::Tls::Off);
        }
        return Err(seed_error("tls", format!("`{mode}` is not `off`")));
    }
    match (cert, key) {
        (Some(cert), Some(key)) => Ok(crate::Tls::Files {
            cert: cert.into(),
            key: key.into(),
        }),
        (None, None) => Ok(crate::Tls::SelfSigned),
        _ => Err(seed_error(
            "tls_cert",
            "`tls_cert` and `tls_key` must be set together",
        )),
    }
}

/// The most bytes a text preview may be set to decode (16 MiB).
const MAX_TEXT_PREVIEW_BYTES: u64 = 16 * 1024 * 1024;

/// The most entries an archive listing may be set to return.
const MAX_ARCHIVE_LISTING_ENTRIES: u64 = 100_000;
const MAX_THUMBNAIL_CACHE_BYTES: u64 = 1 << 40;
const MAX_THUMBNAIL_SOURCE_BYTES: u64 = 4 << 30;
const MAX_THUMBNAIL_CONCURRENCY: u64 = 16;
const MAX_THUMBNAIL_TIMEOUT_SECONDS: u64 = 600;
const MAX_THUMBNAIL_NEGATIVE_TTL_SECONDS: u64 = 30 * 24 * 3600;

/// Resolves the Server's settings from an optional seed file and the
/// environment; a variable beats the file's value for the same setting.
///
/// - `LOCATE64_DATA_DIR` / `data_dir`, `LOCATE64_BIND` / `bind`,
///   `LOCATE64_ADMIN_PASSWORD` / `admin_password`;
/// - `LOCATE64_EXCLUDE` / `exclude` (the Global exclusion list; the variable
///   is comma-separated, and one without a pattern means unset). A list
///   either sets is stored on every start and read-only in the Admin API;
///   when it is later removed, the last stored list stays and becomes
///   editable;
/// - `LOCATE64_PUBLIC_URL` / `public_url` (the complete address people use
///   to reach the web UI, ADR 0017; `oidc_external_url` plus the base path
///   is read as an alias when it is not set; stated, it locks the Admin's
///   field);
/// - `LOCATE64_GUEST_ACCESS` / `guest_access` (whether a request without
///   credentials is served as the Guest, default off; stated, it wins on
///   every start);
/// - `LOCATE64_SERVER_NAME` / `server_name` (the Server's name in
///   `GET /api/v1/server-info`; default the host a request came in on);
/// - `LOCATE64_MAX_HITS` / `max_hits` (Hits kept per search, default 1000000),
///   `LOCATE64_RESULT_TTL_SECONDS` / `result_ttl_seconds` (how long a search
///   result stays available for later pages, default 300),
///   `LOCATE64_MAX_STORED_HITS` / `max_stored_hits` (Hits held by all kept
///   results together, default 2000000),
///   `LOCATE64_STREAM_THRESHOLD_MS` / `stream_threshold_ms` (how long a search
///   may run before the response becomes an NDJSON stream, default 1000, 0
///   streams every search that does not opt out),
///   `LOCATE64_MAX_CONCURRENT_SEARCHES_PER_USER` /
///   `max_concurrent_searches_per_user` (searches one User may have running
///   at once, default 4),
///   `LOCATE64_GUEST_SEARCHES_PER_MINUTE` / `guest_searches_per_minute` (new
///   searches one address may start per minute as the Guest, default 60),
///   `LOCATE64_GUEST_STREAMS` / `guest_streams` (streaming searches one
///   address may hold open at once as the Guest, default 2) and
///   `LOCATE64_GUEST_CONTENT_BYTES_PER_MINUTE` /
///   `guest_content_bytes_per_minute` (bytes of previews, thumbnails and
///   downloads sent to one address per minute as the Guest, default
///   268435456); each 0 for no limit,
///   `LOCATE64_VIEW_CACHE_VIEWS` / `view_cache_views` (filtered views the
///   Rule-set view cache keeps, default 64, at least 1; its size, entries and
///   evictions are on `GET /api/v1/admin/metrics`),
///   `LOCATE64_EXPORT_CACHE_BYTES` / `export_cache_bytes` (stored Chunk
///   bytes a Rule set's Exports reference; over it the least recently used
///   Rule set is evicted at once with its Chunks, unless it was used within
///   the grace period, default 2147483648 (2 GiB), at least 1; also
///   under `export_cache` in the metrics),
///   `LOCATE64_EXPORT_RETAINED_VERSIONS` / `export_retained_versions` (Index
///   versions per Database whose Chunk lists are kept, default 3, at least
///   1; after an Update the Chunks no kept list uses are deleted, see
///   `chunk_store` in the metrics) and `LOCATE64_EXPORT_GC_GRACE_SECONDS` /
///   `export_gc_grace_seconds` (how long a Chunk must be untouched before it
///   may be deleted, default 3600, 0 allowed),
///   `LOCATE64_SSE_KEEPALIVE_SECONDS` / `sse_keepalive_seconds` (a push-event
///   stream silent for this long gets a keepalive comment, default 15, at
///   least 1), `LOCATE64_SSE_MAX_STREAMS_PER_USER` /
///   `sse_max_streams_per_user` (event streams one User may hold at once,
///   default 8);
/// - `LOCATE64_TEXT_PREVIEW_BYTES` / `text_preview_bytes` (bytes of a file a
///   text preview decodes, default 65536, at least 1, at most 16 MiB);
/// - `LOCATE64_ARCHIVE_LISTING_ENTRIES` / `archive_listing_entries` (entries
///   of an archive a preview lists, default 1000, at least 1, at most
///   100000);
/// - `LOCATE64_THUMBNAIL_CACHE_BYTES` / `thumbnail_cache_bytes` (disk the
///   thumbnail cache may use, default 1 GiB, at most 1 TiB),
///   `LOCATE64_THUMBNAIL_MAX_SOURCE_BYTES` / `thumbnail_max_source_bytes`
///   (largest image file thumbnailed, default 64 MiB, at most 4 GiB),
///   `LOCATE64_THUMBNAIL_CONCURRENCY` / `thumbnail_concurrency` (thumbnails
///   generated at once, default 2, at most 16),
///   `LOCATE64_THUMBNAIL_TIMEOUT_SECONDS` / `thumbnail_timeout_seconds`
///   (default 10, at most 600) and `LOCATE64_THUMBNAIL_NEGATIVE_TTL_SECONDS` /
///   `thumbnail_negative_ttl_seconds` (how long a failure is remembered,
///   default 3600, at most 30 days); each at least 1;
/// - `LOCATE64_LOG` / `log_level` (a log level, `error` to `trace`, or a
///   `tracing` filter such as `debug,hyper=info`; the default is `info`;
///   `locate64 -v`, `-vv` and `-q` win over it);
/// - `LOCATE64_FFMPEG_PATH` / `ffmpeg_path` (the ffmpeg executable for video
///   thumbnails, default `ffmpeg` from `PATH`; probed once at start-up;
///   it runs with an empty environment but for `LD_LIBRARY_PATH`) and
///   `LOCATE64_SVG_RENDERER_PATH` / `svg_renderer_path` (the
///   command that rasterizes SVGs, default empty: the Server's own
///   executable in its hidden `__svg-render` mode);
/// - `LOCATE64_CLOUDFLARED_PATH` / `cloudflared_path` (the cloudflared
///   executable the Tunnel runs, default `cloudflared` from `PATH`);
/// - `LOCATE64_DATABASES`: comma-separated names of Databases to define or
///   override, besides those in the file (`[databases.<name>]`);
/// - per Database, with `<NAME>` upper-cased and non-alphanumerics as `_`:
///   `LOCATE64_DATABASE_<NAME>_ROOTS` (`scan[=published]` entries separated
///   by `;`, replaces the file's roots; so `=` and `;` cannot appear in
///   paths given this way, use the seed file for such paths), `_EXCLUDE` (comma-separated globs
///   for every root), `_TRANSFORM`, `_ONE_FILESYSTEM`, `_SCHEDULE`
///   (`every <n>m|h|d` or a five-field cron expression in UTC; `schedule` in the
///   file);
/// - `LOCATE64_MAX_CONCURRENT_UPDATES` / `max_concurrent_updates` (Updates
///   running at once across Databases, default 2, at most 64);
/// - `LOCATE64_TLS` / `tls` (only `off` is accepted: plain HTTP, for a proxy
///   or a LAN; unset means TLS), `LOCATE64_TLS_CERT` / `tls_cert` and
///   `LOCATE64_TLS_KEY` / `tls_key` (PEM files, set together; without them
///   a self-signed certificate is generated in the data directory and its
///   fingerprint logged);
/// - `LOCATE64_BASE_PATH` / `base_path` (a prefix such as `/locate64` for every
///   route, default none: the root);
/// - `LOCATE64_TRUSTED_HEADER` / `trusted_header` (the header, e.g.
///   `Remote-User`, that names the User signed in by a forward-auth proxy;
///   unset means header authentication is off),
///   `LOCATE64_TRUSTED_PROXIES` / `trusted_proxies` (comma-separated
///   addresses and CIDR ranges, IPv4 or IPv6, of the peers allowed to send
///   that header and `X-Forwarded-For`; the Docker image defaults it to
///   `172.16.0.0/12`; an empty variable counts as unset, so the seed file
///   decides and with no file key nobody is trusted; a whitespace-only
///   variable or `trusted_proxies = ""` trusts nobody; in Docker the
///   image default overrides a file key, so narrow it with the variable;
///   an empty entry in a non-empty list is an error). With header auth on, the proxy must set
///   or clear the header on every route, or a client can send it and be
///   any User (the header value `admin` is the Admin; names match
///   case-sensitively); narrow the list to the proxy's own network, since
///   `172.16.0.0/12` covers every Docker bridge, and never publish the
///   Server's port directly,
///   `LOCATE64_TRUSTED_HEADER_AUTO_CREATE` / `trusted_header_auto_create`
///   (a header User who does not exist is created on first sign-in instead
///   of refused, default false);
/// - OIDC sign-in, off unless `LOCATE64_OIDC_ISSUER` / `oidc_issuer` (the
///   provider's issuer URL; discovery reads its
///   `/.well-known/openid-configuration`) is set, which then also needs
///   `LOCATE64_OIDC_CLIENT_ID` / `oidc_client_id`. The redirect is the
///   Public URL plus `/api/v1/oidc/callback` (the old
///   `LOCATE64_OIDC_EXTERNAL_URL` / `oidc_external_url` is its alias), or the
///   whole URL in `LOCATE64_OIDC_REDIRECT_URL` / `oidc_redirect_url`, which
///   wins. Register
///   that redirect URL with the provider. Optional:
///   `LOCATE64_OIDC_CLIENT_SECRET` / `oidc_client_secret` (none for a public
///   client; never logged), `LOCATE64_OIDC_SCOPES` / `oidc_scopes` (space or
///   comma separated; `openid` is always asked for), `LOCATE64_OIDC_USER_CLAIM`
///   / `oidc_user_claim` (the ID token claim that names the User, default
///   `sub`, which is stable and cannot be chosen by the user; `email` is
///   accepted when the provider marks it verified; `preferred_username` is
///   only safe where users cannot pick or change it, since whoever holds a
///   name signs in as that User; names match case-sensitively and no name
///   makes the Admin: a token mapping to `admin` is refused),
///   `LOCATE64_OIDC_ADMIN_GROUP` / `oidc_admin_group` (a group name; an ID
///   token whose `groups` claim, an array of strings, holds exactly it signs
///   in as the Admin, audited with the group and the token's `sub`; empty or
///   unset: no group does), `LOCATE64_OIDC_AUTO_CREATE` /
///   `oidc_auto_create` (create a User on first sign-in instead of refusing,
///   default false), `LOCATE64_OIDC_ALLOW_HTTP` / `oidc_allow_http` (the
///   issuer and the endpoints it announces must be `https` unless they are
///   on a loopback host or this is true, default false),
///   `LOCATE64_OIDC_CA_FILE` / `oidc_ca_file` (a PEM file of extra CA
///   certificates to trust besides the bundled web roots, for a provider
///   behind a private CA), and `LOCATE64_OIDC_PROVIDER_LOGOUT` /
///   `oidc_provider_logout` (signing out of a browser session from an OIDC
///   sign-in also ends the provider's session, by OIDC RP-Initiated Logout,
///   when the provider announces an `end_session_endpoint`; default true,
///   false ends only the Server's session; the post-logout address
///   `<Public URL>/?signed-out` must be registered at the provider). ID
///   tokens must be signed with RS256. Sign-in
///   starts at `GET /api/v1/oidc/login`;
/// - `LOCATE64_SHUTDOWN_GRACE_SECONDS` / `shutdown_grace_seconds` (how long a
///   shutdown lets requests and Updates finish, default 10).
///
/// Audit records (sign-ins, User and Access-rule changes, API tokens,
/// Updates) are written as one JSON line each to stderr, next to the
/// operational log; they have no setting here, and carry no secrets.
/// Trusted-header authentication is per request and is not audited as a
/// sign-in; only the creation of a User by it is recorded, and a header
/// that names nobody who may sign in (once a minute per name).
///
/// The Database part is validated by the core `Config`.
///
/// An empty variable counts as unset. `_EXCLUDE` applies to every Root of
/// the Database, so per-Root exclusions can only be set in the seed file.
pub fn resolve(
    seed_toml: Option<&str>,
    raw_env: Env,
    data_dir_override: Option<(std::path::PathBuf, crate::SettingSource)>,
    seed_file: Option<std::path::PathBuf>,
) -> Result<crate::ServerOptions, StartError> {
    let env: Env = &|k| raw_env(k).filter(|v| !v.is_empty());
    let mut table: toml::Table = match seed_toml {
        Some(text) => text
            .parse()
            .map_err(|e: toml::de::Error| seed_error("seed file", e.message()))?,
        None => toml::Table::new(),
    };
    let mut rd = Reader::new(env);
    let mut sources = crate::SettingSources {
        data_dir: source_of(&table, "data_dir", "LOCATE64_DATA_DIR", env),
        bind: source_of(&table, "bind", "LOCATE64_BIND", env),
        base_path: source_of(&table, "base_path", "LOCATE64_BASE_PATH", env),
        tls: source_of(&table, "tls", "LOCATE64_TLS", env),
        tls_cert: source_of(&table, "tls_cert", "LOCATE64_TLS_CERT", env),
        tls_key: source_of(&table, "tls_key", "LOCATE64_TLS_KEY", env),
        tunnel_token: source_of(&table, "tunnel_token", "LOCATE64_TUNNEL_TOKEN", env),
        tunnel_bind: source_of(&table, "tunnel_bind", "LOCATE64_TUNNEL_BIND", env),
        seed_file: None,
        layers: Vec::new(),
    };
    let data_dir = take_string_as(
        &mut table,
        "data_dir",
        "LOCATE64_DATA_DIR",
        default_server_data_dir().map(|d| d.display().to_string()),
        &mut rd,
        false,
    )?;
    let bind = take_string(&mut table, "bind", "LOCATE64_BIND", DEFAULT_BIND, &mut rd)?;
    let admin_password = take_secret_string(
        &mut table,
        "admin_password",
        "LOCATE64_ADMIN_PASSWORD",
        &mut rd,
    )?;
    let tunnel_token =
        take_secret_string(&mut table, "tunnel_token", "LOCATE64_TUNNEL_TOKEN", &mut rd)?
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
    let tunnel_bind = take_string(
        &mut table,
        "tunnel_bind",
        "LOCATE64_TUNNEL_BIND",
        crate::DEFAULT_TUNNEL_BIND,
        &mut rd,
    )?;
    let mut cloudflared = crate::CloudflaredSettings::default();
    if let Some(path) = take_string(
        &mut table,
        "cloudflared_path",
        "LOCATE64_CLOUDFLARED_PATH",
        &cloudflared.path,
        &mut rd,
    )? {
        cloudflared.path = path;
    }
    let admin_password_from_env = rd.var("LOCATE64_ADMIN_PASSWORD").is_some();

    let mut search = crate::SearchSettings::default();
    if let Some(n) = take_count(
        &mut table,
        "max_hits",
        "LOCATE64_MAX_HITS",
        search.max_hits,
        &mut rd,
    )? {
        search.max_hits = usize::try_from(n).unwrap_or(usize::MAX);
    }
    if let Some(n) = take_count(
        &mut table,
        "result_ttl_seconds",
        "LOCATE64_RESULT_TTL_SECONDS",
        search.result_ttl.as_secs(),
        &mut rd,
    )? {
        search.result_ttl = std::time::Duration::from_secs(n);
    }

    if let Some(n) = take_count(
        &mut table,
        "max_stored_hits",
        "LOCATE64_MAX_STORED_HITS",
        search.max_stored_hits,
        &mut rd,
    )? {
        search.max_stored_hits = usize::try_from(n).unwrap_or(usize::MAX);
    }
    if let Some(n) = take_count_or_zero(
        &mut table,
        "stream_threshold_ms",
        "LOCATE64_STREAM_THRESHOLD_MS",
        search.stream_threshold.as_millis(),
        &mut rd,
    )? {
        search.stream_threshold = std::time::Duration::from_millis(n);
    }
    if let Some(n) = take_count(
        &mut table,
        "max_concurrent_searches_per_user",
        "LOCATE64_MAX_CONCURRENT_SEARCHES_PER_USER",
        search.max_concurrent_searches_per_user,
        &mut rd,
    )? {
        search.max_concurrent_searches_per_user = usize::try_from(n).unwrap_or(usize::MAX);
    }
    if let Some(n) = take_count_or_zero(
        &mut table,
        "guest_searches_per_minute",
        "LOCATE64_GUEST_SEARCHES_PER_MINUTE",
        search.guest_searches_per_minute,
        &mut rd,
    )? {
        search.guest_searches_per_minute = n;
    }
    if let Some(n) = take_count_or_zero(
        &mut table,
        "guest_streams",
        "LOCATE64_GUEST_STREAMS",
        search.guest_streams,
        &mut rd,
    )? {
        search.guest_streams = usize::try_from(n).unwrap_or(usize::MAX);
    }
    if let Some(n) = take_count_or_zero(
        &mut table,
        "guest_content_bytes_per_minute",
        "LOCATE64_GUEST_CONTENT_BYTES_PER_MINUTE",
        search.guest_content_bytes_per_minute,
        &mut rd,
    )? {
        search.guest_content_bytes_per_minute = n;
    }
    if let Some(n) = take_count(
        &mut table,
        "view_cache_views",
        "LOCATE64_VIEW_CACHE_VIEWS",
        search.view_cache_views,
        &mut rd,
    )? {
        search.view_cache_views = usize::try_from(n).unwrap_or(usize::MAX);
    }
    if let Some(n) = take_count(
        &mut table,
        "export_cache_bytes",
        "LOCATE64_EXPORT_CACHE_BYTES",
        search.export_cache_bytes,
        &mut rd,
    )? {
        search.export_cache_bytes = n;
    }
    if let Some(n) = take_count(
        &mut table,
        "export_retained_versions",
        "LOCATE64_EXPORT_RETAINED_VERSIONS",
        search.export_retained_versions,
        &mut rd,
    )? {
        search.export_retained_versions = usize::try_from(n).unwrap_or(usize::MAX);
    }
    if let Some(n) = take_count_or_zero(
        &mut table,
        "export_gc_grace_seconds",
        "LOCATE64_EXPORT_GC_GRACE_SECONDS",
        search.export_gc_grace.as_secs(),
        &mut rd,
    )? {
        search.export_gc_grace = std::time::Duration::from_secs(n);
    }
    let mut content = crate::ContentSettings::default();
    if let Some(n) = take_capped_count(
        &mut table,
        "text_preview_bytes",
        "LOCATE64_TEXT_PREVIEW_BYTES",
        content.text_preview_bytes,
        &mut rd,
        MAX_TEXT_PREVIEW_BYTES,
        "bytes",
    )? {
        content.text_preview_bytes = n as usize;
    }
    if let Some(n) = take_capped_count(
        &mut table,
        "archive_listing_entries",
        "LOCATE64_ARCHIVE_LISTING_ENTRIES",
        content.archive_listing_entries,
        &mut rd,
        MAX_ARCHIVE_LISTING_ENTRIES,
        "entries",
    )? {
        content.archive_listing_entries = n as usize;
    }
    if let Some(n) = take_capped_count(
        &mut table,
        "thumbnail_cache_bytes",
        "LOCATE64_THUMBNAIL_CACHE_BYTES",
        content.thumbnail_cache_bytes,
        &mut rd,
        MAX_THUMBNAIL_CACHE_BYTES,
        "bytes",
    )? {
        content.thumbnail_cache_bytes = n;
    }
    if let Some(n) = take_capped_count(
        &mut table,
        "thumbnail_max_source_bytes",
        "LOCATE64_THUMBNAIL_MAX_SOURCE_BYTES",
        content.thumbnail_max_source_bytes,
        &mut rd,
        MAX_THUMBNAIL_SOURCE_BYTES,
        "bytes",
    )? {
        content.thumbnail_max_source_bytes = n;
    }
    if let Some(n) = take_capped_count(
        &mut table,
        "thumbnail_concurrency",
        "LOCATE64_THUMBNAIL_CONCURRENCY",
        content.thumbnail_concurrency,
        &mut rd,
        MAX_THUMBNAIL_CONCURRENCY,
        "thumbnails",
    )? {
        content.thumbnail_concurrency = n as usize;
    }
    if let Some(n) = take_capped_count(
        &mut table,
        "thumbnail_timeout_seconds",
        "LOCATE64_THUMBNAIL_TIMEOUT_SECONDS",
        content.thumbnail_timeout.as_secs(),
        &mut rd,
        MAX_THUMBNAIL_TIMEOUT_SECONDS,
        "seconds",
    )? {
        content.thumbnail_timeout = std::time::Duration::from_secs(n);
    }
    if let Some(n) = take_capped_count(
        &mut table,
        "thumbnail_negative_ttl_seconds",
        "LOCATE64_THUMBNAIL_NEGATIVE_TTL_SECONDS",
        content.thumbnail_negative_ttl.as_secs(),
        &mut rd,
        MAX_THUMBNAIL_NEGATIVE_TTL_SECONDS,
        "seconds",
    )? {
        content.thumbnail_negative_ttl = std::time::Duration::from_secs(n);
    }
    let log_level = take_string(&mut table, "log_level", "LOCATE64_LOG", "info", &mut rd)?
        .map(|level| level.trim().to_string())
        .filter(|level| !level.is_empty());
    if let Some(path) = take_string(
        &mut table,
        "ffmpeg_path",
        "LOCATE64_FFMPEG_PATH",
        &content.ffmpeg_path,
        &mut rd,
    )? {
        content.ffmpeg_path = path;
    }
    if let Some(path) = take_string(
        &mut table,
        "svg_renderer_path",
        "LOCATE64_SVG_RENDERER_PATH",
        "none",
        &mut rd,
    )? {
        content.svg_renderer_path = path;
    }
    let mut events = crate::EventSettings::default();
    if let Some(n) = take_count(
        &mut table,
        "sse_keepalive_seconds",
        "LOCATE64_SSE_KEEPALIVE_SECONDS",
        events.keepalive.as_secs(),
        &mut rd,
    )? {
        events.keepalive = std::time::Duration::from_secs(n);
    }
    if let Some(n) = take_count(
        &mut table,
        "sse_max_streams_per_user",
        "LOCATE64_SSE_MAX_STREAMS_PER_USER",
        events.max_streams_per_user,
        &mut rd,
    )? {
        events.max_streams_per_user = usize::try_from(n).unwrap_or(usize::MAX);
    }
    if search.max_stored_hits < search.max_hits {
        return Err(seed_error(
            "max_stored_hits",
            format!(
                "{} is below max_hits ({}), so a capped result could never be kept for later pages",
                search.max_stored_hits, search.max_hits
            ),
        ));
    }

    let mut updates = crate::UpdateSettings::default();
    if let Some(n) = take_count(
        &mut table,
        "max_concurrent_updates",
        "LOCATE64_MAX_CONCURRENT_UPDATES",
        updates.max_concurrent,
        &mut rd,
    )? {
        if n > MAX_CONCURRENT_UPDATES_LIMIT {
            let setting = if rd.var("LOCATE64_MAX_CONCURRENT_UPDATES").is_some() {
                "LOCATE64_MAX_CONCURRENT_UPDATES"
            } else {
                "max_concurrent_updates"
            };
            return Err(seed_error(
                setting,
                format!(
                    "{n} is above the limit of {MAX_CONCURRENT_UPDATES_LIMIT} concurrent Updates"
                ),
            ));
        }
        updates.max_concurrent = n as usize;
    }

    let tls = take_tls(&mut table, &mut rd)?;
    let (header_auth, trusted_proxies) = take_header_auth(&mut table, &mut rd)?;
    let guest_access = take_bool(
        &mut table,
        "guest_access",
        "LOCATE64_GUEST_ACCESS",
        false,
        &mut rd,
    )?;
    let web_links = take_web_links(&mut table)?;
    let server_name = take_string(
        &mut table,
        "server_name",
        "LOCATE64_SERVER_NAME",
        "none",
        &mut rd,
    )?
    .map(|n| n.trim().to_string())
    .filter(|n| !n.is_empty());
    let base_path = take_string(
        &mut table,
        "base_path",
        "LOCATE64_BASE_PATH",
        "none",
        &mut rd,
    )?
    .map(|p| crate::BasePath::parse(&p).map_err(|e| seed_error("base_path", e)))
    .transpose()?
    .unwrap_or_default();
    let explicit_public_url = trimmed(
        &mut table,
        "public_url",
        "LOCATE64_PUBLIC_URL",
        "none",
        &mut rd,
    )?;
    let oidc = take_oidc(&mut table, &mut rd, &base_path)?;
    let cloudflare_access = take_cloudflare_access(&mut table, &mut rd)?;
    // ADR 0017: the old external URL, plus the base path, is the Public URL
    // when none is stated
    let public_url = match (
        explicit_public_url,
        oidc.as_ref().and_then(|o| o.external_url.as_ref()),
    ) {
        (Some(url), _) => Some(url),
        (None, Some(external)) => Some(format!(
            "{}{}",
            external.trim_end_matches('/'),
            base_path.as_str()
        )),
        (None, None) => None,
    }
    .map(|url| {
        crate::definitions::check_public_url(&url)
            .map(|checked| checked.url)
            .map_err(|reason| {
                seed_error(
                    "public_url",
                    format!("`{url}` is not usable ({})", public_url_reason(reason)),
                )
            })
    })
    .transpose()?;
    let mut shutdown_grace = std::time::Duration::from_secs(DEFAULT_SHUTDOWN_GRACE_SECS);
    if let Some(n) = take_count_or_zero(
        &mut table,
        "shutdown_grace_seconds",
        "LOCATE64_SHUTDOWN_GRACE_SECONDS",
        DEFAULT_SHUTDOWN_GRACE_SECS,
        &mut rd,
    )? {
        shutdown_grace = std::time::Duration::from_secs(n);
    }

    sources.layers = setting_layers(
        std::mem::take(&mut rd.taken),
        match &data_dir_override {
            Some((dir, crate::SettingSource::Flag(name))) => Some((name.as_str(), dir.as_path())),
            _ => None,
        },
    );
    sources.seed_file = seed_file;
    let data_dir = match data_dir_override {
        Some((dir, source)) => {
            sources.data_dir = source;
            Some(dir)
        }
        None => data_dir.map(std::path::PathBuf::from),
    };
    let data_dir = match data_dir {
        Some(d) => d,
        None => default_server_data_dir().ok_or_else(|| {
            seed_error(
                "LOCATE64_DATA_DIR",
                "no data directory configured and no default is known",
            )
        })?,
    };
    let bind_source = setting_origin(&rd, "bind", "LOCATE64_BIND");
    let bind = bind.as_deref().unwrap_or(DEFAULT_BIND);
    let bind = bind.parse().map_err(|_| {
        seed_error(
            &bind_source,
            format!("`{bind}` is not a socket address like 127.0.0.1:26464"),
        )
    })?;

    let tunnel_bind_source = setting_origin(&rd, "tunnel_bind", "LOCATE64_TUNNEL_BIND");
    let tunnel_bind = tunnel_bind.as_deref().unwrap_or(crate::DEFAULT_TUNNEL_BIND);
    let tunnel = crate::TunnelSettings {
        token: tunnel_token,
        bind: tunnel_bind.parse().map_err(|_| {
            seed_error(
                &tunnel_bind_source,
                format!("`{tunnel_bind}` is not a socket address like 127.0.0.1:26465"),
            )
        })?,
    };
    tunnel.validate().map_err(|e| match e {
        StartError::Seed { problem, .. } => seed_error(&tunnel_bind_source, problem),
        other => other,
    })?;

    let users = take_users(&mut table)?;
    let mut databases = match table.remove("databases") {
        None => toml::Table::new(),
        Some(toml::Value::Table(t)) => t,
        Some(_) => return Err(seed_error("seed file", "`databases` must be a table")),
    };
    let mut names: Vec<String> = databases.keys().cloned().collect();
    let mut from_env: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut schedule_from_env: std::collections::HashSet<String> = std::collections::HashSet::new();
    for extra in rd
        .var("LOCATE64_DATABASES")
        .iter()
        .flat_map(|l| l.split(','))
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        if !names.iter().any(|n| n == extra) {
            names.push(extra.to_string());
            // the variable defines the Database; naming one the file defines
            // changes nothing
            from_env.insert(extra.to_string());
        }
    }
    for (i, name) in names.iter().enumerate() {
        if let Some(other) = names[..i].iter().find(|o| env_key(o) == env_key(name)) {
            return Err(seed_error(
                &format!("databases `{other}` and `{name}`"),
                format!(
                    "both map to the environment variables LOCATE64_DATABASE_{}_*",
                    env_key(name)
                ),
            ));
        }
    }
    for name in &names {
        let (definition, schedule) = apply_database_env(&mut databases, name, env)?;
        if definition {
            from_env.insert(name.clone());
        }
        if schedule {
            schedule_from_env.insert(name.clone());
        }
    }
    // `schedule` is the Server's, not the core Database definition's
    let mut schedules = std::collections::HashMap::new();
    for (name, db) in databases.iter_mut() {
        let Some(db) = db.as_table_mut() else {
            continue;
        };
        let entity = format!("database `{name}`");
        let Some(text) = take_file_string(db, "schedule", &entity)? else {
            continue;
        };
        let text = crate::definitions::check_schedule(&text)
            .map_err(|e| seed_error(&entity, format!("`schedule`: {}", e.problem)))?;
        schedules.insert(name.clone(), text);
    }
    table.insert("databases".into(), toml::Value::Table(databases));
    // `LOCATE64_EXCLUDE` (comma-separated; empty means unset) replaces the
    // file's global list; core parses and validates it with the rest.
    let env_exclude: Vec<toml::Value> = rd
        .var("LOCATE64_EXCLUDE")
        .iter()
        .flat_map(|t| t.split(','))
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map(|g| g.into())
        .collect();
    let exclude_from_env = !env_exclude.is_empty();
    if exclude_from_env {
        table.insert("exclude".into(), toml::Value::Array(env_exclude));
    }
    let exclude_set = table.contains_key("exclude");
    let config = locate64_core::Config::parse(&table.to_string()).map_err(|e| {
        let (entity, problem) = entity_of(&e);
        seed_error(&entity, problem)
    })?;

    let databases = config
        .databases()
        .iter()
        .map(|d| crate::SeedDatabase {
            name: d.name().to_string(),
            index_source: None,
            roots: d
                .roots()
                .iter()
                .map(|r| crate::SeedRoot {
                    scan_path: r.scan_path().to_path_buf(),
                    published_path: r.published_path().to_string(),
                    exclude: r.exclude().to_vec(),
                    global_exclude: r.global_exclude(),
                })
                .collect(),
            transform: d.transform_id().map(str::to_string),
            one_filesystem: d.one_filesystem(),
            schedule: schedules.get(d.name()).cloned(),
            from_env: from_env.contains(d.name()),
            schedule_from_env: schedule_from_env.contains(d.name()),
        })
        .collect();
    Ok(crate::ServerOptions {
        data_dir,
        bind,
        tls,
        tunnel,
        cloudflared,
        base_path,
        web_app: crate::WebApp::embedded(),
        shutdown_grace,
        log_level,
        sources,
        seed: crate::Seed {
            admin_password: admin_password.filter(|p| !p.is_empty()),
            databases,
            users,
            exclude: exclude_set.then(|| config.exclude().to_vec()),
            exclude_from_env,
            guest_access,
            public_url,
            web_links,
        },
        admin_password_from_env,
        audit: None,
        search,
        content,
        updates,
        events,
        header_auth,
        trusted_proxies,
        oidc,
        cloudflare_access,
        server_name,
    })
}

/// `web_links = [{ prefix, url }]`: the Admin's Web links (ADR-0016).
fn take_web_links(table: &mut toml::Table) -> Result<Option<Vec<crate::SeedWebLink>>, StartError> {
    let list = match table.remove("web_links") {
        None => return Ok(None),
        Some(toml::Value::Array(list)) => list,
        Some(_) => {
            return Err(seed_error(
                "seed file",
                "`web_links` must be an array of tables",
            ));
        }
    };
    let mut out = Vec::new();
    for (i, item) in list.into_iter().enumerate() {
        let entity = format!("web link {}", i + 1);
        let toml::Value::Table(mut t) = item else {
            return Err(seed_error(&entity, "must be a table"));
        };
        let prefix = take_file_string(&mut t, "prefix", &entity)?
            .ok_or_else(|| seed_error(&entity, "needs a `prefix`"))?;
        let url = take_file_string(&mut t, "url", &entity)?
            .ok_or_else(|| seed_error(&entity, "needs a `url`"))?;
        if let Some(key) = t.keys().next() {
            return Err(seed_error(&entity, format!("unknown setting `{key}`")));
        }
        out.push(crate::SeedWebLink { prefix, url });
    }
    check_seed_web_links(&out)?;
    Ok(Some(out))
}

/// Checks a seed's Web links and returns them in their stored form
/// (normalised prefixes). The error names the link (counting from 1).
pub(crate) fn check_seed_web_links(
    links: &[crate::SeedWebLink],
) -> Result<Vec<crate::store::StoredWebLink>, StartError> {
    let rows: Vec<crate::store::StoredWebLink> = links
        .iter()
        .map(|l| crate::store::StoredWebLink {
            prefix: l.prefix.clone(),
            url: l.url.clone(),
        })
        .collect();
    crate::definitions::check_web_links(&rows).map_err(|errors| {
        let e = &errors[0];
        // `links[N].prefix` / `links[N].url`
        let row = e
            .field
            .trim_start_matches("links[")
            .split(']')
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0);
        let problem = match e.problem.as_str() {
            "invalid_prefix" => "`prefix` must be an absolute Published path",
            "duplicate_prefix" => "`prefix` is already used by another web link",
            _ => "`url` must be an absolute http(s) URL without query or fragment",
        };
        seed_error(&format!("web link {}", row + 1), problem)
    })
}

/// One setting `resolve` read: its seed file key, its variable, the default
/// the `take_*` call passed and what each layer held. Recorded by the
/// `take_*` functions, so the debug lines that show how each setting was
/// resolved, and the default shown, cannot drift from the settings read.
struct Taken {
    key: String,
    var: String,
    /// What the setting is when no layer sets it (`unset` for a secret).
    default: Option<String>,
    file: Option<String>,
    env: Option<String>,
    /// Read by `take_secret_string`: shown only as `set` or `unset`.
    secret: bool,
}

/// What the `take_*` functions read the environment through, and where they
/// record the settings they took.
struct Reader<'a> {
    env: Env<'a>,
    taken: Vec<Taken>,
}

impl<'a> Reader<'a> {
    fn new(env: Env<'a>) -> Self {
        Reader {
            env,
            taken: Vec::new(),
        }
    }

    /// The environment variable `name` (an empty one counts as unset).
    fn var(&self, name: &str) -> Option<String> {
        (self.env)(name)
    }

    /// Notes that `key` / `var` are about to be read, with their `default`.
    /// Call before the value is removed from `table`.
    fn note_taken(
        &mut self,
        table: &toml::Table,
        key: &str,
        var: &str,
        default: Option<String>,
        secret: bool,
    ) {
        // a setting that looks like a secret must be read as one
        debug_assert!(
            secret
                || !["password", "secret", "token"]
                    .iter()
                    .any(|word| key.contains(word)),
            "`{key}` looks like a secret: read it with `take_secret_string`"
        );
        let trimmed = |text: String| text.trim().to_string();
        let file = table.get(key).map(|v| match v {
            toml::Value::String(s) => trimmed(s.clone()),
            other => other.to_string(),
        });
        self.taken.push(Taken {
            key: key.to_string(),
            var: var.to_string(),
            default,
            file,
            env: self.var(var).map(trimmed),
            secret,
        });
    }
}

/// What each layer (the default, the seed file, the variable, a flag) gave
/// for each setting `resolve` read, and what won, for the debug level.
/// Values are trimmed, and the one in force is as the Server uses it;
/// secrets show as `set` or `unset`.
fn setting_layers(
    taken: Vec<Taken>,
    data_dir_flag: Option<(&str, &std::path::Path)>,
) -> Vec<crate::SettingLayers> {
    taken
        .into_iter()
        .map(
            |Taken {
                 key,
                 var,
                 default,
                 file,
                 env,
                 secret,
             }| {
                let shown = |text: &Option<String>| match text {
                    Some(_) if secret => "set".to_string(),
                    Some(text) => text.clone(),
                    None => "unset".to_string(),
                };
                let mut layers = Vec::new();
                if let Some(default) = default.as_ref().filter(|_| !secret) {
                    layers.push(crate::SettingLayer::given("default", default));
                }
                layers.push(crate::SettingLayer::given("seed file", shown(&file)));
                layers.push(crate::SettingLayer::given(&var, shown(&env)));
                let mut winner = env.or(file).filter(|text| !text.is_empty());
                if key == "data_dir"
                    && let Some((flag, dir)) = data_dir_flag
                {
                    layers.push(crate::SettingLayer::flag(&format!(
                        "{flag} {}",
                        dir.display()
                    )));
                    winner = Some(dir.display().to_string());
                }
                let value = match winner {
                    Some(_) if secret => "set".to_string(),
                    // the base path as the Server normalises it
                    Some(text) if key == "base_path" => {
                        crate::BasePath::parse(&text).map_or(text, |p| match p.as_str() {
                            "" => "none".to_string(),
                            path => path.to_string(),
                        })
                    }
                    Some(text) => text,
                    None => default.unwrap_or_else(|| "default".to_string()),
                };
                crate::SettingLayers { key, layers, value }
            },
        )
        .collect()
}

/// The Server data directory when nothing sets one: a subdirectory of the
/// platform data directory, so the Server's state never mixes with the Index
/// files of `locate64 update`.
fn default_server_data_dir() -> Option<std::path::PathBuf> {
    locate64_core::default_data_dir().map(|d| d.join("server"))
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    fn settings(seed: Option<&str>, vars: &'static [(&str, &str)]) -> Vec<crate::SettingLayers> {
        let env = move |k: &str| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        };
        resolve(seed, &env, None, None).unwrap().sources.layers
    }

    fn setting<'a>(all: &'a [crate::SettingLayers], key: &str) -> &'a crate::SettingLayers {
        all.iter().find(|s| s.key == key).unwrap()
    }

    #[test]
    fn every_setting_read_shows_its_default_when_no_layer_sets_it() {
        let all = settings(None, &[("LOCATE64_DATA_DIR", "/d")]);
        assert!(all.len() > 40, "{all:#?}");
        let bare: Vec<_> = all.iter().filter(|s| s.value == "default").collect();
        assert!(bare.is_empty(), "no default known for {bare:#?}");
        let max_hits = setting(&all, "max_hits");
        assert_eq!(max_hits.layers[0].source, "default");
        assert_eq!(max_hits.layers[0].held.as_deref(), Some("1000000"));
    }

    #[test]
    fn a_secret_shows_only_whether_it_is_set() {
        let seed = "admin_password = \"file-secret\"\n";
        let all = settings(
            Some(seed),
            &[
                ("LOCATE64_OIDC_ISSUER", "https://idp.example/"),
                ("LOCATE64_OIDC_CLIENT_ID", "c"),
                ("LOCATE64_OIDC_EXTERNAL_URL", "https://x.example/"),
                ("LOCATE64_OIDC_CLIENT_SECRET", "env-secret"),
            ],
        );
        let text = all
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !text.contains("file-secret") && !text.contains("env-secret"),
            "{text}"
        );
        let password = setting(&all, "admin_password");
        assert_eq!(password.value, "set");
        assert_eq!(
            password.to_string(),
            "admin_password: seed file set, LOCATE64_ADMIN_PASSWORD unset → set"
        );
        assert_eq!(password.layers[0].held.as_deref(), Some("set"));
    }

    #[test]
    fn the_value_in_force_is_trimmed_and_a_base_path_is_normalised() {
        let all = settings(
            Some("server_name = \"  files  \"\n"),
            &[("LOCATE64_BASE_PATH", "locate64/")],
        );
        assert_eq!(setting(&all, "server_name").value, "files");
        assert_eq!(setting(&all, "base_path").value, "/locate64");
    }

    #[test]
    fn a_setting_prints_as_one_line_naming_each_layer() {
        let all = settings(
            Some("server_name = \"  files  \"\n"),
            &[("LOCATE64_BASE_PATH", "locate64/")],
        );
        assert_eq!(
            setting(&all, "server_name").to_string(),
            "server_name: default none, seed file files, LOCATE64_SERVER_NAME unset → files"
        );
        assert_eq!(
            setting(&all, "base_path").to_string(),
            "base_path: default none, seed file unset, LOCATE64_BASE_PATH locate64/ → /locate64"
        );
        assert_eq!(
            setting(&all, "admin_password").to_string(),
            "admin_password: seed file unset, LOCATE64_ADMIN_PASSWORD unset → unset"
        );
    }

    #[test]
    fn a_flag_layer_is_added_last_and_wins() {
        let mut sources = crate::SettingSources {
            layers: settings(None, &[("LOCATE64_DATA_DIR", "/d")]),
            ..Default::default()
        };
        sources.add_flag_layer("tls", "--insecure-http", "off");
        assert_eq!(
            setting(&sources.layers, "tls").to_string(),
            "tls: default self-signed, seed file unset, LOCATE64_TLS unset, --insecure-http → off"
        );
    }
}
