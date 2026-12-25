//! A seeded random model of the Web links: a user who types, commits, adds,
//! removes, closes and finishes the folder wizard with a link; a Server that answers late, out of order, refuses, or
//! loses an answer; and someone else who changes its lists. The window is the
//! desktop's: once it closed, nothing is answered any more.
//!
//! Every URL is one link's own, so two rows showing one are a doubled row. The
//! invariants: no list is sent with a prefix twice, what the user committed
//! reaches the Server or its row says why not (unless someone else took its
//! place), a link nobody touched stays, and
//! the row being typed in keeps its id and its text.
//!
//! `MODEL_SEED=<n>`, `MODEL_SEEDS=<n>` and `MODEL_OFFSET=<k>` as in
//! `settings_window_model`.

use locate64_core::settings_window::{
    AdminAction, AdminCall, AdminOutcome, CloseAnswer, FolderEntry, FolderListing, Platform,
    ServerConfigPart, ServerDatabaseAction as DbAction, SettingsCategory, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, WebLinkField, WebLinkFieldError,
    WebLinkProblem, WebLinkRowView, WebLinkScope as Scope, WebLinkText, WebLinksFailure,
};
use std::collections::{BTreeMap, BTreeSet};

const SERVER: &str = "http://srv.test";
const SEEDS: u64 = 300;
const STEPS: usize = 80;
const SCOPES: [Scope; 2] = [Scope::Admin, Scope::Own];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

/// A request the window made: run by the Server, then answered.
enum Job {
    /// The lists as the Server had them when it ran.
    Load(Option<[Vec<WebLinkText>; 2]>),
    Store {
        scope: usize,
        links: Vec<WebLinkText>,
        result: Option<Result<(), WebLinksFailure>>,
    },
    /// The Server saying that its lists changed.
    Changed,
}

/// A row, by its list and id.
type Key = (usize, u64);

struct Model {
    w: SettingsWindow,
    rng: Rng,
    server: [Vec<WebLinkText>; 2],
    jobs: Vec<Job>,
    fresh: u32,
    /// What the user committed and nothing has overtaken.
    expected: BTreeMap<Key, WebLinkText>,
    /// URLs of links on the Server nobody touched.
    kept: BTreeSet<String>,
    /// Every URL a row has shown.
    history: BTreeMap<Key, BTreeSet<String>>,
    /// Every prefix a row has shown.
    prefixes: BTreeMap<Key, BTreeSet<String>>,
    /// The row typed in and not committed, and its text.
    focus: Option<(Key, WebLinkText)>,
    /// The rows when the window closed.
    closed: Option<[Vec<WebLinkRowView>; 2]>,
    steps: Vec<String>,
    /// The Database the wizard asked the Server to write.
    database: Option<DbAction>,
}

fn prefix(p: &str) -> String {
    p.trim_end_matches('/').to_string()
}

impl Model {
    fn new(seed: u64) -> Model {
        let doc = format!("[servers.\"{SERVER}\"]\nusername = \"ann\"\ntoken_id = 1\n");
        let platform = Platform {
            admin_servers: vec![SERVER.into()],
            ..Platform::default()
        };
        let link = |p: &str, n: u32| WebLinkText::new(p, format!("https://s.test/{n}"));
        let server = [vec![link("/a", 1), link("/b", 2)], vec![link("/a", 3)]];
        let kept = server.iter().flatten().map(|l| l.url.clone()).collect();
        let mut model = Model {
            w: SettingsWindow::new(&doc, platform).unwrap(),
            rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            server,
            jobs: Vec::new(),
            fresh: 3,
            expected: BTreeMap::new(),
            kept,
            history: BTreeMap::new(),
            prefixes: BTreeMap::new(),
            focus: None,
            closed: None,
            steps: Vec::new(),
            database: None,
        };
        model.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
        model.settle();
        model
    }

    fn rows(&self) -> [Vec<WebLinkRowView>; 2] {
        let view = self.w.view().web_links.unwrap();
        let server = &view.servers[0];
        [server.admin.rows.clone(), server.own.rows.clone()]
    }

    fn url(&mut self, scheme: &str) -> String {
        self.fresh += 1;
        format!("{scheme}://u.test/{}", self.fresh)
    }

