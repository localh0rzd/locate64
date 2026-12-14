//! A seeded random model of the Databases section: edits, commits, adds and
//! removals of Databases, Roots and globs (valid, invalid, duplicated, sharing
//! a Scan path), writes answered late or failing, outside reloads and closing,
//! with the invariants that must hold after every step.
//!
//! A failure names the seed and prints the steps; `MODEL_SEED=<n>` reruns one, `MODEL_SEEDS=<n>` runs seeds 1 to n.

use crate::common;
use locate64_core::settings_window::{
    ExcludePreset, FieldId, PickTarget, Platform, RootRowId, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};
use locate64_core::{Config, TransformPreset};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, value};

/// How many seeds run by default (a few seconds); `MODEL_SEEDS=<n>` runs more.
const SEEDS: u64 = 40;
const STEPS: usize = 70;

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

fn globs_of(doc: &Doc) -> Vec<String> {
    doc.values()
        .flat_map(|(_, roots)| roots.iter().flat_map(|r| r.2.clone()))
        .collect()
}

fn has_duplicate_globs(doc: &Doc) -> bool {
    doc.values().any(|(_, roots)| {
        roots
            .iter()
            .any(|r| r.2.iter().collect::<BTreeSet<_>>().len() != r.2.len())
    })
}

struct Model {
    w: SettingsWindow,
    rng: Rng,
    /// What the config file holds.
    file: String,
    /// Every write by its id, and the file as the last answered one left it.
    texts: BTreeMap<u64, String>,
    acked: Option<String>,
    /// Writes whose answer has not come: id and whether it will succeed.
    answers: VecDeque<(u64, bool)>,
    steps: Vec<String>,
    last_write: String,
    fresh: u32,
    /// Fields typed in and not committed since.
    typing: Vec<FieldId>,
    /// Globs the user removed or replaced (or whose Root or Database went).
    removed_globs: BTreeSet<String>,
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
}

