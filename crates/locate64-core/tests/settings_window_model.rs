//! A seeded random model of the Databases section: edits, commits, adds and
//! removals of Databases, Roots and globs (valid, invalid, duplicated, sharing
//! a Scan path), writes answered late or failing, outside reloads and closing
//! (the footer's button, the close question and its answers),
//! with the invariants that must hold after every step.
//!
//! The host is modelled as the real one is: a write is queued, executed later
//! (it compares the text it was based on with the file, and refuses when they
//! differ), and its answer is delivered later again. Outside edits also land
//! silently, before the window has been told (the poller's gap), so a write
//! planned on older text meets a file it has not seen.
//!
//! A "Saved" mark may appear only on the answer that says the file (or the
//! Server) took the value, and no "Saving" is left once every call is
//! answered.
//!
//! A failure names the seed and prints the steps; `MODEL_SEED=<n>` reruns one, `MODEL_SEEDS=<n>` runs seeds 1 to n, `MODEL_OFFSET=<k>` moves them to k+1 to k+n.

use crate::common;
use locate64_core::settings_window::{
    AccessEffect, AccessPermission, AccessRuleForm, AdminCall, AdminFailure, AdminOutcome,
    CloseAnswer, DatabaseRowId, ExcludePreset, FieldId, FooterButton, ListedUser, NewUserForm,
    PasswordResetForm, PickTarget, Platform, RootRowId, SaveMark, ScheduleFailure, ScheduleRequest,
    ScheduleSetting, ScheduleStatus, Secret, ServerConfigPart, ServerDatabase,
    ServerDatabaseAction, ServerDatabaseForm, ServerDatabaseSpec, ServerRemapSuggestion,
    ServerRootSpec, SettingsCategory, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, Theme, WebLinkField, WebLinkFieldError, WebLinkProblem,
    WebLinkScope, WebLinkText, WebLinksFailure, history_limit_from_text, language_from_text,
    theme_from_text, thumbnail_settings_from_text,
};
use locate64_core::{Config, TransformPreset, WebLinkRule};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, value};

/// How many seeds run by default (a few seconds); `MODEL_SEEDS=<n>` runs more.
const SEEDS: u64 = 40;
const STEPS: usize = 70;

const SERVER: &str = "http://srv.test";

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// The Databases of a config text: name -> (one_filesystem, roots as
/// (scan path, published path, globs)).
type Doc = BTreeMap<String, (bool, Vec<(String, String, Vec<String>)>)>;

fn doc_of(text: &str) -> Option<Doc> {
    let config = Config::parse(text).ok()?;
    Some(
        config
            .databases()
            .iter()
            .map(|d| {
                let roots = d
                    .roots()
                    .iter()
                    .map(|r| {
                        (
                            r.scan_path().to_string_lossy().into_owned(),
                            r.published_path().to_string(),
                            r.exclude().to_vec(),
                        )
                    })
                    .collect();
                (d.name().to_string(), (d.one_filesystem(), roots))
            })
            .collect(),
    )
}