    fn a_prefix(&mut self) -> &'static str {
        ["/a", "/b", "/c", "/d"][self.rng.below(4)]
    }

    fn send(&mut self, ev: Ev) {
        if self.closed.is_some() {
            return;
        }
        self.steps.push(format!("{ev:?}"));
        let before = self.w.view().web_links.map(|_| self.rows());
        self.w.send(ev);
        for command in self.w.drain_commands() {
            match command {
                Cmd::AdminRequest {
                    action: AdminAction::Databases(a),
                    ..
                } if matches!(a, DbAction::Create(_) | DbAction::Replace(_)) => {
                    self.database = Some(a)
                }
                Cmd::LoadWebLinks { .. } => self.jobs.push(Job::Load(None)),
                Cmd::StoreAdminWebLinks { links, .. } => self.store(0, links),
                Cmd::StoreOwnWebLinks { links, .. } => self.store(1, links),
                Cmd::CloseWindow => {
                    self.steps.push("  -> close".into());
                    self.closed = before.clone();
                }
                _ => {}
            }
        }
        self.look();
    }

    fn store(&mut self, scope: usize, links: Vec<WebLinkText>) {
        self.steps.push(format!("  -> store {scope} {links:?}"));
        let mut seen = BTreeSet::new();
        assert!(
            links.iter().all(|l| seen.insert(prefix(&l.prefix))),
            "a prefix is sent twice"
        );
        assert!(
            !self
                .jobs
                .iter()
                .any(|j| matches!(j, Job::Store { scope: s, .. } if *s == scope)),
            "two stores of one list at once"
        );
        self.jobs.push(Job::Store {
            scope,
            links,
            result: None,
        });
    }

    /// What holds of the rows after every event.
    fn look(&mut self) {
        if self.closed.is_some() || self.w.view().web_links.is_none() {
            return;
        }
        let rows = self.rows();
        for (s, list) in rows.iter().enumerate() {
            let mut urls = BTreeSet::new();
            for row in list {
                assert!(
                    row.url.is_empty() || urls.insert(row.url.clone()),
                    "a row is doubled: {list:?}"
                );
                let seen = self.history.entry((s, row.id)).or_default();
                seen.insert(row.url.clone());
                let seen = self.prefixes.entry((s, row.id)).or_default();
                seen.insert(prefix(&row.prefix));
            }
        }
        if let Some(((s, id), text)) = &self.focus {
            let row = rows[*s].iter().find(|r| r.id == *id);
            assert!(
                row.is_some_and(|r| r.prefix == text.prefix && r.url == text.url),
                "the row typed in became {row:?}, not {text:?}"
            );
        }
    }

    /// The user changes the row: what it held is theirs to change.
    fn touch(&mut self, key: Key) {
        for url in self.history.get(&key).into_iter().flatten() {
            self.kept.remove(url);
        }
        // and, under text typed over it, the Server's link at its prefix
        for shown in self.prefixes.get(&key).into_iter().flatten() {
            for link in &self.server[key.0] {
                if prefix(&link.prefix) == *shown {
                    self.kept.remove(&link.url);
                }
            }
        }
        self.expected.remove(&key);
        if self.focus.as_ref().is_some_and(|(k, _)| *k == key) {
            self.focus = None;
        }
    }

    fn a_row(&mut self) -> Option<(usize, WebLinkRowView)> {
        let scope = self.rng.below(2);
        let list = &self.rows()[scope];
        let row = list.get(self.rng.below(list.len()))?.clone();
        Some((scope, row))
    }

    /// The text a user leaves in a row: a new link, the same one at another
    /// prefix, or what is there.
    fn a_text(&mut self, row: &WebLinkRowView) -> WebLinkText {
        match self.rng.below(10) {
            0..=2 => {
                let url = self.url("https");
                WebLinkText::new(self.a_prefix(), url)
            }
            3..=6 => WebLinkText::new(self.a_prefix(), row.url.clone()),
            7 => {
                let url = self.url("ftp");
                WebLinkText::new(self.a_prefix(), url)
            }
            _ => WebLinkText::new(row.prefix.clone(), row.url.clone()),
        }
    }

    fn type_in_a_row(&mut self) {
        let Some((s, row)) = self.a_row() else { return };
        // a URL of its own: never the text the row already holds
        let scheme = if self.rng.chance(20) { "ftp" } else { "https" };
        let url = self.url(scheme);
        let text = WebLinkText::new(self.a_prefix(), url);
        let key = (s, row.id);
        self.touch(key);
        self.send(Ev::WebLinkTyped {
            server: SERVER.into(),
            scope: SCOPES[s],
            id: row.id,
            prefix: text.prefix.clone(),
            url: text.url.clone(),
        });
        self.focus = Some((key, text));
        self.look();
    }

    fn commit(&mut self, s: usize, id: u64, text: WebLinkText, changes: bool) {
        let key = (s, id);
        if changes {
            self.touch(key);
        }
        if self.focus.as_ref().is_some_and(|(k, _)| *k == key) {
            self.focus = None;
        }
        if changes && text.url.starts_with("https") {
            self.expected.insert(key, text.clone());
        }
        self.send(Ev::WebLinkEdited {
            server: SERVER.into(),
            scope: SCOPES[s],
            id,
            prefix: text.prefix,
            url: text.url,
        });
    }

    fn commit_a_row(&mut self) {
        let Some((s, row)) = self.a_row() else { return };
        let text = self.a_text(&row);
        // the text typed in it is committed even when it is left as it is
        let typed = self.focus.as_ref().is_some_and(|(k, _)| *k == (s, row.id));
        // as is text the Server does not have: the row was typed over before
        let changes = typed
            || text.prefix != row.prefix
            || text.url != row.url
            || !self.server[s].contains(&text);
        self.commit(s, row.id, text, changes);
    }

    fn add(&mut self) {
        let s = self.rng.below(2);
        let url = self.url("https");
        let text = WebLinkText::new(self.a_prefix(), url);
        self.send(Ev::WebLinkAdded {
            server: SERVER.into(),
            scope: SCOPES[s],
            prefix: text.prefix.clone(),
            url: text.url.clone(),
        });
        if self.closed.is_none()
            && let Some(row) = self.rows()[s].iter().find(|r| r.url == text.url)
        {
            self.expected.insert((s, row.id), text);
        }
    }

    fn remove(&mut self) {
        let Some((s, row)) = self.a_row() else { return };
        let (server, scope) = (SERVER.to_string(), SCOPES[s]);
        self.send(Ev::WebLinkRemoved {
            server: server.clone(),
            scope,
            id: row.id,
        });
        if self.rng.chance(80) {
            self.touch((s, row.id));
            self.send(Ev::WebLinkRemoveConfirmed { server, scope });
        } else {
            self.send(Ev::WebLinkRemoveCancelled { server, scope });
        }
    }

    /// The folder wizard, finished with a Web link for its folder: the link
    /// takes the place of the Admin's one for that prefix. A list that is busy
    /// makes the wizard wait, and it is closed instead.
    fn wizard(&mut self) {
        let folder = self.a_prefix();
        let url = self.url("https");
        let server = || SERVER.to_string();
        let listing = |path: &str, names: &[&str]| Ev::FolderWizardBrowsed {
            path: path.into(),
            result: Ok(FolderListing {
                path: path.into(),
                parent: (path != "/").then(|| "/".to_string()),
                entries: names
                    .iter()
                    .map(|n| FolderEntry {
                        name: n.to_string(),
                        symlink: false,
                        hidden: false,
                    })
                    .collect(),
                truncated: false,
            }),
        };
        self.send(Ev::FolderWizardOpened {
            server: server(),
            edit: None,
        });
        self.send(Ev::AdminResponded {
            server: server(),
            call: AdminCall::Databases(DbAction::List),
            result: Ok(AdminOutcome::ServerDatabases(Vec::new())),
        });
        self.send(listing("/", &["a", "b", "c", "d"]));
        self.send(Ev::FolderWizardBrowseRequested {
            path: folder.into(),
        });
        self.send(listing(folder, &[]));
        for _ in 0..3 {
            self.send(Ev::FolderWizardNext);
        }
        self.send(Ev::FolderWizardWebLinkUrlEdited { url: url.clone() });
        // the Admin's stores already asked for, and the link at that prefix
        let stores = |m: &Model| {
            let job = |j: &&Job| matches!(j, Job::Store { scope: 0, .. });
            m.jobs.iter().filter(job).count()
        };
        let before = stores(self);
        let held: Vec<String> = self.server[0]
            .iter()
            .filter(|l| prefix(&l.prefix) == folder)
            .map(|l| l.url.clone())
            .collect();
        self.send(Ev::FolderWizardFinish);
        if let Some(action) = self.database.take() {
            self.send(Ev::AdminResponded {
                server: server(),
                call: AdminCall::Databases(action),
                result: Ok(AdminOutcome::Done),
            });
        }
        // stored: what the user had at that prefix is replaced
        if stores(self) > before {
            self.expected
                .retain(|(s, _), l| *s != 0 || prefix(&l.prefix) != folder);
            for url in held {
                self.kept.remove(&url);
            }
        }
        if self.w.view().folder_wizard.is_some() {
            self.send(Ev::FolderWizardClosed);
        }
        self.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
    }

    /// The Server runs a request it has not run yet.
    fn run_job(&mut self, at: usize, fine: bool) {
        let dice = if fine { 99 } else { self.rng.below(100) };
        let mut changed = false;
        match &mut self.jobs[at] {
            Job::Load(lists @ None) => *lists = Some(self.server.clone()),
            Job::Store {
                scope,
                links,
                result: result @ None,
            } => {
                let new: Vec<usize> = (0..links.len())
                    .filter(|&i| !self.server[*scope].contains(&links[i]))
                    .collect();
                *result = Some(match (dice, new.first()) {
                    // not stored, or stored and the answer lost
                    (0..=9, _) => Err(WebLinksFailure::Failed),
                    (10..=19, _) => {
                        self.server[*scope] = links.clone();
                        changed = true;
                        Err(WebLinksFailure::Failed)
                    }
                    (20..=26, Some(&index)) => {
                        let url = links[index].url.clone();
                        self.expected
                            .retain(|(s, _), l| *s != *scope || l.url != url);
                        Err(WebLinksFailure::Rejected(vec![WebLinkFieldError {
                            index,
                            field: WebLinkField::Url,
                            problem: WebLinkProblem::InvalidUrl,
                        }]))
                    }
                    _ => {
                        self.server[*scope] = links.clone();
                        changed = true;
                        Ok(())
                    }
                });
                self.steps.push(format!("  (server: {result:?})"));
            }
            _ => {}
        }
        if changed {
            self.jobs.push(Job::Changed);
        }
    }

    fn answer_job(&mut self, at: usize, fine: bool) {
        let server = String::from(SERVER);
        let lost = !fine && self.rng.chance(10);
        match self.jobs.remove(at) {
            Job::Load(Some([admin, own])) => {
                if lost {
                    self.send(Ev::WebLinksLoadFailed { server });
                } else {
                    self.send(Ev::WebLinksLoaded { server, admin, own });
                }
            }
            Job::Store {
                scope,
                result: Some(result),
                ..
            } => self.send(Ev::WebLinksStored {
                server,
                scope: SCOPES[scope],
                result,
            }),
            Job::Changed => self.changed(),
            job => self.jobs.push(job),
        }
    }

    fn changed(&mut self) {
        self.send(Ev::ServerConfigChanged {
            server: SERVER.into(),
            part: ServerConfigPart::WebLinks,
            database: None,
        });
    }

    fn host_step(&mut self) {
        if self.jobs.is_empty() {
            return;
        }
        let at = self.rng.below(self.jobs.len());
        match &self.jobs[at] {
            Job::Load(None) | Job::Store { result: None, .. } => self.run_job(at, false),
            _ => self.answer_job(at, false),
        }
    }

    /// Everything asked is answered, and answered well.
    fn settle(&mut self) {
        for _ in 0..200 {
            if self.jobs.is_empty() || self.closed.is_some() {
                return;
            }
            self.run_job(0, true);
            self.answer_job(0, true);
        }
        panic!("the window never stops asking");
    }

    /// Someone else changes a list while the window waits for nothing, and it
    /// reads them again.
    fn someone_else(&mut self) {
        self.settle();
        if self.closed.is_some() {
            return;
        }
        let s = self.rng.below(2);
        let len = self.server[s].len();
        let free = ["/a", "/b", "/c", "/d"]
            .into_iter()
            .find(|p| self.server[s].iter().all(|l| l.prefix != *p));
        let url = self.url("https");
        let gone = match (self.rng.below(3), free) {
            (0, Some(p)) => {
                let at = self.rng.below(len + 1);
                self.server[s].insert(at, WebLinkText::new(p, url.clone()));
                self.expected
                    .retain(|(o, _), l| *o != s || prefix(&l.prefix) != p);
                self.kept.insert(url);
                None
            }
            (1, _) if len > 0 => {
                let at = self.rng.below(len);
                Some(self.server[s].remove(at))
            }
            (_, _) if len > 0 => {
                let at = self.rng.below(len);
                let old = self.server[s][at].clone();
                // theirs has to stay, unless a row shows unsaved text: it may
                // hold that very link, and saving it replaces theirs
                let edited = self.rows()[s].iter().any(|r| {
                    let shown = WebLinkText::new(r.prefix.clone(), r.url.clone());
                    !self.server[s].contains(&shown)
                });
                self.server[s][at].url = url.clone();
                if !edited {
                    self.kept.insert(url);
                }
                Some(old)
            }
            _ => None,
        };
        if let Some(gone) = gone {
            self.kept.remove(&gone.url);
            self.expected.retain(|(o, _), l| {
                *o != s || (l.url != gone.url && prefix(&l.prefix) != prefix(&gone.prefix))
            });
        }
        self.steps
            .push(format!("  (someone else: {:?})", self.server[s]));
        self.changed();
        self.settle();
    }

    fn step(&mut self) {
        match self.rng.below(100) {
            0..=11 => self.type_in_a_row(),
            12..=29 => self.commit_a_row(),
            30..=37 => self.add(),
            38..=45 => self.remove(),
            46..=81 => self.host_step(),
            82..=87 => self.someone_else(),
            88..=89 => self.changed(),
            90..=92 => {
                self.focus = None;
                self.send(Ev::FooterPressed);
            }
            93..=94 => self.send(Ev::CloseRequested),
            95 => {
                let answer = [CloseAnswer::Save, CloseAnswer::KeepEditing][self.rng.below(2)];
                if answer == CloseAnswer::Save {
                    self.focus = None;
                }
                self.send(Ev::CloseQuestionAnswered { answer });
            }
            96..=97 => self.wizard(),
            _ => self.calm(),
        }
    }

    /// The Server is well again: what was committed gets there.
    fn calm(&mut self) {
        self.settle();
        self.changed();
        self.settle();
        // what a failed store left behind goes with the next commit
        for s in 0..2 {
            if self.closed.is_some() {
                break;
            }
            let row = self.rows()[s]
                .iter()
                .find(|r| {
                    let text = WebLinkText::new(r.prefix.clone(), r.url.clone());
                    self.expected.get(&(s, r.id)) == Some(&text) || self.kept.contains(&r.url)
                })
                .cloned();
            if let Some(row) = row {
                let text = WebLinkText::new(row.prefix.clone(), row.url.clone());
                self.commit(s, row.id, text, false);
                self.settle();
            }
        }
        if self.closed.is_none() {
            self.check(&self.rows());
        }
    }

    fn check(&self, rows: &[Vec<WebLinkRowView>; 2]) {
        for ((s, id), link) in &self.expected {
            let row = rows[*s].iter().find(|r| r.id == *id);
            let refused = row.is_some_and(|r| r.prefix_error.is_some() || r.url_error.is_some());
            assert!(
                refused || self.server[*s].contains(link),
                "committed {link:?} is not on the Server: {:?}; rows {:?}",
                self.server[*s],
                rows[*s]
            );
        }
        for url in &self.kept {
            assert!(
                self.server.iter().flatten().any(|l| l.url == *url),
                "nobody touched {url}, and it is gone: {:?}",
                self.server
            );
        }
    }

    fn run(&mut self) {
        for _ in 0..STEPS {
            self.step();
            if self.closed.is_some() {
                break;
            }
        }
        if self.closed.is_none() {
            self.calm();
            self.send(Ev::CloseRequested);
        }
        if let Some(rows) = self.closed.clone() {
            // a store the Server failed, its answer not yet in: nobody hears it
            for job in &self.jobs {
                if let Job::Store {
                    scope,
                    links,
                    result: Some(Err(_)),
                } = job
                {
                    self.expected
                        .retain(|(s, _), l| s != scope || !links.contains(l));
                }
            }
            // the Server still runs what was sent
            for at in 0..self.jobs.len() {
                self.run_job(at, true);
            }
            self.check(&rows);
        }
    }
}

fn run(seed: u64) {
    let mut model = Model::new(seed);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| model.run()));
    if let Err(e) = result {
        let what = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        let tail = std::env::var("MODEL_TAIL")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);
        let from = model.steps.len().saturating_sub(tail);
        panic!(
            "seed {seed}: {what}\nlast steps:\n{}",
            model.steps[from..].join("\n")
        );
    }
}

#[test]
fn committed_links_reach_the_server_and_none_is_lost_or_doubled() {
    if let Ok(seed) = std::env::var("MODEL_SEED") {
        return run(seed.parse().unwrap());
    }
    let number = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let count = number("MODEL_SEEDS").unwrap_or(SEEDS);
    let offset = number("MODEL_OFFSET").unwrap_or(0);
    let mut failures = Vec::new();
    for seed in offset + 1..=offset + count {
        if let Err(e) = std::panic::catch_unwind(|| run(seed)) {
            let what = e.downcast_ref::<String>().cloned().unwrap_or_default();
            failures.push((seed, what));
        }
    }
    if let Some((_, what)) = failures.first() {
        let seeds: Vec<u64> = failures.iter().map(|f| f.0).take(20).collect();
        panic!("{} seeds failed: {seeds:?}\nfirst:\n{what}", failures.len());
    }
}
