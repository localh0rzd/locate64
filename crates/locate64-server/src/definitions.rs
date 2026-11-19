//! Validation of Database definitions and suggested Remap rules coming in
//! through the Admin API. The Database and Root rules are the core
//! `Config`'s; this module only finds out which field a rejection belongs to.
use crate::access::normalise_path;
use crate::store::{StoredRemap, StoredRoot};
use locate64_core::{Config, ConfigError, RuleSet};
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
}

impl From<&StoredRoot> for RootInput {
    fn from(r: &StoredRoot) -> Self {
        RootInput {
            scan_path: r.scan_path.display().to_string(),
            published_path: Some(r.published_path.clone()),
            exclude: r.exclude.clone(),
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
            toml::Value::Table(t)
        })
        .collect();
    db.insert("roots".into(), toml::Value::Array(roots));
    let mut databases = toml::Table::new();
    databases.insert(name.into(), toml::Value::Table(db));
    let mut top = toml::Table::new();
    top.insert("databases".into(), toml::Value::Table(databases));
    top.to_string()
}

fn problem_of(e: ConfigError) -> String {
    match e {
        ConfigError::Syntax(m) => m,
        ConfigError::Invalid { problem, .. } => problem,
    }
}

/// Whether the core accepts this much of a definition.
fn probe(name: &str, transform: Option<&str>, roots: &[&RootInput]) -> Result<Config, String> {
    Config::parse(&config_text(name, transform, true, roots)).map_err(problem_of)
}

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
    let text = config_text(input.name, input.transform, input.one_filesystem, &refs);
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
            })
            .collect(),
        schedule,
    })
}

const MAX_INTERVAL_SECONDS: u64 = 365 * 86_400;

/// An Update schedule: `every <n><unit>` with unit `m`, `h` or `d`.
/// (Cron expressions are not accepted yet.)
pub fn check_schedule(text: &str) -> Result<String, FieldError> {
    let bad = || {
        field(
            "schedule",
            "expected `every <n>m`, `every <n>h` or `every <n>d` (at most 365 days), e.g. `every 6h`",
        )
    };
    let rest = text.trim().strip_prefix("every ").ok_or_else(bad)?.trim();
    for (unit, seconds) in [("m", 60u64), ("h", 3600), ("d", 86_400)] {
        if let Some(digits) = rest.strip_suffix(unit) {
            let n: u64 = digits.parse().map_err(|_| bad())?;
            // at most a year, so no later arithmetic on the interval overflows
            if n == 0
                || n.checked_mul(seconds)
                    .is_none_or(|s| s > MAX_INTERVAL_SECONDS)
            {
                return Err(bad());
            }
            return Ok(format!("every {n}{unit}"));
        }
    }
    Err(bad())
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