/// The global exclusions of a config file.
fn exclusions_of(doc: &DocumentMut) -> Vec<String> {
    doc.get("exclude")
        .and_then(Item::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect()
}

fn globs_of(doc: &Doc) -> Vec<String> {
    doc.values()
        .flat_map(|(_, roots)| roots.iter().flat_map(|r| r.2.clone()))
        .collect()
}

/// The globs some Root has more than once, with its Scan path.
fn duplicate_globs(doc: &Doc) -> BTreeSet<(&String, &String)> {
    doc.values()
        .flat_map(|(_, roots)| roots)
        .flat_map(|r| {
            let mut seen = BTreeSet::new();
            let again = r.2.iter().filter(move |g| !seen.insert(*g));
            again.map(move |g| (&r.0, g))
        })
        .collect()
}

enum Answer {
    Written,
    Failed,
    Refused(String),
}

struct Model {
    w: SettingsWindow,
    rng: Rng,
    /// What the config file holds.
    file: String,
    /// Every write by its id, and the file as the last answered one left it.
    texts: BTreeMap<u64, String>,
    acked: Option<String>,
    /// Writes the host has not executed yet: id, base, text, whether the
    /// execution will succeed.
    queue: VecDeque<(u64, String, String, bool)>,
    /// Admin calls not answered yet.
    calls: VecDeque<AdminCall>,
    /// Commands to the OS timer not answered yet; `true` for a status query.
    timer: VecDeque<bool>,
    /// Web link stores not answered yet: the list and its length.
    stores: VecDeque<(WebLinkScope, usize)>,
    /// Executed writes whose answer has not come.
    answers: VecDeque<(u64, Answer)>,
    /// The theme the user chose last, and the global patterns they added.
    theme: Option<Theme>,
    global_added: BTreeSet<String>,
    /// Global patterns the file got from outside, and those the user removed.
    outside_globals: BTreeSet<String>,
    globals_removed: BTreeSet<String>,
    /// Outside keys of the config file outside the Databases.
    markers: u32,
    /// The file as far as the window has been told.
    known: String,
    steps: Vec<String>,
    last_write: String,
    fresh: u32,
    /// Fields typed in and not committed since.
    typing: Vec<FieldId>,
    /// Globs the user removed or replaced (or whose Root or Database went).
    removed_globs: BTreeSet<String>,
    /// Root and glob the preset added while a field of that Root held the
    /// same glob uncommitted: the Root has it twice by the user's own doing.
    doubled_globs: BTreeSet<(RootRowId, String)>,
    /// The Scan paths each Root has been shown with.
    scan_paths: BTreeMap<RootRowId, BTreeSet<String>>,
    /// Databases the user removed.
    removed_databases: BTreeSet<String>,
    /// How many Roots may have gone: the ones the user or the file removed.
    root_budget: usize,
    /// Text typed in a field and not committed since.
    typed_text: BTreeMap<FieldId, String>,
    /// A `ConfigReloaded` is being handled.
    reloading: bool,
    /// Writes of ours happened since the last `ConfigObserved`.
    unobserved: bool,
    /// Index deletions confirmed and not queued yet.
    deletions: BTreeSet<String>,
    /// The file before an outside edit left it unreadable; it is repaired
    /// to this (plus a marker) later.
    broken: Option<String>,
    /// Names the user typed into a Database name field (a Database may be
    /// shown under one of them while it waits to be renamed).
    typed_names: BTreeSet<String>,
    /// The Database rows the user confirmed removing together with the Index.
    deleted_rows: BTreeSet<DatabaseRowId>,
    /// The row the open removal question is about.
    removal_asked: Option<DatabaseRowId>,
    /// The Servers the window signed in (the token id) or out (`None`), and
    /// the ones it removed.
    servers: BTreeMap<String, Option<i64>>,
    servers_removed: BTreeSet<String>,
    /// Servers added to the file by hand.
    outside_servers: BTreeSet<String>,
    /// The file has `[appearance]` as an inline table with a key of its own.
    inline_appearance: bool,
    /// The event being handled is a close request that stops the waiting.
    escaping: bool,
    /// The writes the host answered `ConfigWritten`.
    written: BTreeSet<u64>,
    /// The highest `seq` of a "Saved" mark seen.
    mark_seq: u64,
    /// The last write id the window had issued at the last reload.
    issued_at_reload: u64,
    /// The names and Scan paths each Database row has shown.
    rows: BTreeMap<DatabaseRowId, (BTreeSet<String>, BTreeSet<String>)>,
    /// Rows whose removal the User confirmed and that were not shown again
    /// since, each with the Databases changed by hand while the removal was
    /// not in the file (or before, unknown to the window): it may be back.
    confirmed: BTreeMap<DatabaseRowId, BTreeSet<String>>,
    /// Rows of `confirmed` whose removal the file has had.
    removal_landed: BTreeSet<DatabaseRowId>,
    /// Databases changed or removed by hand that the window has not been
    /// told of.
    unseen_hand_edits: BTreeSet<String>,
    /// Values set by hand while no write was in flight, by Database and, for
    /// a Root's, its Scan path. They stay until the User or another hand edit
    /// touches that Database.
    hand_values: BTreeMap<(String, Option<String>), Option<String>>,
    /// Databases removed by hand that the file has not had again since.
    removed_by_hand: BTreeSet<String>,
    /// Rows the User ever confirmed removing.
    removed_rows: BTreeSet<DatabaseRowId>,
    /// Every name of the rows whose Index the User chose to delete.
    index_names: BTreeSet<String>,
}

impl Model {
    fn new(seed: u64) -> Model {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut fresh = 0;
        let mut text = String::from("future_key = 1\n");
        let inline_appearance = rng.chance(30);
        if inline_appearance {
            text += "appearance = { theme = \"light\", extra_key = 5 }\n";
        }
        if rng.chance(30) {
            text += "servers = {}\n";
        } else {
            // signed in: it has Web links
            text += &format!(
                "\n[servers.\"{SERVER}\"]\nusername = \"ann\"\ntoken_id = 1\ntoken_storage = \"file\"\n"
            );
        }
        for d in 0..1 + rng.below(3) {
            text += &format!("\n[databases.d{d}]\n");
            for _ in 0..1 + rng.below(3) {
                fresh += 1;
                text += &format!(
                    "\n[[databases.d{d}.roots]]\nscan_path = \"{}\"\n",
                    common::root(&format!("/r{fresh}"))
                );
                if rng.chance(30) {
                    fresh += 1;
                    text += &format!(
                        "published_path = \"{}\"\n",
                        common::root(&format!("/p{fresh}"))
                    );
                }
                let globs: Vec<String> = (0..rng.below(4))
                    .map(|_| {
                        fresh += 1;
                        format!("\"**/g{fresh}\"")
                    })
                    .collect();
                if !globs.is_empty() {
                    text += &format!("exclude = [{}]\n", globs.join(", "));
                }
            }
        }
        // a file with Windows line endings
        if rng.chance(25) {
            text = text.replace('\n', "\r\n");
        }
        let platform = Platform {
            // for the inline forms of a Server's admin sections
            admin_servers: vec![SERVER.into()],
            // for the fields that commit like every other
            schedule_backend: true,
            native_thumbnails: true,
            ..Platform::default()
        };
        let mut w = SettingsWindow::new(&text, platform).unwrap();
        // the Web links of the signed-in Server are there from the start
        w.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
        w.send(Ev::WebLinksLoaded {
            server: SERVER.into(),
            admin: vec![WebLinkText::new("/a", "https://s.test/a")],
            own: vec![WebLinkText::new("/b", "https://s.test/b")],
        });
        w.drain_commands();
        let text_known = text.clone();
        let rows = w
            .view()
            .databases
            .iter()
            .map(|d| {
                let scans = d.roots.iter().map(|r| r.scan_path.clone()).collect();
                (d.id, (BTreeSet::from([d.name.clone()]), scans))
            })
            .collect();
        Model {
            w,
            rng,
            file: text,
            texts: BTreeMap::new(),
            acked: None,
            queue: VecDeque::new(),
            calls: VecDeque::new(),
            timer: VecDeque::new(),
            stores: VecDeque::new(),
            answers: VecDeque::new(),
            theme: None,
            global_added: BTreeSet::new(),
            outside_globals: BTreeSet::new(),
            globals_removed: BTreeSet::new(),
            markers: 0,
            known: text_known,
            steps: Vec::new(),
            last_write: String::new(),
            fresh,
            typing: Vec::new(),
            removed_globs: BTreeSet::new(),
            doubled_globs: BTreeSet::new(),
            scan_paths: BTreeMap::new(),
            removed_databases: BTreeSet::new(),
            root_budget: 0,
            typed_text: BTreeMap::new(),
            reloading: false,
            unobserved: false,
            deletions: BTreeSet::new(),
            broken: None,
            typed_names: BTreeSet::new(),
            deleted_rows: BTreeSet::new(),
            removal_asked: None,
            servers: BTreeMap::new(),
            servers_removed: BTreeSet::new(),
            outside_servers: BTreeSet::new(),
            inline_appearance,
            escaping: false,
            written: BTreeSet::new(),
            mark_seq: 0,
            issued_at_reload: 0,
            rows,
            confirmed: BTreeMap::new(),
            unseen_hand_edits: BTreeSet::new(),
            removal_landed: BTreeSet::new(),
            hand_values: BTreeMap::new(),
            removed_by_hand: BTreeSet::new(),
            removed_rows: BTreeSet::new(),
            index_names: BTreeSet::new(),
        }
    }

    fn fresh(&mut self, prefix: &str) -> String {
        self.fresh += 1;
        format!("{prefix}{}", self.fresh)
    }

    fn send(&mut self, ev: Ev) {
        let mut line = format!("{ev:?}");
        if std::env::var("MODEL_FULL").is_err() {
            line.truncate(160);
        }
        self.steps.push(line);
        match &ev {
            Ev::ConfigWritten { id } => {
                self.acked = self.texts.get(id).cloned();
                if let Some(t) = self.texts.get(id) {
                    self.known = t.clone();
                }
            }
            Ev::ConfigReloaded { text } => {
                self.known = text.clone();
                // as in the window: only news moves it, not one of our own
                // texts coming back or a file that cannot be read
                if text.parse::<DocumentMut>().is_ok() && !self.texts.values().any(|t| t == text) {
                    self.issued_at_reload = self.texts.keys().max().copied().unwrap_or(0);
                }
            }
            Ev::ConfigObserved { text } => self.known = text.clone(),
            // what the host found for a write made before the last reload may
            // be older than that: the window drops it, and it is the watcher
            // that reports the file
            Ev::ConfigWriteRefused { id, current } if *id > self.issued_at_reload => {
                self.known = current.clone()
            }
            _ => {}
        }
        self.reloading = matches!(ev, Ev::ConfigReloaded { .. });
        match &ev {
            Ev::RemoveDatabaseRequested { database } => self.removal_asked = Some(*database),
            Ev::RemoveDatabaseConfirmed { delete_index } => {
                if let Some(row) = self.removal_asked {
                    self.confirmed.insert(row, self.unseen_hand_edits.clone());
                    self.removal_landed.remove(&row);
                    self.removed_rows.insert(row);
                    if *delete_index {
                        self.deleted_rows.insert(row);
                        if let Some((names, _)) = self.rows.get(&row) {
                            self.index_names.extend(names.iter().cloned());
                        }
                    }
                }
            }
            Ev::FieldEdited { field, value } => {
                if matches!(field, FieldId::DatabaseName(_)) {
                    self.typed_names.insert(value.clone());
                }
                self.typed_text.insert(field.clone(), value.clone());
            }
            Ev::FieldCommitted { field }
            | Ev::FieldMineKept { field }
            | Ev::FieldFileValueUsed { field } => {
                self.typed_text.remove(field);
            }
            // Save takes what is typed (a field in conflict stays as it is),
            // Discard drops it
            Ev::FooterPressed if self.w.view().footer.saving.is_none() => self.typed_text.clear(),
            Ev::CloseQuestionAnswered {
                answer: CloseAnswer::Save,
            } if self.w.view().close_question.is_some() => self.typed_text.clear(),
            Ev::ConfigObserved { .. } => self.unobserved = false,
            _ => {}
        }
        let discards = matches!(
            ev,
            Ev::CloseQuestionAnswered {
                answer: CloseAnswer::Discard
            }
        ) && self.w.view().close_question.is_some();
        // a change that could not be written is given up with the rest
        let given_up = discards && self.w.view().config_write_error.is_some();
        if discards {
            self.typed_text.clear();
            self.typing.clear();
        }
        let written_so_far = self.texts.len();
        // a second close request stops waiting for the writes
        self.escaping = matches!(ev, Ev::CloseRequested) && self.w.view().footer.saving.is_some();
        // keeping ours in a conflict removes the glob the file has
        if let Ev::FieldMineKept {
            field: FieldId::Exclude(root, k),
        } = &ev
        {
            let theirs = self
                .w
                .view()
                .databases
                .iter()
                .flat_map(|d| &d.roots)
                .filter(|r| r.id == *root)
                .find_map(|r| r.exclude.get(*k)?.conflict.clone());
            self.removed_globs.extend(theirs);
        }
        self.forget_hand_values(&ev);
        let sent = ev.clone();
        let before: Vec<(DatabaseRowId, String)> = self
            .w
            .view()
            .databases
            .iter()
            .map(|d| (d.id, d.name.clone()))
            .collect();
        self.w.send(ev);
        self.check_marks(&sent);
        // (one that was never written goes without a question)
        let asked = match sent {
            Ev::RemoveDatabaseRequested { database } => Some(database),
            _ => None,
        };
        let view = self.w.view();
        let shown: BTreeSet<DatabaseRowId> = view.databases.iter().map(|d| d.id).collect();
        // what the User did not remove stays, unless someone else removed it
        // (a row whose Database was changed by hand may be read anew)
        // (an unreadable file has what it had before)
        let file = doc_of(self.broken.as_deref().unwrap_or(&self.file)).unwrap_or_default();
        self.removed_by_hand.retain(|n| !file.contains_key(n));
        for (row, name) in before.iter().filter(|(row, _)| !shown.contains(row)) {
            let by_hand = self.rows.get(row).is_some_and(|(names, _)| {
                !names.is_disjoint(&self.unseen_hand_edits)
                    || !names.is_disjoint(&self.removed_by_hand)
            });
            assert!(
                discards
                    || by_hand
                    || asked == Some(*row)
                    || self.confirmed.contains_key(row)
                    // a removal the view took back, that the file has all the same
                    || self.removed_rows.contains(row)
                        && self.rows.get(row).is_some_and(|(names, _)| {
                            names.iter().all(|n| !file.contains_key(n))
                        }),
                "{name} is gone though nobody removed it"
            );
        }
        // a removed row that is shown again is visibly undone
        self.confirmed.retain(|row, _| !shown.contains(row));
        // (an unreadable file tells it nothing)
        if self.known == self.file && self.broken.is_none() {
            self.unseen_hand_edits.clear();
        }
        for d in self.w.view().databases {
            let (names, scans) = self.rows.entry(d.id).or_default();
            names.insert(d.name.clone());
            scans.extend(d.roots.iter().map(|r| r.scan_path.clone()));
        }
        for root in self.w.view().databases.iter().flat_map(|d| &d.roots) {
            let shown = self.scan_paths.entry(root.id).or_default();
            shown.insert(root.scan_path.clone());
        }
        if std::env::var("MODEL_VIEW").is_ok() {
            let v = self.w.view();
            let shown: Vec<String> = v
                .databases
                .iter()
                .map(|d| {
                    format!(
                        "[{}: {}]",
                        d.name,
                        d.roots
                            .iter()
                            .map(|r| format!(
                                "{}={:?}",
                                r.scan_path,
                                r.exclude
                                    .iter()
                                    .map(|g| g.glob.as_str())
                                    .collect::<Vec<_>>()
                            ))
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                })
                .collect();
            self.steps.push(format!("  view: {}", shown.join(" ")));
        }
        self.after_event();
        if discards {
            assert_eq!(self.texts.len(), written_so_far, "Discard wrote");
        }
        if given_up && self.queue.is_empty() && self.answers.is_empty() {
            self.forget_given_up();
        }
        self.check_footer();
    }

    /// A new "Saved" mark is true: the answer just handled says so, and what
    /// it marks is in a text the file took.
    fn check_marks(&mut self, ev: &Ev) {
        // as in the window: a refusal of a write whose text the file holds is
        // that write done
        let landed = match ev {
            Ev::ConfigWriteRefused { id, current } if self.texts.get(id) == Some(current) => {
                Some(Ev::ConfigWritten { id: *id })
            }
            _ => None,
        };
        let ev = landed.as_ref().unwrap_or(ev);
        if let Ev::ConfigWritten { id } = ev {
            self.written.insert(*id);
        }
        let v = self.w.view();
        let mut fresh = Vec::new();
        let mut highest = self.mark_seq;
        for (id, mark) in &v.marks {
            if let SaveMark::Saved { seq } = mark
                && *seq > self.mark_seq
            {
                highest = highest.max(*seq);
                fresh.push(id.as_str());
            }
        }
        self.mark_seq = highest;
        for id in fresh {
            let mut parts = id.split('\n');
            let name = parts.next().unwrap_or_default();
            match name {
                "public-url" | "guest-access" | "user-disabled" | "server-exclusions"
                | "server-remap" => {
                    assert!(
                        matches!(ev, Ev::AdminResponded { result: Ok(_), .. }),
                        "{id:?} saved on {ev:?}"
                    );
                }
                "web-link" => assert!(
                    matches!(ev, Ev::WebLinksStored { result: Ok(()), .. }),
                    "{id:?} saved on {ev:?}"
                ),
                "schedule" => assert!(
                    matches!(ev, Ev::ScheduleChanged { result: Ok(()) }),
                    "{id:?} saved on {ev:?}"
                ),
                _ => {
                    let Ev::ConfigWritten { id: write } = ev else {
                        panic!("{id:?} saved on {ev:?}");
                    };
                    // the General page's values are the answered write's
                    let text = &self.texts[write];
                    match name {
                        "theme" => assert_eq!(theme_from_text(text), v.appearance.theme),
                        "language" => {
                            assert_eq!(language_from_text(text, None), v.appearance.language)
                        }
                        "history-limit" => {
                            assert_eq!(history_limit_from_text(text), v.history.limit)
                        }
                        "network-limit" => assert_eq!(
                            Some(thumbnail_settings_from_text(text).network_limit_mb),
                            v.thumbnails.as_ref().map(|t| t.network_limit_mb)
                        ),
                        _ => {}
                    }
                    let row: u64 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
                    let is = |id_of: &dyn std::fmt::Debug| {
                        format!("{id_of:?}").ends_with(&format!("({row})"))
                    };
                    let database = v.databases.iter().find(|d| is(&d.id));
                    let root = v
                        .databases
                        .iter()
                        .flat_map(|d| &d.roots)
                        .find(|r| is(&r.id));
                    let shown = match name {
                        "database-name" => database.map(|d| d.name.clone()),
                        "scan-path" => root.map(|r| r.scan_path.clone()),
                        "exclusion" => parts.next().map(str::to_string),
                        _ => None,
                    };
                    let took = self.written.iter().any(|w| {
                        let Some(doc) = self.texts.get(w).and_then(|t| doc_of(t)) else {
                            return false;
                        };
                        match (name, &shown) {
                            ("database-name", Some(n)) => doc.contains_key(n),
                            ("scan-path", Some(p)) => doc
                                .values()
                                .any(|(_, roots)| roots.iter().any(|r| r.0 == *p)),
                            ("exclusion", Some(g)) => globs_of(&doc).contains(g),
                            _ => true,
                        }
                    });
                    assert!(took, "{id:?} ({shown:?}) saved, but no write had it");
                }
            }
        }
    }

    /// The footer never says Close over a conflict, and "Saving, then
    /// closing…" only while an answer is owed.
    fn check_footer(&mut self) {
        let v = self.w.view();
        if self.calls.is_empty() && self.timer.is_empty() && self.stores.is_empty() {
            let saving: Vec<&String> = v
                .marks
                .iter()
                .filter(|(_, m)| **m == SaveMark::Saving)
                .map(|(id, _)| id)
                .collect();
            assert!(
                saving.is_empty(),
                "nothing is out, yet {saving:?} is saving"
            );
        }
        if v.footer.saving.is_some() {
            assert!(
                !self.queue.is_empty()
                    || !self.answers.is_empty()
                    || !self.calls.is_empty()
                    || !self.timer.is_empty()
                    || !self.stores.is_empty(),
                "the window waits for nothing"
            );
        }
        if v.footer.button == FooterButton::Close {
            let conflict = v.databases.iter().any(|d| {
                d.name_conflict.is_some()
                    || d.transform_custom_id_conflict.is_some()
                    || d.roots.iter().any(|r| {
                        r.scan_path_conflict.is_some()
                            || r.published_path_conflict.is_some()
                            || r.exclude.iter().any(|g| g.conflict.is_some())
                    })
            });
            assert!(!conflict, "Close over a conflict");
            let filled = |rules: &[ServerRemapSuggestion]| {
                rules
                    .iter()
                    .filter(|r| !r.from.is_empty() || !r.to.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let typed = v
                .admin
                .iter()
                .flat_map(|a| &a.servers)
                .flat_map(|s| &s.databases.databases)
                .any(|d| {
                    d.remap_draft
                        .as_ref()
                        .is_some_and(|r| filled(r) != filled(&d.remap_suggestions))
                });
            assert!(!typed, "Close over typed suggested Remap rules");
        }
    }

    /// Suggested Remap rules over a few prefixes and targets, so that typed
    /// and stored ones often meet.
    fn suggestions(&mut self) -> Vec<ServerRemapSuggestion> {
        let mut rules = Vec::new();
        for from in ["/a", "/b", "/c"] {
            if self.rng.chance(40) {
                let to = ["/1", "/2", "/3", ""][self.rng.below(4)];
                rules.push(ServerRemapSuggestion {
                    from: from.into(),
                    to: to.into(),
                });
            }
        }
        if self.rng.chance(15) {
            rules.push(ServerRemapSuggestion {
                from: String::new(),
                to: String::new(),
            });
        }
        rules
    }

    /// The suggested Remap rules the window shows: stored, and in the editor.
    fn shown_suggestions(
        &mut self,
        database: &str,
    ) -> Option<(
        Vec<ServerRemapSuggestion>,
        Option<Vec<ServerRemapSuggestion>>,
    )> {
        let admin = self.w.view().admin?;
        let server = admin.servers.into_iter().find(|s| s.server == SERVER)?;
        let mut databases = server.databases.databases.into_iter();
        let found = databases.find(|d| d.spec.name == database)?;
        Some((found.remap_suggestions, found.remap_draft))
    }

    /// The Server lists its Databases with other rules, or fewer of them.
    /// Another Admin's new rule is in the editor afterwards, unless the user's
    /// own rule has its prefix.
    fn list_suggestions(&mut self) {
        // often with an edit in the editor, which the list arrives under
        for name in ["notes", "films"] {
            if self.rng.chance(50)
                && let Some((stored, draft)) = self.shown_suggestions(name)
            {
                let mut rules = draft.unwrap_or(stored);
                match self.rng.below(3) {
                    0 if !rules.is_empty() => {
                        rules.remove(self.rng.below(rules.len()));
                    }
                    1 if !rules.is_empty() => {
                        let i = self.rng.below(rules.len());
                        rules[i].to = self.fresh("/mine");
                    }
                    _ => rules.push(ServerRemapSuggestion {
                        from: self.fresh("/mine"),
                        to: "/1".into(),
                    }),
                }
                self.send(Ev::ServerRemapSuggestionsEdited {
                    server: SERVER.into(),
                    database: name.into(),
                    rules: Some(rules),
                });
            }
        }
        let mut listed = Vec::new();
        let mut added = Vec::new();
        for name in ["notes", "films"] {
            if !self.rng.chance(80) {
                continue;
            }
            let mut rules = self.suggestions();
            rules.retain(|r| !r.from.is_empty() && !r.to.is_empty());
            // with a prefix and a target of its own: nothing to mistake it for
            if self.rng.chance(50) {
                let new = ServerRemapSuggestion {
                    from: self.fresh("/theirs"),
                    to: self.fresh("/to"),
                };
                added.push((name, new.clone()));
                rules.push(new);
            }
            listed.push(ServerDatabase {
                spec: ServerDatabaseSpec {
                    name: name.into(),
                    transform: None,
                    one_filesystem: true,
                    schedule: None,
                    roots: vec![],
                },
                managed_by: None,
                schedule_managed_by: None,
                remap_suggestions: rules,
            });
        }
        self.send(Ev::AdminResponded {
            server: SERVER.into(),
            call: AdminCall::Databases(ServerDatabaseAction::List),
            result: Ok(AdminOutcome::ServerDatabases(listed)),
        });
        for (name, new) in added {
            if let Some((stored, draft)) = self.shown_suggestions(name) {
                let shown = draft.unwrap_or(stored);
                assert!(
                    shown.contains(&new),
                    "another Admin's {new:?} is gone: {shown:?}"
                );
            }
        }
    }

    /// The user gave up what could not be written: what is expected of the
    /// file is what the file has, or had before an edit left it unreadable (it
    /// is mended to that).
    fn forget_given_up(&mut self) {
        let text = self.broken.clone().unwrap_or_else(|| self.file.clone());
        let Ok(doc) = text.parse::<DocumentMut>() else {
            return;
        };
        self.theme = None;
        let have: BTreeSet<String> = doc
            .get("exclude")
            .and_then(Item::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        self.global_added.retain(|g| have.contains(g));
        self.globals_removed.retain(|g| !have.contains(g));
        let servers = doc.get("servers").and_then(Item::as_table_like);
        self.servers.clear();
        self.servers_removed
            .retain(|url| servers.and_then(|s| s.get(url)).is_none());
        if let Some(databases) = doc_of(&text) {
            self.deletions.retain(|n| !databases.contains_key(n));
        }
    }

    /// Takes the window's commands the way a host does.
    fn after_event(&mut self) {
        for c in self.w.drain_commands() {
            match c {
                Cmd::AdminRequest { action, .. } => self.calls.push_back(action.call()),
                Cmd::InstallSchedule { .. } | Cmd::RemoveSchedule => self.timer.push_back(false),
                Cmd::QuerySchedule => self.timer.push_back(true),
                Cmd::StoreAdminWebLinks { links, .. } => {
                    self.check_store(WebLinkScope::Admin, &links)
                }
                Cmd::StoreOwnWebLinks { links, .. } => self.check_store(WebLinkScope::Own, &links),
                Cmd::WriteConfig { id, text, base } => {
                    let ok = self.rng.chance(85);
                    self.steps.push(format!(
                        "  -> write #{id} ({}, {} Databases) {}",
                        if ok { "ok" } else { "fails" },
                        doc_of(&text).map_or(0, |d| d.len()),
                        text.lines()
                            .filter(|l| l.starts_with("exclude") || l.starts_with("scan_path"))
                            .collect::<Vec<_>>()
                            .join(" | ")
                    ));
                    self.unobserved = true;
                    self.last_write = text.clone();
                    self.texts.insert(id, text.clone());
                    self.check_emitted(&text);
                    self.queue.push_back((id, base, text, ok));
                }
                Cmd::DeleteIndex { database } => {
                    self.steps.push(format!("  -> delete index {database}"));
                    // asked for on the answer of the write that removed it, or
                    // once the file is seen to have lost the Database
                    let file = doc_of(&self.file)
                        .or_else(|| self.broken.as_deref().and_then(doc_of))
                        .unwrap_or_default();
                    assert!(
                        !file.contains_key(&database),
                        "the Index of {database} is deleted while the file still has it"
                    );
                    let shown = self.w.view().databases.iter().any(|d| {
                        // by row: a new Database may have got the default
                        // name of the removed one
                        d.name == database
                            && self.deleted_rows.contains(&d.id)
                            && d.error.is_none()
                            && d.name_conflict.is_none()
                            // an unwritten Database that got the same default
                            // name is not the removed one shown again
                            && d.roots.iter().all(|r| {
                                r.scan_path_error.is_none()
                                    && r.published_path_error.is_none()
                                    && r.exclude.iter().all(|g| g.error.is_none())
                            })
                            && !self.typed_names.contains(&database)
                    });
                    assert!(
                        !shown,
                        "the Index of {database} is deleted while the view shows it again"
                    );
                    assert!(
                        self.index_names.contains(&database),
                        "the Index of {database} is deleted though the User never chose that"
                    );
                    self.deletions.remove(&database);
                }
                Cmd::CloseWindow => {
                    self.steps.push("  -> close".into());
                    assert!(
                        self.escaping || self.queue.is_empty() && self.answers.is_empty(),
                        "closed with a write in flight"
                    );
                    assert!(
                        self.escaping || self.stores.is_empty(),
                        "closed with a Web link store in flight"
                    );
                    assert_eq!(
                        self.w.view().footer.button,
                        FooterButton::Close,
                        "closed with something pending"
                    );
                }
                _ => {}
            }
        }
    }

    /// One store per list at a time, of links the Server can take.
    fn check_store(&mut self, scope: WebLinkScope, links: &[WebLinkText]) {
        self.steps.push(format!("  -> store {scope:?} {links:?}"));
        assert!(
            self.stores.iter().all(|(s, _)| *s != scope),
            "two stores of one list at once"
        );
        for l in links {
            assert!(
                WebLinkRule::new(&l.prefix, &l.url, false).is_ok(),
                "an invalid link is sent: {l:?}"
            );
        }
        self.stores.push_back((scope, links.len()));
    }

    fn answer_store(&mut self, result: Result<(), WebLinksFailure>) {
        if let Some((scope, _)) = self.stores.pop_front() {
            self.send(Ev::WebLinksStored {
                server: SERVER.into(),
                scope,
                result,
            });
        }
    }

    fn web_link_text(&mut self) -> (String, String) {
        let prefix = ["", "bad", "/a", "/b", "/c", "/d"][self.rng.below(6)];
        let n = self.rng.below(6);
        let url = ["", "ftp://x", "https://f.test/1", "https://f.test/2"]
            .get(n)
            .copied();
        let url = url.unwrap_or("https://f.test/3");
        (prefix.into(), url.into())
    }

    /// A step on the Web links of the signed-in Server.
    fn web_links_step(&mut self) {
        let server = String::from(SERVER);
        let scope = [WebLinkScope::Admin, WebLinkScope::Own][self.rng.below(2)];
        let list = self
            .w
            .view()
            .web_links
            .and_then(|v| v.servers.into_iter().find(|s| s.url == SERVER))
            .map(|s| match scope {
                WebLinkScope::Admin => s.admin,
                WebLinkScope::Own => s.own,
            });
        let ids: Vec<u64> = list.map_or(Vec::new(), |l| l.rows.iter().map(|r| r.id).collect());
        // now and then one that is gone
        let id = ids
            .get(self.rng.below(ids.len() + 1))
            .copied()
            .unwrap_or_default();
        let (prefix, url) = self.web_link_text();
        match self.rng.below(12) {
            0 => self.send(Ev::CategoryChosen(SettingsCategory::WebLinks)),
            1 => {
                let links = |m: &mut Model| {
                    (0..m.rng.below(3))
                        .map(|i| WebLinkText::new(["/a", "/b", "/z"][i], "https://s.test/"))
                        .collect::<Vec<_>>()
                };
                let (admin, own) = (links(self), links(self));
                self.send(Ev::WebLinksLoaded { server, admin, own });
            }
            2 => self.send(Ev::ServerConfigChanged {
                server,
                part: ServerConfigPart::WebLinks,
                database: None,
            }),
            3 => self.send(Ev::WebLinkTyped {
                server,
                scope,
                id,
                prefix,
                url,
            }),
            4 => self.send(Ev::WebLinkEdited {
                server,
                scope,
                id,
                prefix,
                url,
            }),
            5 => self.send(Ev::WebLinkNewTyped {
                server,
                scope,
                prefix,
                url,
            }),
            6 => self.send(Ev::WebLinkAdded {
                server,
                scope,
                prefix,
                url,
            }),
            7 => self.send(Ev::WebLinkRemoved { server, scope, id }),
            8 => self.send(Ev::WebLinkRemoveConfirmed { server, scope }),
            _ => {
                let at = self
                    .stores
                    .front()
                    .map_or(0, |(_, len)| self.rng.below(*len + 1));
                let result = match self.rng.below(4) {
                    0 => Err(WebLinksFailure::Failed),
                    1 => Err(WebLinksFailure::Rejected(vec![WebLinkFieldError {
                        index: at,
                        field: WebLinkField::Url,
                        problem: WebLinkProblem::InvalidUrl,
                    }])),
                    _ => Ok(()),
                };
                self.answer_store(result);
            }
        }
    }

    /// What a write must be when the window emits it.
    fn check_emitted(&mut self, text: &str) {
        let Some(before) = doc_of(&self.file) else {
            return;
        };
        let new = match doc_of(text) {
            Some(d) => d,
            None => panic!(
                "a loadable config was written unloadable: {:?}",
                Config::parse(text).err()
            ),
        };
        // a reload never writes text that is only typed in a field
        if self.reloading {
            let strings = |d: &Doc| -> Vec<String> {
                d.iter()
                    .flat_map(|(n, (_, roots))| {
                        std::iter::once(n.clone()).chain(roots.iter().flat_map(|r| {
                            [r.0.clone(), r.1.clone()].into_iter().chain(r.2.clone())
                        }))
                    })
                    .collect()
            };
            // what the file has, or one of our own writes had before: writes
            // the host has not run yet are what the window builds on
            let mut was = strings(&before);
            for t in self.texts.values() {
                if let Some(d) = doc_of(t) {
                    was.extend(strings(&d));
                }
            }
            for t in self.typed_text.values() {
                assert!(
                    !strings(&new).contains(t) || was.contains(t),
                    "a reload wrote the text {t:?}, which is only typed"
                );
            }
        }
    }

    /// Invariants b and c of a write the host replaces the file with: it is
    /// based on the file as it is, so nothing the file has may be lost.
    fn check_write(&mut self, text: &str) {
        let before = doc_of(&self.file);
        let Some(before) = before else {
            return;
        };
        let new = doc_of(text).expect("a write that does not load");
        // what was edited outside the Databases stays
        for line in self.file.lines().filter(|l| l.starts_with("outside_")) {
            assert!(
                text.lines().any(|l| l == line),
                "the outside edit {line:?} was lost by a write"
            );
        }
        if duplicate_globs(&before).is_empty() {
            assert!(
                duplicate_globs(&new)
                    .iter()
                    .all(|(scan, glob)| self.doubled_globs.iter().any(|(root, own)| {
                        own == *glob && self.scan_paths[root].contains(*scan)
                    })),
                "a glob was written twice"
            );
        }
        // the User cannot move a global pattern: the file's order stays
        if let (Ok(old), Ok(new)) = (
            self.file.parse::<DocumentMut>(),
            text.parse::<DocumentMut>(),
        ) {
            let (old, new) = (exclusions_of(&old), exclusions_of(&new));
            let kept = |of: &[String], other: &[String]| -> Vec<String> {
                of.iter().filter(|p| other.contains(p)).cloned().collect()
            };
            assert_eq!(
                kept(&new, &old),
                kept(&old, &new),
                "a write undid the order of the global patterns"
            );
        }
        // nothing the user did not remove is lost
        let mut after = globs_of(&new);
        for g in globs_of(&before) {
            match after.iter().position(|a| *a == g) {
                Some(i) => {
                    after.remove(i);
                }
                None => assert!(
                    self.removed_globs.contains(&g),
                    "the glob {g} was lost without being removed"
                ),
            }
        }
        for name in before.keys() {
            assert!(
                new.contains_key(name) || self.removed_databases.contains(name),
                "the Database {name} was lost without being removed"
            );
        }
        let mut lost = 0;
        for (name, (_, roots)) in &before {
            // a name that was freed by a rename can mean another Database now
            if self.removed_databases.contains(name) {
                continue;
            }
            if let Some((_, now)) = new.get(name) {
                lost += roots.len().saturating_sub(now.len());
            }
        }
        assert!(
            lost <= self.root_budget,
            "{lost} Roots were lost, {} removed",
            self.root_budget
        );
    }

    /// Invariant d: when nothing is in the way, the view is the file.
    fn check_view(&mut self) {
        let view = self.w.view();
        let Some(doc) = doc_of(&self.file) else {
            return;
        };
        if !self.answers.is_empty()
            || self.known != self.file
            || !self.queue.is_empty()
            || view.config_write_error.is_some()
            || !self.typing.is_empty()
        {
            return;
        }
        for d in &view.databases {
            let clean = d.error.is_none()
                && d.name_conflict.is_none()
                && d.transform_error.is_none()
                && d.transform_custom_id_conflict.is_none()
                && d.roots.iter().all(|r| {
                    r.scan_path_error.is_none()
                        && r.published_path_error.is_none()
                        && r.scan_path_conflict.is_none()
                        && r.published_path_conflict.is_none()
                        && r.exclude
                            .iter()
                            .all(|g| g.error.is_none() && g.conflict.is_none())
                });
            if !clean {
                continue;
            }
            let Some((one_fs, roots)) = doc.get(&d.name) else {
                panic!("the view shows {} as saved, the file has none", d.name);
            };
            assert_eq!(d.one_filesystem, *one_fs, "one_filesystem of {}", d.name);
            let view_roots: Vec<(String, String, Vec<String>)> = d
                .roots
                .iter()
                .map(|r| {
                    (
                        r.scan_path.clone(),
                        r.published_path.clone(),
                        r.exclude.iter().map(|g| g.glob.clone()).collect(),
                    )
                })
                .collect();
            let file_roots: Vec<(String, String, Vec<String>)> = roots
                .iter()
                .map(|r| (r.0.clone(), r.1.clone(), r.2.clone()))
                .collect();
            assert_eq!(view_roots, file_roots, "the Roots of {} as saved", d.name);
        }
        // a file's Database that the view has no row for (it may be shown
        // with an error under another name while being renamed)
        let names: BTreeSet<&String> = view.databases.iter().map(|d| &d.name).collect();
        for name in doc.keys() {
            if !names.contains(name)
                && view.databases.iter().all(|d| {
                    d.error.is_none() && d.name_conflict.is_none() && d.transform_error.is_none()
                })
            {
                panic!("the file has {name}, the view shows no such Database");
            }
        }
    }

    /// A glob typed in and not committed follows its text when the file
    /// inserts or drops globs before it: the field is named by its index, so
    /// the index is looked up again (a field whose text is nowhere is gone).
    fn follow_typed_globs(&mut self) {
        let view = self.w.view();
        for field in self.typing.clone() {
            let FieldId::Exclude(root, at) = field else {
                continue;
            };
            let Some(text) = self.typed_text.get(&field).cloned() else {
                continue;
            };
            let globs: Option<Vec<&str>> = view
                .databases
                .iter()
                .flat_map(|d| &d.roots)
                .find(|r| r.id == root)
                .map(|r| r.exclude.iter().map(|g| g.glob.as_str()).collect());
            let Some(globs) = globs else {
                continue;
            };
            if globs.get(at) == Some(&text.as_str()) {
                continue;
            }
            let found: Vec<usize> = (0..globs.len()).filter(|&k| globs[k] == text).collect();
            let now = FieldId::Exclude(root, found.first().copied().unwrap_or(at));
            if found.is_empty() || now == field {
                continue;
            }
            self.typing.retain(|f| *f != field);
            self.typed_text.remove(&field);
            self.typing.push(now.clone());
            self.typed_text.insert(now, text);
        }
    }

    /// The "Add User" and "Reset password" forms: typed, closed, sent by
    /// their buttons; the Users listed, at times without one of them.
    fn user_forms_step(&mut self) {
        let server = SERVER.to_string();
        let name = ["", "ann", "carol"][self.rng.below(3)].to_string();
        let password = Secret::new(["", "hunter2"][self.rng.below(2)]);
        match self.rng.below(6) {
            0 | 1 => {
                let form = (self.rng.below(4) > 0).then_some(NewUserForm { name, password });
                self.send(Ev::AdminUserFormEdited { server, form });
            }
            2 | 3 => {
                let form = (self.rng.below(4) > 0).then_some(PasswordResetForm {
                    user: name,
                    password,
                });
                self.send(Ev::AdminPasswordFormEdited { server, form });
            }
            4 => {
                let ev = if self.rng.chance(50) {
                    Ev::AdminUserCreateRequested {
                        server,
                        name,
                        password,
                    }
                } else {
                    Ev::AdminPasswordResetRequested {
                        server,
                        name,
                        password,
                    }
                };
                self.send(ev);
            }
            _ => {
                let users = ["ann", "carol"]
                    .iter()
                    .filter(|_| self.rng.chance(80))
                    .map(|n| ListedUser {
                        name: n.to_string(),
                        is_admin: false,
                        disabled: false,
                        managed: Default::default(),
                    })
                    .collect();
                self.send(Ev::AdminResponded {
                    server,
                    call: AdminCall::ListUsers,
                    result: Ok(AdminOutcome::Users(users)),
                });
            }
        }
        assert!(!format!("{:?}", self.w.view()).contains("hunter2"));
    }

    fn step(&mut self) {
        self.follow_typed_globs();
        let view = self.w.view();
        let nd = view.databases.len();
        let pick = self.rng.below(64);
        // the pieces a step may aim at
        let d = (nd > 0).then(|| self.rng.below(nd));
        let dv = d.map(|d| &view.databases[d]);
        let r = dv.and_then(|dv| (!dv.roots.is_empty()).then(|| self.rng.below(dv.roots.len())));
        let rv = r.and_then(|r| dv.map(|dv| &dv.roots[r]));
        let g =
            rv.and_then(|rv| (!rv.exclude.is_empty()).then(|| self.rng.below(rv.exclude.len())));
        // existing texts to clash with
        let all_scans: Vec<String> = view
            .databases
            .iter()
            .flat_map(|d| d.roots.iter().map(|r| r.scan_path.clone()))
            .collect();
        let all_pubs: Vec<String> = view
            .databases
            .iter()
            .flat_map(|d| d.roots.iter().map(|r| r.published_path.clone()))
            .collect();
        let other_globs: Vec<String> = view
            .databases
            .iter()
            .flat_map(|d| d.roots.iter())
            .filter(|r| Some(r.id) != rv.map(|rv| rv.id))
            .flat_map(|r| r.exclude.iter().map(|g| g.glob.clone()))
            .filter(|g| !rv.is_some_and(|rv| rv.exclude.iter().any(|o| o.glob == *g)))
            .collect();
        let all_names: Vec<String> = view.databases.iter().map(|d| d.name.clone()).collect();
        match pick {
            0..=4 => {
                // type into a field, maybe commit
                let kind = self.rng.below(4);
                let (field, current) = match (kind, dv, rv) {
                    (0, Some(dv), _) => (FieldId::DatabaseName(dv.id), dv.name.clone()),
                    (1, _, Some(rv)) => (FieldId::ScanPath(rv.id), rv.scan_path.clone()),
                    (2, _, Some(rv)) => (FieldId::PublishedPath(rv.id), rv.published_path.clone()),
                    (_, _, Some(rv)) if g.is_some() => {
                        let g = g.unwrap();
                        (FieldId::Exclude(rv.id, g), rv.exclude[g].glob.clone())
                    }
                    _ => return,
                };
                let value = match (&field, self.rng.below(5)) {
                    (FieldId::DatabaseName(_), 0) => "bad name".to_string(),
                    (FieldId::DatabaseName(_), 1) if !all_names.is_empty() => {
                        all_names[self.rng.below(all_names.len())].clone()
                    }
                    (FieldId::DatabaseName(_), _) => self.fresh("db"),
                    (FieldId::ScanPath(_), 0) => "rel".to_string(),
                    (FieldId::ScanPath(_), 1 | 2) if !all_scans.is_empty() => {
                        all_scans[self.rng.below(all_scans.len())].clone()
                    }
                    (FieldId::ScanPath(_), 3) if !all_scans.is_empty() => {
                        format!("{}/sub", all_scans[self.rng.below(all_scans.len())])
                    }
                    (FieldId::ScanPath(_), _) => common::root(&self.fresh("/s")),
                    (FieldId::PublishedPath(_), 0) => "rel".to_string(),
                    (FieldId::PublishedPath(_), 1 | 2) if !all_pubs.is_empty() => {
                        let p = all_pubs[self.rng.below(all_pubs.len())].clone();
                        if self.rng.chance(40) {
                            format!("{p}/")
                        } else {
                            p
                        }
                    }
                    (FieldId::PublishedPath(_), _) => common::root(&self.fresh("/q")),
                    (_, 0) => "[".to_string(),
                    // a glob another Root has (one of this Root's own would be
                    // a duplicate by the user's own doing)
                    (_, 1) if !other_globs.is_empty() => {
                        other_globs[self.rng.below(other_globs.len())].clone()
                    }
                    (_, _) => self.fresh("**/n"),
                };
                match field {
                    FieldId::Exclude(..) => {
                        self.removed_globs.insert(current);
                    }
                    FieldId::DatabaseName(_) => {
                        self.deletions.remove(&current);
                        self.removed_databases.insert(current);
                    }
                    _ => {}
                }
                self.send(Ev::FieldEdited {
                    field: field.clone(),
                    value,
                });
                if self.rng.chance(70) {
                    self.send(Ev::FieldCommitted {
                        field: field.clone(),
                    });
                    self.typing.retain(|f| *f != field);
                } else if !self.typing.contains(&field) {
                    self.typing.push(field);
                }
            }
            5 | 6 => {
                if self.typing.is_empty() {
                    return;
                }
                let k = self.rng.below(self.typing.len());
                let field = self.typing.remove(k);
                self.send(Ev::FieldCommitted { field });
            }
            7 => {
                if let Some(dv) = dv {
                    let value = !dv.one_filesystem;
                    self.send(Ev::OneFilesystemSet {
                        database: dv.id,
                        value,
                    });
                }
            }
            8 => {
                if let Some(dv) = dv {
                    let choice = if self.rng.chance(50) {
                        TransformPreset::None
                    } else {
                        TransformPreset::AccentFolding
                    };
                    self.send(Ev::TransformChosen {
                        database: dv.id,
                        choice,
                    });
                }
            }
            9 => {
                self.send(Ev::AddDatabase);
                if self.rng.chance(60) {
                    self.take_a_name_given_up();
                }
            }
            10 => {
                if let Some(dv) = dv {
                    self.send(Ev::RemoveDatabaseRequested { database: dv.id });
                    match self.rng.below(3) {
                        0 => self.send(Ev::RemoveDatabaseCancelled),
                        n => {
                            let delete_index = n == 2;
                            let known =
                                doc_of(&self.file).is_some_and(|d| d.contains_key(&dv.name));
                            for r in &dv.roots {
                                self.removed_globs
                                    .extend(r.exclude.iter().map(|g| g.glob.clone()));
                                // in conflict the file has its own glob, which
                                // goes with the Database too
                                self.removed_globs
                                    .extend(r.exclude.iter().filter_map(|g| g.conflict.clone()));
                            }
                            let name_is_the_files =
                                !self.typing.contains(&FieldId::DatabaseName(dv.id))
                                    && dv.error.is_none()
                                    && dv.name_conflict.is_none();
                            // a name some row gave up is no longer one Index's owner
                            let name_was_given_up = self.removed_databases.contains(&dv.name);
                            self.removed_databases.insert(dv.name.clone());
                            if delete_index && known && name_is_the_files && !name_was_given_up {
                                self.deletions.insert(dv.name.clone());
                            } else if !delete_index {
                                // the second answer is the one that counts
                                self.deletions.remove(&dv.name);
                            }
                            self.send(Ev::RemoveDatabaseConfirmed { delete_index });
                        }
                    }
                }
            }
            11 => {
                if let Some(dv) = dv {
                    self.send(Ev::AddRoot { database: dv.id });
                }
            }
            12 => {
                if let Some(dv) = dv {
                    self.send(Ev::AddRootByPickingRequested { database: dv.id });
                    let path = if !all_scans.is_empty() && self.rng.chance(50) {
                        all_scans[self.rng.below(all_scans.len())].clone()
                    } else {
                        common::root(&self.fresh("/f"))
                    };
                    self.send(Ev::FolderPicked {
                        target: PickTarget::NewRoot(dv.id),
                        path,
                    });
                }
            }
            13 => {
                if let Some(rv) = rv {
                    self.root_budget += 1;
                    self.removed_globs
                        .extend(rv.exclude.iter().map(|g| g.glob.clone()));
                    self.send(Ev::RemoveRoot { root: rv.id });
                }
            }
            14 | 15 => {
                if let Some(rv) = rv {
                    let glob = match self.rng.below(4) {
                        0 => "[".to_string(),
                        1 if !other_globs.is_empty() => {
                            other_globs[self.rng.below(other_globs.len())].clone()
                        }
                        _ => self.fresh("**/a"),
                    };
                    self.send(Ev::ExcludeAdded { root: rv.id, glob });
                }
            }
            16 => {
                if let (Some(rv), Some(g)) = (rv, g) {
                    self.removed_globs.insert(rv.exclude[g].glob.clone());
                    self.send(Ev::ExcludeRemoved {
                        root: rv.id,
                        index: g,
                    });
                }
            }
            17 => {
                if let Some(rv) = rv {
                    let glob = "**/.git";
                    let typed = self.typed_text.iter().any(|(f, t)| {
                        matches!(f, FieldId::Exclude(root, _) if *root == rv.id) && t == glob
                    });
                    let count = |m: &Model| {
                        let view = m.w.view();
                        let mut roots = view.databases.iter().flat_map(|d| &d.roots);
                        roots
                            .find(|r| r.id == rv.id)
                            .map_or(0, |r| r.exclude.iter().filter(|g| g.glob == glob).count())
                    };
                    let before = count(self);
                    // recorded first: the write is checked as it is made
                    if typed {
                        self.doubled_globs.insert((rv.id, glob.into()));
                    }
                    self.send(Ev::ExcludePresetAdded {
                        root: rv.id,
                        preset: ExcludePreset::Git,
                    });
                    if typed && count(self) == before {
                        self.doubled_globs.remove(&(rv.id, glob.to_string()));
                    }
                }
            }
            18 => {
                if let Some(rv) = rv {
                    let v = self.rng.chance(50);
                    self.send(Ev::RootGlobalExcludeSet {
                        root: rv.id,
                        value: v,
                    });
                }
            }
            19 | 20 => self.deliver_one(),
            25 | 26 => self.execute_one(),
            27 => {
                // an outside edit lands before the window is told
                if let Some(text) = self.outside_edit() {
                    self.steps.push("  (silent outside edit)".into());
                    self.file = text;
                }
            }
            28 => {
                let theme = if self.rng.chance(50) {
                    Theme::Dark
                } else {
                    Theme::Light
                };
                self.theme = Some(theme);
                self.send(Ev::ThemeChosen(theme));
            }
            30 => {
                // an outside edit leaves the file unreadable
                if self.broken.is_none() && doc_of(&self.file).is_some() {
                    self.broken = Some(self.file.clone());
                    self.file = format!("{}\n[oops this is not toml\n", self.file);
                    self.steps.push("  (outside edit: unreadable)".into());
                    if self.rng.chance(50) {
                        let text = self.file.clone();
                        self.send(Ev::ConfigReloaded { text });
                    }
                }
            }
            31 => self.repair(),
            32 => {
                // sign in to a new Server, or sign out of / remove one
                let signed: Vec<String> = self
                    .servers
                    .iter()
                    .filter(|(_, t)| t.is_some())
                    .map(|(u, _)| u.clone())
                    .collect();
                match self.rng.below(3) {
                    0 if !signed.is_empty() => {
                        let url = signed[self.rng.below(signed.len())].clone();
                        let token_id = self.servers[&url].unwrap_or(1);
                        self.send(Ev::SignOutRequested { url: url.clone() });
                        self.send(Ev::TokenRevoked {
                            url: url.clone(),
                            token_id,
                            result: Ok(()),
                        });
                        self.servers.insert(url, None);
                    }
                    1 if !self.servers.is_empty() => {
                        let urls: Vec<String> = self.servers.keys().cloned().collect();
                        let url = urls[self.rng.below(urls.len())].clone();
                        self.send(Ev::RemoveServerRequested { url: url.clone() });
                        self.send(Ev::RemoveServerConfirmed {
                            delete_synced_indexes: false,
                        });
                        self.send(Ev::TokenRevoked {
                            url: url.clone(),
                            token_id: self.servers[&url].unwrap_or(1),
                            result: Ok(()),
                        });
                        self.servers.remove(&url);
                        self.servers_removed.insert(url);
                    }
                    _ => {
                        self.markers += 1;
                        let url = format!("http://srv{}.test", self.markers);
                        let token_id = i64::from(self.markers);
                        self.send(Ev::SignInSubmitted {
                            url: url.clone(),
                            username: "alice".into(),
                            password: Secret::new("pw"),
                        });
                        self.send(Ev::SignInSucceeded {
                            url: url.clone(),
                            username: "alice".into(),
                            token_id,
                            token: Secret::new("t"),
                        });
                        self.servers.insert(url, Some(token_id));
                    }
                }
            }
            33 => {
                // a Server added by hand
                if let Ok(mut doc) = self.file.parse::<DocumentMut>() {
                    self.markers += 1;
                    let url = format!("http://ext{}.test", self.markers);
                    let mut t = Table::new();
                    t.insert("username", value("bob"));
                    t.insert("token_id", value(1000 + i64::from(self.markers)));
                    t.insert("token_storage", value("file"));
                    if doc.get("servers").is_none() {
                        doc.insert("servers", Item::Table(Table::new()));
                    }
                    if let Some(servers) = doc.get_mut("servers").and_then(Item::as_table_like_mut)
                    {
                        servers.insert(&url, Item::Table(t));
                        let text = doc.to_string();
                        if Config::parse(&text).is_ok() {
                            self.steps.push("  (outside edit: a Server)".into());
                            self.outside_servers.insert(url);
                            self.file = text.clone();
                            if self.rng.chance(50) {
                                self.send(Ev::ConfigReloaded { text });
                            }
                        }
                    }
                }
            }
            34 => {
                // the file gets a global pattern from outside, or has them
                // put in another order
                if let Ok(mut doc) = self.file.parse::<DocumentMut>() {
                    let mut patterns = exclusions_of(&doc);
                    if doc.get("exclude").is_none() {
                        doc.insert("exclude", value(Array::new()));
                    }
                    let what = if patterns.len() > 1 && self.rng.chance(50) {
                        let by = 1 + self.rng.below(patterns.len() - 1);
                        patterns.rotate_left(by);
                        doc.insert("exclude", value(Array::from_iter(&patterns)));
                        "the global patterns reordered"
                    } else {
                        let pattern = self.fresh("**/go");
                        if let Some(a) = doc.get_mut("exclude").and_then(Item::as_array_mut) {
                            a.push(pattern.as_str());
                            self.outside_globals.insert(pattern);
                        }
                        "a global pattern"
                    };
                    let text = doc.to_string();
                    if Config::parse(&text).is_ok() {
                        self.steps.push(format!("  (outside edit: {what})"));
                        self.file = text.clone();
                        if self.rng.chance(50) {
                            self.send(Ev::ConfigReloaded { text });
                        }
                    }
                }
            }
            35 => {
                // the user removes a global pattern
                let patterns = view.global_exclusions.patterns.clone();
                if !patterns.is_empty() {
                    let index = self.rng.below(patterns.len());
                    let gone = patterns[index].clone();
                    self.global_added.remove(&gone);
                    self.outside_globals.remove(&gone);
                    self.globals_removed.insert(gone);
                    self.send(Ev::GlobalExcludeRemoved { index });
                }
            }
            29 => {
                let pattern = self.fresh("**/gx");
                self.global_added.insert(pattern.clone());
                self.send(Ev::GlobalExcludeAdded { pattern });
            }
            21 => {
                // a text equal to one of our own writes cannot be told from
                // its echo while answers are pending or before the file was
                // observed: not tried then
                let in_doubt =
                    !self.answers.is_empty() || !self.queue.is_empty() || self.unobserved;
                let own = |m: &Self, t: &str| m.texts.values().any(|w| w == t);
                if let Some(text) = self.outside_edit().filter(|t| !(in_doubt && own(self, t))) {
                    self.steps.push("  (outside edit)".into());
                    self.file = text.clone();
                    self.send(Ev::ConfigReloaded { text });
                }
            }
            22 => {
                let text = self.file.clone();
                self.send(Ev::ConfigReloaded { text });
            }
            23 => {
                if self.answers.is_empty()
                    && self.queue.is_empty()
                    && self.known == self.file
                    && self.rng.chance(50)
                {
                    let text = self.file.clone();
                    self.send(Ev::ConfigObserved { text });
                } else {
                    self.send(Ev::CloseRequested);
                }
            }
            39 => {
                if let Some(rv) = rv {
                    let text = match self.rng.below(3) {
                        0 => String::new(),
                        _ => self.fresh("**/add"),
                    };
                    self.send(Ev::ExcludeTextEdited { root: rv.id, text });
                }
            }
            40 => {
                let form = (self.rng.below(3) > 0).then(|| ServerDatabaseForm {
                    replaces: false,
                    spec: ServerDatabaseSpec {
                        name: ["", "films"][self.rng.below(2)].into(),
                        transform: None,
                        one_filesystem: true,
                        schedule: None,
                        roots: vec![ServerRootSpec {
                            scan_path: String::new(),
                            published_path: String::new(),
                            exclude: vec![],
                            global_exclude: true,
                        }],
                    },
                });
                self.send(Ev::ServerDatabaseFormEdited {
                    server: SERVER.into(),
                    form,
                });
            }
            41 => {
                let form = (self.rng.below(3) > 0).then(|| AccessRuleForm {
                    id: None,
                    database: "films".into(),
                    path: ["", "/a"][self.rng.below(2)].into(),
                    effect: AccessEffect::Allow,
                    permission: AccessPermission::Metadata,
                });
                self.send(Ev::AccessRuleFormEdited {
                    server: SERVER.into(),
                    form,
                });
            }
            42 => {
                if let Some(call) = self.calls.pop_front() {
                    let result = match (&call, self.rng.below(3)) {
                        (AdminCall::PublicUrl(_), 2) => Err(AdminFailure::PublicUrlScheme),
                        (AdminCall::PublicUrl(_), 1) => Ok(AdminOutcome::PublicUrl {
                            url: Some("https://a.test".into()),
                            locked: false,
                            warning_http: false,
                        }),
                        (_, 0) => Ok(AdminOutcome::Done),
                        _ => Ok(AdminOutcome::Rejected(vec![])),
                    };
                    self.send(Ev::AdminResponded {
                        server: SERVER.into(),
                        call,
                        result,
                    });
                }
            }
            43 => {
                // the schedule's field: typed, committed, its mode, removal
                let text = ["", "03:00", "04:30", "6", "5", "x"][self.rng.below(6)];
                let request = if self.rng.chance(50) {
                    ScheduleRequest::Daily { time: text.into() }
                } else {
                    ScheduleRequest::EveryHours { hours: text.into() }
                };
                match self.rng.below(7) {
                    0 | 1 => self.send(Ev::ScheduleTextEdited { request }),
                    2 => self.send(Ev::ScheduleModeChosen { request }),
                    3 | 4 => self.send(Ev::ScheduleSetRequested { request }),
                    5 => self.send(Ev::ScheduleSetRequested {
                        request: ScheduleRequest::Off,
                    }),
                    _ => self.send(Ev::ScheduleStatusRequested),
                }
            }
            44 => {
                if let Some(query) = self.timer.pop_front() {
                    let ok = self.rng.chance(70);
                    let failure = || ScheduleFailure {
                        problem: "no".into(),
                    };
                    let found = self.rng.chance(50);
                    self.send(if query {
                        Ev::ScheduleStatusReported {
                            result: match (ok, found) {
                                (true, false) => Ok(None),
                                (true, true) => Ok(Some(ScheduleStatus {
                                    schedule: Some(ScheduleSetting::Daily { hour: 3, minute: 0 }),
                                    timer: None,
                                    last_run: None,
                                    next_run: None,
                                    last_result: None,
                                })),
                                (false, _) => Err(failure()),
                            },
                        }
                    } else {
                        Ev::ScheduleChanged {
                            result: if ok { Ok(()) } else { Err(failure()) },
                        }
                    });
                }
            }
            45 => {
                let server = SERVER.to_string();
                let url = ["", "https://a.test", "https://b.test", "x"][self.rng.below(4)];
                let mount = ["", "/mnt/a", "/mnt/b"][self.rng.below(3)];
                let limit = ["", "8", "0"][self.rng.below(3)];
                match self.rng.below(6) {
                    0 => self.send(Ev::AdminPublicUrlEdited {
                        server,
                        url: url.into(),
                    }),
                    1 => self.send(Ev::AdminPublicUrlSet {
                        server,
                        url: url.into(),
                    }),
                    2 => self.send(Ev::AdminPublicUrlRequested { server }),
                    3 => self.send(Ev::ThumbnailMountLimitEdited {
                        mount: mount.into(),
                        limit: limit.into(),
                    }),
                    4 => self.send(Ev::ThumbnailMountLimitSet {
                        mount: mount.into(),
                        limit: limit.into(),
                    }),
                    _ => self.send(Ev::ThumbnailMountLimitRemoved {
                        mount: mount.into(),
                    }),
                }
            }
            46..=60 => self.web_links_step(),
            61 => {
                // the suggested Remap rules editor: typed, saved, cancelled
                let database = ["notes", "films"][self.rng.below(2)].to_string();
                let rules = self.suggestions();
                let server = SERVER.to_string();
                match self.rng.below(6) {
                    0 => self.send(Ev::ServerRemapSuggestionsSet {
                        server,
                        database,
                        rules,
                    }),
                    n => self.send(Ev::ServerRemapSuggestionsEdited {
                        server,
                        database,
                        rules: (n > 1).then_some(rules),
                    }),
                }
            }
            62 => self.list_suggestions(),
            63 => self.user_forms_step(),
            36 => self.send(Ev::FooterPressed),
            37 => self.send(Ev::CloseRequested),
            38 => {
                let answer = match self.rng.below(3) {
                    0 => CloseAnswer::Save,
                    1 => CloseAnswer::Discard,
                    _ => CloseAnswer::KeepEditing,
                };
                self.send(Ev::CloseQuestionAnswered { answer });
            }
            24 => {
                // the user decides a field the file changed too
                let mut conflicted: Vec<(FieldId, Option<RootRowId>)> = Vec::new();
                for d in &view.databases {
                    if d.name_conflict.is_some() {
                        conflicted.push((FieldId::DatabaseName(d.id), None));
                    }
                    if d.transform_custom_id_conflict.is_some() {
                        conflicted.push((FieldId::TransformId(d.id), None));
                    }
                    for r in &d.roots {
                        if r.scan_path_conflict.is_some() {
                            conflicted.push((FieldId::ScanPath(r.id), Some(r.id)));
                        }
                        if r.published_path_conflict.is_some() {
                            conflicted.push((FieldId::PublishedPath(r.id), None));
                        }
                        for (k, g) in r.exclude.iter().enumerate() {
                            if g.conflict.is_some() {
                                conflicted.push((FieldId::Exclude(r.id, k), None));
                            }
                        }
                    }
                }
                if conflicted.is_empty() {
                    return;
                }
                let (field, root) = conflicted.swap_remove(self.rng.below(conflicted.len()));
                if self.rng.chance(50) {
                    self.send(Ev::FieldMineKept { field });
                } else {
                    // a Root the file dropped goes with its globs
                    if let Some(id) = root
                        && view
                            .databases
                            .iter()
                            .flat_map(|d| &d.roots)
                            .any(|r| r.id == id && r.scan_path_conflict.as_deref() == Some(""))
                    {
                        self.root_budget += 1;
                        for r in view
                            .databases
                            .iter()
                            .flat_map(|d| &d.roots)
                            .filter(|r| r.id == id)
                        {
                            self.removed_globs
                                .extend(r.exclude.iter().map(|g| g.glob.clone()));
                        }
                    }
                    self.send(Ev::FieldFileValueUsed { field });
                }
            }
            _ => unreachable!(),
        }
    }

    /// The Database just added gets the name another row was renamed from,
    /// and that row's Roots and options: in the file it may look like that
    /// row's Database did.
    fn take_a_name_given_up(&mut self) {
        let view = self.w.view();
        let Some(new) = view.databases.last().map(|d| d.id) else {
            return;
        };
        let held = |name: &String| view.databases.iter().any(|d| d.name == *name);
        let Some((twin, name)) = view.databases.iter().find_map(|d| {
            let (names, _) = self.rows.get(&d.id)?;
            let name = names.iter().find(|n| !held(n))?;
            Some((d.clone(), name.clone()))
        }) else {
            return;
        };
        let field = FieldId::DatabaseName(new);
        self.send(Ev::FieldEdited {
            field: field.clone(),
            value: name,
        });
        self.send(Ev::FieldCommitted { field });
        self.send(Ev::OneFilesystemSet {
            database: new,
            value: twin.one_filesystem,
        });
        self.send(Ev::TransformChosen {
            database: new,
            choice: twin.transform,
        });
        for root in twin.roots {
            self.send(Ev::FolderPicked {
                target: PickTarget::NewRoot(new),
                path: root.scan_path,
            });
        }
    }

    /// The unreadable file is mended by hand (the markers keep it from being
    /// a text the window has written).
    fn repair(&mut self) {
        let Some(good) = self.broken.take() else {
            return;
        };
        self.markers += 1;
        self.file = format!("outside_{} = {}\n{good}", self.markers, self.markers);
        self.steps.push("  (outside edit: mended)".into());
        if self.rng.chance(60) {
            let text = self.file.clone();
            self.send(Ev::ConfigReloaded { text });
        }
    }

    /// No row of that name has anything typed, refused or in conflict, and no
    /// write error stands.
    fn untouched(&self, name: &str) -> bool {
        let view = self.w.view();
        view.config_write_error.is_none()
            && self.typed_text.is_empty()
            && view.databases.iter().filter(|d| d.name == name).all(|d| {
                d.error.is_none()
                    && d.name_conflict.is_none()
                    && d.transform_error.is_none()
                    && d.roots.iter().all(|r| {
                        r.scan_path_error.is_none()
                            && r.published_path_error.is_none()
                            && r.published_path_conflict.is_none()
                            && r.exclude.iter().all(|g| g.error.is_none())
                    })
            })
    }

    /// What the User does to a Database may replace what was set by hand.
    fn forget_hand_values(&mut self, ev: &Ev) {
        let view = self.w.view();
        let of_root = |root: RootRowId| {
            view.databases
                .iter()
                .find(|d| d.roots.iter().any(|r| r.id == root))
                .map(|d| d.id)
        };
        let row = match ev {
            Ev::OneFilesystemSet { database, .. }
            | Ev::TransformChosen { database, .. }
            | Ev::AddRoot { database }
            | Ev::AddRootByPickingRequested { database } => Some(*database),
            Ev::FolderPicked {
                target: PickTarget::NewRoot(database),
                ..
            } => Some(*database),
            Ev::RemoveDatabaseConfirmed { .. } => self.removal_asked,
            Ev::RemoveRoot { root } => of_root(*root),
            Ev::FieldEdited { field, .. }
            | Ev::FieldCommitted { field }
            | Ev::FieldMineKept { field }
            | Ev::FieldFileValueUsed { field } => match field {
                FieldId::DatabaseName(database) => Some(*database),
                FieldId::ScanPath(root) | FieldId::PublishedPath(root) => of_root(*root),
                _ => None,
            },
            _ => None,
        };
        let mut names = row
            .and_then(|row| self.rows.get(&row))
            .map(|(names, _)| names.clone())
            .unwrap_or_default();
        // a name given to another row is that row's from then on
        if let Ev::FieldEdited {
            field: FieldId::DatabaseName(_),
            value,
        } = ev
        {
            names.insert(value.clone());
        }
        self.hand_values.retain(|(n, _), _| !names.contains(n));
    }

    /// A write that replaces the file has what was set by hand.
    fn check_hand_values(&self, text: &str) {
        let Ok(doc) = text.parse::<DocumentMut>() else {
            return;
        };
        for ((name, scan), want) in &self.hand_values {
            let Some(db) = doc
                .get("databases")
                .and_then(|d| d.get(name))
                .and_then(Item::as_table_like)
            else {
                continue;
            };
            let have = match scan {
                None => Some(
                    db.get("one_filesystem")
                        .and_then(Item::as_bool)
                        .unwrap_or(true)
                        .to_string(),
                ),
                Some(scan) => {
                    let Some(root) =
                        db.get("roots")
                            .and_then(Item::as_array_of_tables)
                            .and_then(|a| {
                                a.iter().find(|r| {
                                    r.get("scan_path").and_then(Item::as_str) == Some(scan)
                                })
                            })
                    else {
                        continue;
                    };
                    root.get("published_path")
                        .and_then(Item::as_str)
                        .map(String::from)
                }
            };
            assert_eq!(have, *want, "what was set by hand in {name} is overwritten");
        }
    }

    /// Changes the file by hand: one edit that leaves it loadable.
    fn outside_edit(&mut self) -> Option<String> {
        let mut doc: DocumentMut = self.file.parse().ok()?;
        let names: Vec<String> = doc
            .get("databases")?
            .as_table_like()?
            .iter()
            .map(|(k, _)| k.to_string())
            .collect();
        let name = names.get(self.rng.below(names.len()))?.clone();
        let op = self.rng.below(11);
        // nothing of ours is on its way, and nothing of the User's is waiting
        let quiet = self.queue.is_empty() && self.answers.is_empty() && self.untouched(&name);
        let fresh = self.fresh("**/o");
        let scan = common::root(&self.fresh("/o"));
        let dbs = doc.get_mut("databases")?.as_table_like_mut()?;
        if matches!(op, 0..=3 | 6 | 7 | 10) {
            self.unseen_hand_edits.insert(name.clone());
            for (row, edited) in &mut self.confirmed {
                if !self.removal_landed.contains(row) {
                    edited.insert(name.clone());
                }
            }
            self.hand_values.retain(|(n, _), _| *n != name);
        }
        match op {
            8 | 9 => {
                self.markers += 1;
                let mut text = format!("outside_{} = {}\n", self.markers, self.markers);
                text += &doc.to_string();
                return Config::parse(&text).ok().map(|_| text);
            }
            4 => {
                let mut text = doc.to_string();
                text += &format!("\n# touched {fresh}\n");
                return Some(text);
            }
            5 => {
                let mut roots = ArrayOfTables::new();
                let mut t = Table::new();
                t.insert("scan_path", value(scan));
                roots.push(t);
                let mut db = Table::new();
                db.insert("roots", Item::ArrayOfTables(roots));
                dbs.insert(&self.fresh("ext"), Item::Table(db));
            }
            6 => {
                if names.len() < 2 {
                    return None;
                }
                dbs.remove(&name);
                // the file's own removal is not one of ours to finish
                self.deletions.remove(&name);
                self.removed_by_hand.insert(name.clone());
                self.removed_databases.insert(name);
            }
            10 => {
                // a Published path one of our writes had before, set again
                let roots = dbs
                    .get_mut(&name)?
                    .as_table_like_mut()?
                    .get_mut("roots")?
                    .as_array_of_tables_mut()?;
                let i = self.rng.below(roots.len());
                let r = roots.get_mut(i)?;
                let scan = r.get("scan_path")?.as_str()?.to_string();
                let now = r.get("published_path").and_then(Item::as_str);
                let was: BTreeSet<String> = self
                    .texts
                    .values()
                    .filter_map(|t| doc_of(t))
                    .flat_map(|d| d.into_values().flat_map(|(_, roots)| roots))
                    .filter(|root| root.0 == scan && !root.1.is_empty() && Some(&*root.1) != now)
                    .map(|root| root.1)
                    .collect();
                let back = was.iter().nth(self.rng.below(was.len().max(1)))?.clone();
                r.insert("published_path", value(back.clone()));
                if quiet {
                    self.hand_values
                        .insert((name.clone(), Some(scan)), Some(back));
                }
            }
            _ => {
                let db = dbs.get_mut(&name)?.as_table_like_mut()?;
                if op == 3 {
                    let cur = db
                        .get("one_filesystem")
                        .and_then(Item::as_bool)
                        .unwrap_or(true);
                    db.insert("one_filesystem", value(!cur));
                    if quiet {
                        self.hand_values
                            .insert((name.clone(), None), Some((!cur).to_string()));
                    }
                } else {
                    let roots = db.get_mut("roots")?.as_array_of_tables_mut()?;
                    let i = self.rng.below(roots.len());
                    match op {
                        0 => {
                            let r = roots.get_mut(i)?;
                            let arr = r
                                .entry("exclude")
                                .or_insert(value(Array::new()))
                                .as_array_mut()?;
                            arr.push(fresh);
                        }
                        1 => {
                            let r = roots.get_mut(i)?;
                            let arr = r.get_mut("exclude")?.as_array_mut()?;
                            if arr.is_empty() {
                                return None;
                            }
                            let k = self.rng.below(arr.len());
                            let g = arr.remove(k);
                            self.removed_globs
                                .insert(g.as_str().unwrap_or_default().to_string());
                        }
                        2 => {
                            let mut t = Table::new();
                            t.insert("scan_path", value(scan));
                            roots.push(t);
                        }
                        _ => {
                            if roots.len() < 2 {
                                return None;
                            }
                            roots.remove(i);
                            self.root_budget += 1;
                            // its globs go with it
                            self.removed_globs.extend(
                                doc_of(&self.file).map(|d| globs_of(&d)).unwrap_or_default(),
                            );
                        }
                    }
                }
            }
        }
        let text = doc.to_string();
        Config::parse(&text).ok().map(|_| text)
    }

    /// The host runs the oldest queued write: it refuses when the file is not
    /// the text it was based on, and replaces the file otherwise.
    fn execute_one(&mut self) {
        let Some((id, base, text, ok)) = self.queue.pop_front() else {
            return;
        };
        if !ok {
            self.steps.push(format!("  (host: write #{id} fails)"));
            self.answers.push_back((id, Answer::Failed));
        } else if base != self.file {
            self.steps.push(format!("  (host: write #{id} refused)"));
            self.answers
                .push_back((id, Answer::Refused(self.file.clone())));
        } else {
            self.steps.push(format!("  (host: write #{id} done)"));
            self.check_write(&text);
            self.check_hand_values(&text);
            self.file = text;
            let databases = doc_of(&self.file).unwrap_or_default();
            for row in self.confirmed.keys() {
                if let Some((names, _)) = self.rows.get(row)
                    && names.iter().all(|n| !databases.contains_key(n))
                {
                    self.removal_landed.insert(*row);
                }
            }
            self.answers.push_back((id, Answer::Written));
        }
    }

    /// The oldest answer reaches the window.
    fn deliver_one(&mut self) {
        match self.answers.pop_front() {
            Some((id, Answer::Written)) => self.send(Ev::ConfigWritten { id }),
            Some((id, Answer::Failed)) => self.send(Ev::ConfigWriteFailed { id }),
            Some((id, Answer::Refused(current))) => {
                self.send(Ev::ConfigWriteRefused { id, current })
            }
            None => {}
        }
    }

    /// Everything the host and the window still owe each other.
    fn drain(&mut self) {
        for _ in 0..200 {
            if self.queue.is_empty() && self.answers.is_empty() {
                return;
            }
            if self.queue.is_empty() || self.rng.chance(50) && !self.answers.is_empty() {
                self.deliver_one();
            } else {
                self.execute_one();
            }
        }
        panic!("the window keeps writing: {} queued", self.queue.len());
    }

    /// The end of a run: every answer comes, failed writes are retried, and
    /// then the view and the deletions are as they must be.
    fn settle(&mut self) {
        self.repair();
        for _ in 0..4 {
            self.drain();
            if self.w.view().config_write_error.is_none() {
                break;
            }
            // the retry of a failed write: a commit; this time it works
            self.rng = Rng(1);
            let view = self.w.view();
            if let Some(field) = view.databases.first().map(|d| FieldId::DatabaseName(d.id)) {
                self.send(Ev::FieldCommitted { field });
            }
        }
        // leave every field typed in
        self.follow_typed_globs();
        for field in std::mem::take(&mut self.typing) {
            self.send(Ev::FieldCommitted { field });
        }
        while !self.stores.is_empty() {
            self.answer_store(Ok(()));
        }
        self.drain();
        if self.known != self.file {
            // the poller catches up
            let text = self.file.clone();
            self.send(Ev::ConfigReloaded { text });
            self.drain();
        }
        self.check_view();
        if let Some(doc) = doc_of(&self.file) {
            self.deletions.retain(|n| !doc.contains_key(n));
        }
        // a Database the file brought back is visibly there again
        let shown: Vec<String> = self
            .w
            .view()
            .databases
            .iter()
            .map(|d| d.name.clone())
            .collect();
        self.deletions.retain(|n| !shown.contains(n));
        if self.w.view().config_write_error.is_none() && self.answers.is_empty() {
            // what was chosen outside the Databases is in the file
            let doc: DocumentMut = self.file.parse().unwrap();
            if let Some(theme) = self.theme {
                let want = if theme == Theme::Dark {
                    "dark"
                } else {
                    "light"
                };
                assert_eq!(
                    doc.get("appearance")
                        .and_then(|a| a.get("theme"))
                        .and_then(Item::as_str),
                    Some(want),
                    "the chosen theme is not in the file"
                );
            }
            let have: Vec<&str> = doc
                .get("exclude")
                .and_then(Item::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            for g in &self.global_added {
                assert!(
                    have.contains(&g.as_str()),
                    "the global pattern {g} is not in the file"
                );
            }
            for g in &self.outside_globals {
                assert!(
                    have.contains(&g.as_str()),
                    "the global pattern {g} the file got from outside is not in it"
                );
            }
            for g in &self.globals_removed {
                assert!(
                    !have.contains(&g.as_str()),
                    "the global pattern {g} the user removed is in the file"
                );
            }
            let databases = doc_of(&self.file).unwrap_or_default();
            for (row, edited_by_hand) in &self.confirmed {
                let Some((names, scans)) = self.rows.get(row) else {
                    continue;
                };
                // changed by hand under any of its names: it may be back
                if !names.is_disjoint(edited_by_hand) {
                    continue;
                }
                // another row that took the name may be what the file has
                let taken = |name: &String| {
                    self.rows
                        .iter()
                        .any(|(r, (n, _))| !self.confirmed.contains_key(r) && n.contains(name))
                };
                for name in names.iter().filter(|n| !taken(n)) {
                    assert!(
                        !databases.get(name).is_some_and(|(_, roots)| {
                            !roots.is_empty() && roots.iter().all(|r| scans.contains(&r.0))
                        }),
                        "the removal of {name} is neither written nor shown as undone"
                    );
                }
            }
            let servers = doc.get("servers").and_then(Item::as_table_like);
            let entry = |url: &str| servers.and_then(|s| s.get(url));
            for (url, token) in &self.servers {
                let have = entry(url)
                    .and_then(|e| e.get("token_id"))
                    .and_then(Item::as_integer);
                assert_eq!(have, *token, "the sign-in state of {url} in the file");
            }
            for url in &self.servers_removed {
                assert!(
                    entry(url).is_none() || self.servers.contains_key(url),
                    "the removed Server {url} is in the file"
                );
            }
            for url in &self.outside_servers {
                assert!(
                    entry(url).is_some(),
                    "the Server {url} added by hand is gone"
                );
            }
            if self.inline_appearance {
                assert_eq!(
                    doc.get("appearance")
                        .and_then(|a| a.get("extra_key"))
                        .and_then(Item::as_integer),
                    Some(5),
                    "a key by hand in [appearance] is gone"
                );
            }
            assert!(
                self.deletions.is_empty(),
                "the removal of {:?} was written but the Index was never deleted",
                self.deletions
            );
        }
    }
}

fn run(seed: u64) {
    let mut m = Model::new(seed);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for _ in 0..STEPS {
            m.step();
            m.check_view();
            let _ = m.w.view();
        }
        m.settle();
    }));
    if let Err(e) = result {
        let what = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        let tail: Vec<&String> = m
            .steps
            .iter()
            .rev()
            .take(
                std::env::var("MODEL_TAIL")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(25),
            )
            .collect::<Vec<_>>();
        let tail: Vec<&String> = tail.into_iter().rev().collect();
        panic!(
            "seed {seed}: {what}\nlast steps:\n{}\nlast write:\n{}\nfile now:\n{}",
            tail.iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            m.last_write,
            m.file
        );
    }
}

#[test]
fn random_edits_never_lose_or_corrupt_what_the_user_or_the_file_has() {
    if let Ok(seed) = std::env::var("MODEL_SEED") {
        return run(seed.parse().unwrap());
    }
    let mut failures = Vec::new();
    let count = std::env::var("MODEL_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(SEEDS);
    // `MODEL_OFFSET=<n>` runs seeds n+1 to n+count
    let offset: u64 = std::env::var("MODEL_OFFSET")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    for seed in offset + 1..=offset + count {
        let r = std::panic::catch_unwind(|| run(seed));
        if let Err(e) = r {
            let what = e.downcast_ref::<String>().cloned().unwrap_or_default();
            failures.push((seed, what));
        }
    }
    if let Some((_, what)) = failures.first() {
        let seeds: Vec<u64> = failures.iter().map(|f| f.0).collect();
        panic!("{} seeds failed: {seeds:?}\nfirst:\n{what}", failures.len());
    }
}