impl Model {
    fn new(seed: u64) -> Model {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut fresh = 0;
        let mut text = String::from("future_key = 1\n");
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
        let w = SettingsWindow::new(&text, Platform::default()).unwrap();
        Model {
            w,
            rng,
            file: text,
            texts: BTreeMap::new(),
            acked: None,
            answers: VecDeque::new(),
            steps: Vec::new(),
            last_write: String::new(),
            fresh,
            typing: Vec::new(),
            removed_globs: BTreeSet::new(),
            removed_databases: BTreeSet::new(),
            root_budget: 0,
            typed_text: BTreeMap::new(),
            reloading: false,
            unobserved: false,
            deletions: BTreeSet::new(),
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
        if let Ev::ConfigWritten { id } = &ev {
            self.acked = self.texts.get(id).cloned();
        }
        self.reloading = matches!(ev, Ev::ConfigReloaded { .. });
        match &ev {
            Ev::FieldEdited { field, value } => {
                self.typed_text.insert(field.clone(), value.clone());
            }
            Ev::FieldCommitted { field }
            | Ev::FieldMineKept { field }
            | Ev::FieldFileValueUsed { field } => {
                self.typed_text.remove(field);
            }
            // the window takes what is typed (a field in conflict stays as it is)
            Ev::CloseRequested => self.typed_text.clear(),
            Ev::ConfigObserved { .. } => self.unobserved = false,
            _ => {}
        }
        self.w.send(ev);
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
    }

    /// Takes the window's commands the way a host does.
    fn after_event(&mut self) {
        for c in self.w.drain_commands() {
            match c {
                Cmd::WriteConfig { id, text } => {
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
                    self.check_write(&text);
                    if ok {
                        self.file = text;
                    }
                    self.answers.push_back((id, ok));
                }
                Cmd::DeleteIndex { database } => {
                    self.steps.push(format!("  -> delete index {database}"));
                    // the latest write is what the window believes the file holds
                    let doc = doc_of(&self.last_write).unwrap_or_default();
                    assert!(
                        !doc.contains_key(&database),
                        "the Index of {database} is deleted while the file still has it"
                    );
                    self.deletions.remove(&database);
                }
                _ => {}
            }
        }
    }

    /// Invariants b and c of a write.
    fn check_write(&mut self, text: &str) {
        let before = doc_of(&self.file);
        let Some(before) = before else {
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
            let was = strings(&before);
            for t in self.typed_text.values() {
                assert!(
                    !strings(&new).contains(t) || was.contains(t),
                    "a reload wrote the text {t:?}, which is only typed"
                );
            }
        }
        if !has_duplicate_globs(&before) {
            assert!(!has_duplicate_globs(&new), "a glob was written twice");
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
        if !self.answers.is_empty() || view.config_write_error.is_some() || !self.typing.is_empty()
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

    fn step(&mut self) {
        let view = self.w.view();
        let nd = view.databases.len();
        let pick = self.rng.below(25);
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
            9 => self.send(Ev::AddDatabase),
            10 => {
                if let Some(dv) = dv {
                    self.send(Ev::RemoveDatabaseRequested { database: dv.id });
                    match self.rng.below(3) {
                        0 => self.send(Ev::RemoveDatabaseCancelled),
                        n => {
                            let delete_index = n == 2;
                            let known =
                                doc_of(&self.file).is_some_and(|d| d.contains_key(&dv.name));
                            self.removed_databases.insert(dv.name.clone());
                            for r in &dv.roots {
                                self.removed_globs
                                    .extend(r.exclude.iter().map(|g| g.glob.clone()));
                            }
                            let name_is_the_files =
                                !self.typing.contains(&FieldId::DatabaseName(dv.id))
                                    && dv.error.is_none()
                                    && dv.name_conflict.is_none();
                            if delete_index && known && name_is_the_files {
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
                    self.send(Ev::ExcludePresetAdded {
                        root: rv.id,
                        preset: ExcludePreset::Git,
                    });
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
            19 | 20 => {
                if let Some((id, ok)) = self.answers.pop_front() {
                    if ok {
                        self.send(Ev::ConfigWritten { id });
                    } else {
                        self.send(Ev::ConfigWriteFailed { id });
                    }
                }
            }
            21 => {
                // a text equal to one of our own writes cannot be told from
                // its echo while answers are pending or before the file was
                // observed: not tried then
                let in_doubt = !self.answers.is_empty() || self.unobserved;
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
                if self.answers.is_empty() && self.rng.chance(50) {
                    let text = self.file.clone();
                    self.send(Ev::ConfigObserved { text });
                } else {
                    self.send(Ev::CloseRequested);
                }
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
        let op = self.rng.below(8);
        let fresh = self.fresh("**/o");
        let scan = common::root(&self.fresh("/o"));
        let dbs = doc.get_mut("databases")?.as_table_like_mut()?;
        match op {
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
                self.removed_databases.insert(name);
            }
            _ => {
                let db = dbs.get_mut(&name)?.as_table_like_mut()?;
                if op == 3 {
                    let cur = db
                        .get("one_filesystem")
                        .and_then(Item::as_bool)
                        .unwrap_or(true);
                    db.insert("one_filesystem", value(!cur));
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

    /// The end of a run: every answer comes, failed writes are retried, and
    /// then the view and the deletions are as they must be.
    fn settle(&mut self) {
        for _ in 0..4 {
            while let Some((id, ok)) = self.answers.pop_front() {
                if ok {
                    self.send(Ev::ConfigWritten { id });
                } else {
                    self.send(Ev::ConfigWriteFailed { id });
                }
            }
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
        for field in std::mem::take(&mut self.typing) {
            self.send(Ev::FieldCommitted { field });
        }
        while let Some((id, ok)) = self.answers.pop_front() {
            if ok {
                self.send(Ev::ConfigWritten { id });
            } else {
                self.send(Ev::ConfigWriteFailed { id });
            }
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
    for seed in 1..=count {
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
