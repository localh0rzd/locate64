//! Access rules and the Rule sets they add up to (ADR-0007): per User and
//! Database, what may be seen, and the cache of filtered views.
use crate::clock::Clock;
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

impl Effective {
    /// What a debug line says of it: the Access rules that applied and the
    /// Rule set made of them. A Database hidden from the User is not
    /// described (callers leave it out), so it only gets a placeholder.
    pub(crate) fn describe(&self) -> String {
        let rules: Vec<String> = self
            .allow
            .iter()
            .map(|(path, permission)| format!("allow {path} ({})", permission.as_str()))
            .chain(self.deny.iter().map(|path| format!("deny {path}")))
            .collect();
        match &self.visibility {
            Visibility::Hidden => "hidden".to_string(),
            Visibility::Full => format!(
                "the whole Database; Access rules {}; no Rule set",
                rules.join(", ")
            ),
            Visibility::Restricted(rule_set) => format!(
                "Access rules {}; Rule set {}",
                rules.join(", "),
                short_identity(&rule_set.identity())
            ),
        }
    }
}

/// The start of a Rule set's identity, enough to tell Rule sets apart in a log.
pub(crate) fn short_identity(identity: &str) -> &str {
    identity.get(..12).unwrap_or(identity)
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

impl Effective {
    /// Whether the `content` Permission holds on anything in this Database:
    /// some allow grants it and no deny at or above that path covers it.
    /// Says nothing about where, so it leaks no path.
    pub fn has_content(&self) -> bool {
        self.allow.iter().any(|(path, permission)| {
            *permission == Permission::Content
                && !self
                    .deny
                    .iter()
                    .any(|d| locate64_core::published_subtree_holds(d, path))
        })
    }

    /// The highest Permission an allow rule grants at `path` (a normalised
    /// Published path), `None` when none does or a deny covers it.
    pub fn permission_at(&self, path: &str) -> Option<Permission> {
        if self
            .deny
            .iter()
            .any(|d| locate64_core::published_subtree_holds(d, path))
        {
            return None;
        }
        self.allow
            .iter()
            .filter(|(p, _)| locate64_core::published_subtree_holds(p, path))
            .map(|(_, permission)| *permission)
            .max()
    }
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
        match allow
            .iter_mut()
            .find(|(p, _)| locate64_core::same_published_path(p, &path))
        {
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
            .any(|d| locate64_core::published_subtree_holds(d, allow_path))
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
    map: HashMap<ViewKey, (u64, Arc<Index>, usize)>,
    /// Sum of the sizes of the views in `map`.
    bytes: usize,
    evictions: u64,
    hits: u64,
    misses: u64,
    /// When eviction was last logged, and how many evictions that report
    /// had not yet covered.
    last_logged: Option<u64>,
    unreported: u64,
}

/// What the view cache holds and has done, for logs and the metrics
/// endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheStats {
    pub capacity: usize,
    pub entries: usize,
    /// Approximate heap bytes of the cached views ([`Index::heap_size`]),
    /// including each view's derived Folder size and Entry count columns.
    pub bytes: usize,
    pub evictions: u64,
    pub hits: u64,
    pub misses: u64,
}

/// Filtered views cached by (Database, Index version, Rule set), evicting the
/// least recently used when full (ADR-0007).
///
/// Its size is the open risk of design.md §8: with many distinct Rule sets
/// the per-Rule-set views (and later Exports, ADR-0007) can grow, so it
/// reports entries, bytes and evictions through [`ViewCache::stats`].
///
// TODO: the Export builder (Export/sync spec) may want the Export bytes
// cached alongside the view (ADR-0007).
pub struct ViewCache {
    capacity: usize,
    entries: Mutex<CacheSlots>,
    /// Evictions are logged at most this often (the first one at once), with
    /// the number that happened since the last report.
    log_interval: u64,
    clock: Arc<dyn Clock>,
}

impl ViewCache {
    /// `log_interval` is in seconds, read from `clock`.
    pub fn new(capacity: usize, clock: Arc<dyn Clock>, log_interval: u64) -> ViewCache {
        ViewCache {
            capacity: capacity.max(1),
            clock,
            log_interval,
            entries: Mutex::new(CacheSlots {
                tick: 0,
                map: HashMap::new(),
                bytes: 0,
                evictions: 0,
                hits: 0,
                misses: 0,
                last_logged: None,
                unreported: 0,
            }),
        }
    }

    /// Also reports evictions that the log interval held back, so a quiet
    /// cache after a burst does not leave them unreported for long.
    pub fn stats(&self) -> CacheStats {
        let mut e = self.entries.lock().unwrap();
        self.report_evictions(&mut e);
        CacheStats {
            capacity: self.capacity,
            entries: e.map.len(),
            bytes: e.bytes,
            evictions: e.evictions,
            hits: e.hits,
            misses: e.misses,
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
            if let Some((used, view, _)) = e.map.get_mut(&key) {
                *used = tick;
                let view = view.clone();
                e.hits += 1;
                self.report_evictions(&mut e);
                return Ok(view);
            }
        }
        // built outside the lock; two racing requests may both build
        let view = Arc::new(index.filtered(rules)?);
        let size = view.heap_size();
        let mut e = self.entries.lock().unwrap();
        e.tick += 1;
        let tick = e.tick;
        e.misses += 1;
        if let Some((_, _, old)) = e.map.insert(key, (tick, view.clone(), size)) {
            e.bytes -= old;
        }
        e.bytes += size;
        while e.map.len() > self.capacity {
            let oldest = e
                .map
                .iter()
                .min_by_key(|(_, (used, _, _))| *used)
                .map(|(k, _)| k.clone())
                .expect("the map is not empty");
            if let Some((_, _, freed)) = e.map.remove(&oldest) {
                e.bytes -= freed;
            }
            e.evictions += 1;
            e.unreported += 1;
        }
        self.report_evictions(&mut e);
        Ok(view)
    }

    /// Logs the evictions since the last report, unless one was logged
    /// within the interval. Called on every use of the cache, so evictions
    /// are never held back for longer than the interval plus the time to
    /// the next search or metrics read.
    fn report_evictions(&self, e: &mut CacheSlots) {
        if e.unreported == 0 {
            return;
        }
        let now = self.clock.now();
        if e.last_logged
            .is_some_and(|t| now.saturating_sub(t) < self.log_interval)
        {
            return;
        }
        e.last_logged = Some(now);
        tracing::info!(
            "view cache: evicted {} least recently used views since the last report; {} views ({} bytes) kept, {} evictions in total",
            e.unreported,
            e.map.len(),
            e.bytes,
            e.evictions
        );
        e.unreported = 0;
    }

    #[cfg(test)]
    fn evictions(&self) -> u64 {
        self.entries.lock().unwrap().evictions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_log::LogCapture;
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
        let cache = ViewCache::new(4, Arc::new(crate::clock::ManualClock::new(0)), 0);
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
        let cache = ViewCache::new(2, Arc::new(crate::clock::ManualClock::new(0)), 0);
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

    fn logged_cache(
        capacity: usize,
        interval: u64,
    ) -> (ViewCache, LogCapture, Arc<crate::clock::ManualClock>) {
        let lines = LogCapture::install();
        let clock = Arc::new(crate::clock::ManualClock::new(1000));
        (
            ViewCache::new(capacity, clock.clone(), interval),
            lines,
            clock,
        )
    }

    const MINUTE: std::time::Duration = std::time::Duration::from_secs(60);

    #[test]
    fn evictions_are_logged_once_per_interval_and_the_rest_follow_on_the_next_use() {
        let (cache, lines, clock) = logged_cache(1, 60);
        let i = index(1);
        for p in ["/a", "/b", "/c", "/d", "/e"] {
            cache.view(&i, &allow(p)).unwrap();
        }
        assert_eq!(cache.evictions(), 4);
        assert_eq!(lines.lines().len(), 1);
        assert!(lines.lines()[0].contains("evicted 1 "));

        // held back inside the interval, reported by a later hit once it
        // has passed
        cache.view(&i, &allow("/e")).unwrap();
        assert_eq!(lines.lines().len(), 1);
        clock.advance(MINUTE);
        cache.view(&i, &allow("/e")).unwrap();
        let lines = lines.lines();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains("evicted 3 "), "{}", lines[1]);
    }

    #[test]
    fn the_metrics_read_reports_held_back_evictions() {
        let (cache, lines, clock) = logged_cache(1, 60);
        let i = index(1);
        for p in ["/a", "/b", "/c"] {
            cache.view(&i, &allow(p)).unwrap();
        }
        assert_eq!(lines.lines().len(), 1);
        cache.stats();
        assert_eq!(lines.lines().len(), 1);
        clock.advance(MINUTE);
        cache.stats();
        assert_eq!(lines.lines().len(), 2);
    }

    #[test]
    fn with_no_interval_every_eviction_is_logged() {
        let (cache, lines, _) = logged_cache(1, 0);
        let i = index(1);
        for p in ["/a", "/b", "/c"] {
            cache.view(&i, &allow(p)).unwrap();
        }
        assert_eq!(lines.lines().len(), 2);
    }

    #[test]
    fn stats_count_entries_bytes_hits_misses_and_evictions() {
        let (cache, _, _) = logged_cache(2, 0);
        assert_eq!(cache.stats().bytes, 0);
        let i = index(1);
        cache.view(&i, &allow("/a")).unwrap();
        let one = cache.stats();
        assert_eq!(
            (one.entries, one.misses, one.hits, one.capacity),
            (1, 1, 0, 2)
        );
        assert!(one.bytes > 0);
        cache.view(&i, &allow("/a")).unwrap();
        cache.view(&i, &allow("/b")).unwrap();
        cache.view(&i, &allow("/c")).unwrap();
        let s = cache.stats();
        assert_eq!((s.entries, s.hits, s.misses, s.evictions), (2, 1, 3, 1));
        assert!(s.bytes > 0 && s.bytes < 3 * one.bytes + 1);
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

    #[cfg(windows)]
    #[test]
    fn on_windows_a_deny_in_another_case_still_denies() {
        use Effect::*;
        use Permission::*;
        let e = effective(&[
            rule(Some("/C:/Data"), Allow, Content),
            rule(Some("/c:/data/secret"), Deny, Content),
        ])
        .unwrap();
        assert_eq!(e.permission_at("/C:/Data/Secret/x"), None);
        assert_eq!(e.permission_at("/C:/Data/ok"), Some(Content));
    }

    #[test]
    fn a_sibling_with_the_same_prefix_is_not_covered_in_any_case() {
        use Effect::*;
        use Permission::*;
        let e = effective(&[rule(Some("/C:/data"), Allow, Content)]).unwrap();
        assert_eq!(e.permission_at("/C:/Datax"), None);
        assert_eq!(e.permission_at("/C:/data/x"), Some(Content));
    }

    #[test]
    fn content_is_held_only_where_an_allow_survives_the_denies() {
        use Effect::*;
        use Permission::*;
        let has = |rules: &[Rule]| effective(rules).unwrap().has_content();
        assert!(!has(&[]));
        assert!(has(&[rule(None, Allow, Content)]));
        assert!(!has(&[rule(None, Allow, Metadata)]));
        assert!(has(&[rule(Some("/r"), Allow, Content)]));
        // a deny at or above the allow overrides it
        assert!(!has(&[
            rule(None, Allow, Content),
            rule(None, Deny, Metadata)
        ]));
        assert!(!has(&[
            rule(Some("/r/x"), Allow, Content),
            rule(Some("/r"), Deny, Content)
        ]));
        // a deny below it leaves the rest of the subtree
        assert!(has(&[
            rule(None, Allow, Content),
            rule(Some("/r/x"), Deny, Content)
        ]));
        // content on a covered path does not count when only metadata survives
        assert!(!has(&[
            rule(Some("/r"), Allow, Metadata),
            rule(Some("/r/x"), Allow, Content),
            rule(Some("/r/x"), Deny, Metadata),
        ]));
        // content on one path, metadata on another
        assert!(has(&[
            rule(Some("/a"), Allow, Metadata),
            rule(Some("/b"), Allow, Content),
        ]));
        // a "/" path is the whole Database, spelt out
        assert!(has(&[rule(Some("/"), Allow, Content)]));
        assert!(!has(&[
            rule(Some("/"), Allow, Content),
            rule(Some("/"), Deny, Metadata)
        ]));
        // a deny on /r does not cover the sibling-prefix /rx
        assert!(has(&[
            rule(Some("/rx"), Allow, Content),
            rule(Some("/r"), Deny, Metadata)
        ]));
        // one covered content allow and one that survives
        assert!(has(&[
            rule(Some("/a"), Allow, Content),
            rule(Some("/a"), Deny, Metadata),
            rule(Some("/b"), Allow, Content),
        ]));
    }

    #[test]
    fn has_content_agrees_with_permission_at_on_the_allowed_paths() {
        use Effect::*;
        use Permission::*;
        let sets: Vec<Vec<Rule>> = vec![
            vec![],
            vec![rule(None, Allow, Content)],
            vec![
                rule(Some("/r"), Allow, Content),
                rule(Some("/r"), Deny, Metadata),
            ],
            vec![
                rule(Some("/rx"), Allow, Content),
                rule(Some("/r"), Deny, Metadata),
            ],
            vec![
                rule(Some("/a"), Allow, Content),
                rule(Some("/a/b"), Deny, Metadata),
            ],
            vec![
                rule(Some("/a"), Allow, Metadata),
                rule(Some("/a/b"), Allow, Content),
            ],
            vec![
                rule(Some("/a/b"), Allow, Content),
                rule(Some("/a"), Deny, Content),
            ],
        ];
        for rules in sets {
            let e = effective(&rules).unwrap();
            let expected = e
                .allow
                .iter()
                .any(|(p, _)| e.permission_at(p) == Some(Content));
            assert_eq!(e.has_content(), expected, "{rules:?}");
        }
    }
}
