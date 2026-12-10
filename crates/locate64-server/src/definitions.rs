//! Validation of Database definitions and suggested Remap rules coming in
//! through the Admin API. The Database and Root rules are the core
//! `Config`'s; this module only finds out which field a rejection belongs to.
use crate::access::normalise_path;
use crate::store::{StoredRemap, StoredRoot, StoredWebLink};
use locate64_core::{Config, ConfigError, DatabaseDef, RuleSet};
use serde::Deserialize;

/// One rejected field: a path like `roots[1].scan_path`, and why.
pub struct FieldError {
    pub field: String,
    pub problem: String,
}

fn field(field: impl Into<String>, problem: impl Into<String>) -> FieldError {
    FieldError {
        field: field.into(),
        problem: problem.into(),
    }
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct RootInput {
    pub scan_path: String,
    /// The Scan path when absent (core rule).
    pub published_path: Option<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Whether the Server's Global exclusion list applies (default true).
    #[serde(default = "default_global_exclude")]
    pub global_exclude: bool,
}

pub(crate) fn default_global_exclude() -> bool {
    true
}

impl From<&StoredRoot> for RootInput {
    fn from(r: &StoredRoot) -> Self {
        RootInput {
            scan_path: r.scan_path.display().to_string(),
            published_path: Some(r.published_path.clone()),
            exclude: r.exclude.clone(),
            global_exclude: r.global_exclude,
        }
    }
}

/// A Database definition as the Admin wrote it, to be checked.
pub struct DefinitionInput<'a> {
    pub name: &'a str,
    pub transform: Option<&'a str>,
    pub one_filesystem: bool,
    pub schedule: Option<&'a str>,
    pub roots: &'a [RootInput],
}

/// What the core makes of a definition: the Transform as its ID, the Roots
/// with their Published paths resolved, and the schedule normalised.
pub struct Checked {
    pub transform: Option<String>,
    pub roots: Vec<StoredRoot>,
    pub schedule: Option<String>,
}

fn config_text(
    name: &str,
    transform: Option<&str>,
    one_filesystem: bool,
    roots: &[&RootInput],
    global: &[String],
) -> String {
    let mut db = toml::Table::new();
    db.insert("one_filesystem".into(), one_filesystem.into());
    if let Some(t) = transform {
        db.insert("transform".into(), t.into());
    }
    let roots = roots
        .iter()
        .map(|r| {
            let mut t = toml::Table::new();
            t.insert("scan_path".into(), r.scan_path.clone().into());
            if let Some(p) = &r.published_path {
                t.insert("published_path".into(), p.clone().into());
            }
            t.insert(
                "exclude".into(),
                toml::Value::Array(r.exclude.iter().map(|g| g.clone().into()).collect()),
            );
            t.insert("global_exclude".into(), r.global_exclude.into());
            toml::Value::Table(t)
        })
        .collect();
    db.insert("roots".into(), toml::Value::Array(roots));
    let mut databases = toml::Table::new();
    databases.insert(name.into(), toml::Value::Table(db));
    let mut top = toml::Table::new();
    top.insert(
        "exclude".into(),
        toml::Value::Array(global.iter().map(|g| g.clone().into()).collect()),
    );
    top.insert("databases".into(), toml::Value::Table(databases));
    top.to_string()
}

fn problem_of(e: ConfigError) -> String {
    match e {
        ConfigError::Syntax(m) => m,
        ConfigError::Invalid { problem, .. } => problem,
        e @ (ConfigError::InvalidRemap { .. } | ConfigError::InvalidGlobalExclusion { .. }) => {
            e.to_string()
        }
    }
}

/// Whether the core accepts this much of a definition.
fn probe(name: &str, transform: Option<&str>, roots: &[&RootInput]) -> Result<Config, String> {
    Config::parse(&config_text(name, transform, true, roots, &[])).map_err(problem_of)
}

/// An absolute path on this platform: it only stands in for a Root while one
/// part of a definition is checked, and is never shown or stored.
#[cfg(windows)]
const PROBE_ROOT: &str = "C:/probe";
#[cfg(not(windows))]
const PROBE_ROOT: &str = "/probe";

