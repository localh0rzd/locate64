//! Access rules and the Rule sets they add up to (ADR-0007): per User and
//! Database, what may be seen, and the cache of filtered views.
use crate::LogSink;
use crate::store::{Store, StoreError};
use locate64_core::{FilterError, Index, InvalidRulePath, RulePath, RuleSet};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Whether an Access rule allows or denies its subtree. Deny wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Allow,
    Deny,
}

impl Effect {
    pub fn as_str(self) -> &'static str {
        match self {
            Effect::Allow => "allow",
            Effect::Deny => "deny",
        }
    }

    pub fn parse(text: &str) -> Option<Effect> {
        match text {
            "allow" => Some(Effect::Allow),
            "deny" => Some(Effect::Deny),
            _ => None,
        }
    }
}

/// What an allowed User may do with an Entry: `Metadata` sees it, `Content`
/// may also fetch thumbnails, previews and file bytes (later spec; only
/// stored and previewed here).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
    Metadata,
    Content,
}

impl Permission {
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::Metadata => "metadata",
            Permission::Content => "content",
        }
    }

    pub fn parse(text: &str) -> Option<Permission> {
        match text {
            "metadata" => Some(Permission::Metadata),
            "content" => Some(Permission::Content),
            _ => None,
        }
    }
}

/// A rule's Published path as stored and compared: absolute, with trailing
/// slashes trimmed (`//` is `/`, `/r/pub/` is `/r/pub`).
pub fn normalise_path(path: &str) -> Result<String, InvalidRulePath> {
    RulePath::new(path).map(|p| p.as_str().to_string())
}

/// An Access rule of one User: on a Database as a whole (`path` is `None`)
/// or on the subtree at a Published path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub database: String,
    pub path: Option<String>,
    pub effect: Effect,
    pub permission: Permission,
}

/// An Access rule as stored.
pub struct StoredRule {
    pub id: i64,
    pub rule: Rule,
}

/// What one User may see of one Database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Visibility {
    /// Nothing: the Database is not even listed.
    Hidden,
    /// Every Entry (the Admin, or a whole-Database grant without denies).
    Full,
    /// Only what the Rule set permits.
    Restricted(RuleSet),
}

/// A User's effective Rule set for one Database: what is visible, and the
/// rules behind it for previews.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effective {
    pub visibility: Visibility,
    /// Allowed subtrees with the highest Permission granted for each;
    /// `/` for a whole-Database grant.
    pub allow: Vec<(String, Permission)>,
    pub deny: Vec<String>,
}

/// The effective Rule set from the User's rules on one Database (default
/// deny: without an allow rule nothing is visible; deny wins).
pub fn effective(rules: &[Rule]) -> Result<Effective, InvalidRulePath> {
    // normalised here too, so Full and Hidden are decided on the same paths
    // the Rule set compares
    let path_of = |r: &Rule| match &r.path {
        Some(p) => normalise_path(p),
        None => Ok("/".to_string()),
    };
    let mut allow: Vec<(String, Permission)> = Vec::new();
    for r in rules.iter().filter(|r| r.effect == Effect::Allow) {
        let path = path_of(r)?;
        match allow.iter_mut().find(|(p, _)| *p == path) {
            Some((_, permission)) => *permission = (*permission).max(r.permission),
            None => allow.push((path, r.permission)),
        }
    }
    allow.sort();
    let mut deny: Vec<String> = rules
        .iter()
        .filter(|r| r.effect == Effect::Deny)
        .map(path_of)
        .collect::<Result<_, _>>()?;
    deny.sort();
    deny.dedup();
    let mut set = RuleSet::new();
    for (p, _) in &allow {
        set = set.allow(p)?;
    }
    for p in &deny {
        set = set.deny(p)?;
    }
    // an allow that a deny covers (same path or above it) shows nothing
    let covered = |allow_path: &str| {
        deny.iter()
            .any(|d| d == "/" || allow_path == d || allow_path.starts_with(&format!("{d}/")))
    };
    let nothing_visible = allow.iter().all(|(p, _)| covered(p));
    let visibility = if nothing_visible {
        Visibility::Hidden
    } else if deny.is_empty() && allow.iter().any(|(p, _)| p == "/") {
        Visibility::Full
    } else {
        Visibility::Restricted(set)
    };
    Ok(Effective {
        visibility,
        allow,
        deny,
    })
}

/// What `user` may see of each of `databases`, from their rules as stored
/// now; the one place Rule sets are computed, for search and for previews.
/// The Admin sees every Database whole, whatever rules exist.
pub fn effective_all(
    store: &Store,
    user: &str,
    databases: &[String],
) -> Result<HashMap<String, Effective>, StoreError> {
    if store.is_admin(user)? {
        return Ok(databases
            .iter()
            .map(|d| {
                let full = Effective {
                    visibility: Visibility::Full,
                    allow: vec![("/".to_string(), Permission::Content)],
                    deny: Vec::new(),
                };
                (d.clone(), full)
            })
            .collect());
    }
    let rules: Vec<Rule> = store.rules_of(user)?.into_iter().map(|r| r.rule).collect();
    databases
        .iter()
        .map(|d| {
            let mine: Vec<Rule> = rules.iter().filter(|r| r.database == *d).cloned().collect();
            let e = effective(&mine)
                .map_err(|e| StoreError(format!("corrupt stored rule for `{d}`: {e}")))?;
            Ok((d.clone(), e))
        })
        .collect()
}