/// Checks a Database definition with the core `Config` rules. Each part is
/// first tried alone against a known-good remainder, which tells the field
/// that a rejection is about; what remains is checked together (a Published
/// path used twice, no Roots).
pub fn check_definition(input: &DefinitionInput) -> Result<Checked, Vec<FieldError>> {
    let good_root = RootInput {
        scan_path: PROBE_ROOT.into(),
        published_path: None,
        exclude: vec![],
        global_exclude: true,
    };
    let mut errors = Vec::new();
    if let Err(p) = probe(input.name, None, &[&good_root]) {
        errors.push(field("name", p));
    }
    if let Err(p) = probe("probe", input.transform, &[&good_root]) {
        errors.push(field("transform", p));
    }
    // each Root's resolved Published path, where it passed alone
    let mut published: Vec<Option<String>> = Vec::new();
    for (i, r) in input.roots.iter().enumerate() {
        let steps = [
            ("scan_path", None, vec![]),
            ("published_path", r.published_path.clone(), vec![]),
            ("exclude", r.published_path.clone(), r.exclude.clone()),
        ];
        let mut resolved = None;
        for (what, published_path, exclude) in steps {
            let partial = RootInput {
                scan_path: r.scan_path.clone(),
                published_path,
                exclude,
                global_exclude: r.global_exclude,
            };
            match probe("probe", None, &[&partial]) {
                Ok(c) => resolved = Some(c.databases()[0].roots()[0].published_path().to_string()),
                Err(p) => {
                    errors.push(field(format!("roots[{i}].{what}"), p));
                    resolved = None;
                    break;
                }
            }
        }
        published.push(resolved);
    }
    let schedule = match input.schedule.map(check_schedule).transpose() {
        Ok(s) => s,
        Err(e) => {
            errors.push(e);
            None
        }
    };
    if !errors.is_empty() {
        return Err(errors);
    }
    let refs: Vec<&RootInput> = input.roots.iter().collect();
    let text = config_text(
        input.name,
        input.transform,
        input.one_filesystem,
        &refs,
        &[],
    );
    let config = Config::parse(&text).map_err(|e| {
        // the core refuses a Published path used twice: blame the second
        let norm = |p: &Option<String>| p.as_deref().and_then(|p| normalise_path(p).ok());
        let duplicate = (0..published.len()).find(|&i| {
            norm(&published[i]).is_some()
                && published[..i]
                    .iter()
                    .any(|o| norm(o) == norm(&published[i]))
        });
        let f = match duplicate {
            Some(i) => format!("roots[{i}].published_path"),
            None => "roots".to_string(),
        };
        vec![field(f, problem_of(e))]
    })?;
    let def = &config.databases()[0];
    Ok(Checked {
        transform: def.transform_id().map(str::to_string),
        roots: def
            .roots()
            .iter()
            .map(|r| StoredRoot {
                scan_path: r.scan_path().to_path_buf(),
                published_path: r.published_path().to_string(),
                exclude: r.exclude().to_vec(),
                global_exclude: r.global_exclude(),
            })
            .collect(),
        schedule,
    })
}

/// An Update schedule, `every <n>m|h|d` or a five-field cron expression in UTC;
/// returns it in normal form.
pub fn check_schedule(text: &str) -> Result<String, FieldError> {
    crate::schedule::Schedule::normalised(text).map_err(|problem| field("schedule", problem))
}

/// The core Database definition of a stored one, to run an Update with;
/// `global` is the Server's Global exclusion list.
pub fn database_def(
    db: &crate::store::StoredDatabase,
    global: &[String],
) -> Result<DatabaseDef, String> {
    let roots: Vec<RootInput> = db.roots.iter().map(RootInput::from).collect();
    let refs: Vec<&RootInput> = roots.iter().collect();
    let config = Config::parse(&config_text(
        &db.name,
        db.transform.as_deref(),
        db.one_filesystem,
        &refs,
        global,
    ))
    .map_err(problem_of)?;
    config
        .databases()
        .first()
        .cloned()
        .ok_or_else(|| "the Database has no definition".to_string())
}

/// A suggested Remap rule as the Admin writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemapInput {
    pub from: String,
    pub to: String,
}