/// Which view of which Index version: Users with identical Rule sets share
/// one entry.
type ViewKey = (String, u64, RuleSet);

struct CacheSlots {
    tick: u64,
    map: HashMap<ViewKey, (u64, Arc<Index>)>,
    evictions: u64,
}

/// Filtered views cached by (Database, Index version, Rule set), evicting the
/// least recently used when full (ADR-0007).
///
// TODO: the Export builder (Export/sync spec) may want the Export bytes
// cached alongside the view (ADR-0007).
pub struct ViewCache {
    capacity: usize,
    entries: Mutex<CacheSlots>,
    log: LogSink,
}

impl ViewCache {
    pub fn new(capacity: usize, log: LogSink) -> ViewCache {
        ViewCache {
            capacity: capacity.max(1),
            log,
            entries: Mutex::new(CacheSlots {
                tick: 0,
                map: HashMap::new(),
                evictions: 0,
            }),
        }
    }

    /// The view of `index` (tagged with its Database) for `rules`, built on
    /// first use.
    pub fn view(&self, index: &Arc<Index>, rules: &RuleSet) -> Result<Arc<Index>, FilterError> {
        let key = (
            index.database().unwrap_or_default().to_string(),
            index.version(),
            rules.clone(),
        );
        {
            let mut e = self.entries.lock().unwrap();
            e.tick += 1;
            let tick = e.tick;
            if let Some((used, view)) = e.map.get_mut(&key) {
                *used = tick;
                return Ok(view.clone());
            }
        }
        // built outside the lock; two racing requests may both build
        let view = Arc::new(index.filtered(rules)?);
        let mut e = self.entries.lock().unwrap();
        e.tick += 1;
        let tick = e.tick;
        e.map.insert(key, (tick, view.clone()));
        while e.map.len() > self.capacity {
            let oldest = e
                .map
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
                .expect("the map is not empty");
            e.map.remove(&oldest);
            e.evictions += 1;
            (self.log)(&format!(
                "view cache: evicted the least recently used view; {} views kept, {} evictions so far",
                e.map.len(),
                e.evictions
            ));
        }
        Ok(view)
    }

    #[cfg(test)]
    fn evictions(&self) -> u64 {
        self.entries.lock().unwrap().evictions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use locate64_core::{Entry, EntryKind, IndexBuilder};

    fn index(version: u64) -> Arc<Index> {
        let mut b = IndexBuilder::new().version(version);
        b.add(Entry {
            published_path: "/r".into(),
            kind: EntryKind::Dir,
            size: 0,
            mtime: 1,
            btime: None,
            flags: Default::default(),
        });
        Arc::new(Index::load(b.build().unwrap()).unwrap().with_database("d"))
    }

    fn allow(path: &str) -> RuleSet {
        RuleSet::new().allow(path).unwrap()
    }

    #[test]
    fn identical_rule_sets_on_one_index_version_share_a_view() {
        let cache = ViewCache::new(4, Arc::new(|_: &str| {}));
        let i = index(1);
        let a = cache
            .view(
                &i,
                &RuleSet::new().allow("/r").unwrap().allow("/x").unwrap(),
            )
            .unwrap();
        let b = cache
            .view(
                &i,
                &RuleSet::new().allow("/x").unwrap().allow("/r").unwrap(),
            )
            .unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        let c = cache.view(&index(2), &allow("/r")).unwrap();
        assert!(
            !Arc::ptr_eq(&a, &c),
            "another Index version is another view"
        );
    }

    #[test]
    fn the_least_recently_used_view_is_evicted_first() {
        let cache = ViewCache::new(2, Arc::new(|_: &str| {}));
        let i = index(1);
        let a = cache.view(&i, &allow("/a")).unwrap();
        cache.view(&i, &allow("/b")).unwrap();
        cache.view(&i, &allow("/a")).unwrap(); // /a is now the most recent
        cache.view(&i, &allow("/c")).unwrap(); // evicts /b
        assert_eq!(cache.evictions(), 1);
        assert!(Arc::ptr_eq(&a, &cache.view(&i, &allow("/a")).unwrap()));
        let before = cache.evictions();
        cache.view(&i, &allow("/b")).unwrap(); // rebuilt, evicts /c
        assert_eq!(cache.evictions(), before + 1);
    }

    fn rule(path: Option<&str>, effect: Effect, permission: Permission) -> Rule {
        Rule {
            database: "d".into(),
            path: path.map(str::to_string),
            effect,
            permission,
        }
    }

    #[test]
    fn effective_rules_default_to_hidden_and_deny_wins() {
        use Effect::*;
        use Permission::*;
        assert_eq!(effective(&[]).unwrap().visibility, Visibility::Hidden);
        let whole = effective(&[rule(None, Allow, Metadata)]).unwrap();
        assert_eq!(whole.visibility, Visibility::Full);
        let withheld = effective(&[rule(None, Allow, Metadata), rule(None, Deny, Metadata)]);
        assert_eq!(withheld.unwrap().visibility, Visibility::Hidden);
        let e = effective(&[
            rule(Some("/r"), Allow, Metadata),
            rule(Some("/r"), Allow, Content),
            rule(Some("/r/x"), Deny, Metadata),
        ])
        .unwrap();
        assert_eq!(e.allow, [("/r".to_string(), Content)]);
        assert_eq!(e.deny, ["/r/x"]);
        assert!(matches!(e.visibility, Visibility::Restricted(_)));
    }
}