/// Checks suggested Remap rules: `from` is a Published path (stored
/// normalised and unique) inside or above one of the Database's Roots'
/// Published paths, `to` is non-empty.
pub fn check_remap(
    rules: &[RemapInput],
    roots: &[StoredRoot],
) -> Result<Vec<StoredRemap>, Vec<FieldError>> {
    let published = roots.iter().try_fold(RuleSet::new(), |set, r| {
        set.allow(&r.published_path).map_err(|e| e.to_string())
    });
    let mut errors = Vec::new();
    let mut out: Vec<StoredRemap> = Vec::new();
    for (i, r) in rules.iter().enumerate() {
        let from = match normalise_path(&r.from) {
            Ok(p) => Some(p),
            Err(e) => {
                errors.push(field(format!("rules[{i}].from"), e.to_string()));
                None
            }
        };
        if r.to.trim().is_empty() {
            errors.push(field(format!("rules[{i}].to"), "must not be empty"));
        }
        if let (Some(from), Ok(published)) = (&from, &published)
            && !published.concerns_prefix(from)
        {
            errors.push(field(
                format!("rules[{i}].from"),
                format!("`{from}` is not inside or above a Published path of this Database"),
            ));
        }
        if let Some(from) = from {
            if out.iter().any(|o| o.from == from) {
                errors.push(field(
                    format!("rules[{i}].from"),
                    format!("`{from}` is already remapped by another rule"),
                ));
            }
            out.push(StoredRemap {
                from,
                to: r.to.clone(),
            });
        }
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// Checks each pattern of the Global exclusion list on its own with the core
/// compile function; `patterns[i]` names a rejected one.
pub fn check_exclude(patterns: &[String]) -> Result<(), Vec<FieldError>> {
    let errors: Vec<FieldError> = patterns
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            locate64_core::compile_exclusions(&[p])
                .err()
                .map(|e| field(format!("patterns[{i}]"), e.to_string()))
        })
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Checks a list of Web links (ADR-0016): each prefix must be a Published
/// path (stored normalised), each URL absolute `http`/`https` without query
/// or fragment, and no prefix may repeat. `links[i].prefix` / `links[i].url`
/// name the rejected field; the problem is `invalid_prefix`, `invalid_url`
/// or `duplicate_prefix`.
pub fn check_web_links(rows: &[StoredWebLink]) -> Result<Vec<StoredWebLink>, Vec<FieldError>> {
    use locate64_core::{WebLinkError, WebLinkRule};
    let mut errors = Vec::new();
    let mut out: Vec<StoredWebLink> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        match WebLinkRule::new(row.prefix.as_str(), row.url.as_str(), false) {
            Ok(rule) if out.iter().any(|o| o.prefix == rule.prefix()) => {
                errors.push(field(format!("links[{i}].prefix"), "duplicate_prefix"));
            }
            Ok(rule) => out.push(StoredWebLink {
                prefix: rule.prefix().to_string(),
                url: rule.url().to_string(),
            }),
            Err(WebLinkError::InvalidPrefix) => {
                errors.push(field(format!("links[{i}].prefix"), "invalid_prefix"));
            }
            Err(WebLinkError::InvalidUrl) => {
                errors.push(field(format!("links[{i}].url"), "invalid_url"));
            }
        }
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// A Public URL that passed [`check_public_url`].
#[derive(Debug, PartialEq, Eq)]
pub struct CheckedPublicUrl {
    /// The address with its trailing slashes trimmed.
    pub url: String,
    /// `http` can't be copied with one click on other machines; the client
    /// says so.
    pub warns_http: bool,
}

/// Checks the Public URL (ADR 0017): `http` or `https` with a host, no query
/// or fragment; the trailing slash is trimmed. The error is the reason
/// (`not_a_url`, `scheme` or `query_or_fragment`) a client localizes.
pub fn check_public_url(text: &str) -> Result<CheckedPublicUrl, &'static str> {
    let text = text.trim();
    let url = url::Url::parse(text).map_err(|_| "not_a_url")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("scheme");
    }
    if url.host_str().is_none() {
        return Err("not_a_url");
    }
    if url.query().is_some() || url.fragment().is_some() || text.contains(['?', '#']) {
        return Err("query_or_fragment");
    }
    Ok(CheckedPublicUrl {
        url: text.trim_end_matches('/').to_string(),
        warns_http: url.scheme() == "http",
    })
}
