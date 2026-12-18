//! What the selection comes to (the status bar's count and size, the Actions and why one cannot
//! run), and which of its local paths the host is asked about, worked out a slice at a time
//! (see `order`): a million selected Hits cost no event more than a slice. Until the walk is
//! done the last facts show. Also a Select all carried into a new search, a slice at a time.

use super::hits::Hits;
use super::order::{Budget, RowOrder};
use super::{
    Action, ActionItem, Existence, FEW_SELECTED, HitKey, Message, MessageArg, PathState, Pick,
    SearchWindow, SearchWindowCommand, Selection, SourceId, SourceKind, path_hash, path_with,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// What the host answered (or was asked) about local paths. Nothing here costs a pass over
/// every path at once: answers are applied a slice at a time, and forgetting is done by setting
/// maps aside (`older`) and letting them go once the selection was walked again.
#[derive(Default)]
pub(super) struct Known {
    now: HashMap<String, Existence>,
    /// Answers from before the selection was last walked, newest first, each with whether only
    /// "exists" still counts: those the walk finds selected move to `now`.
    older: Vec<(HashMap<String, Existence>, bool)>,
    /// Batches asked about and not answered yet.
    open: HashSet<u64>,
    /// Batches answered: a path still asked in one is unreachable.
    closed: HashSet<u64>,
    /// Answers to apply, a slice at a time.
    answers: std::collections::VecDeque<(u64, std::vec::IntoIter<(String, PathState)>)>,
}

impl Known {
    fn resolve(&self, e: Existence) -> Existence {
        match e {
            Existence::Requested(b) if self.closed.contains(&b) => {
                Existence::Answered(PathState::Unreachable)
            }
            e => e,
        }
    }

    pub(super) fn get(&self, path: &str) -> Option<Existence> {
        if let Some(&e) = self.now.get(path) {
            return Some(self.resolve(e));
        }
        let (e, exists_only) = self
            .older
            .iter()
            .find_map(|(map, only)| map.get(path).map(|&e| (e, *only)))?;
        let e = self.resolve(e);
        (!exists_only || e == Existence::Answered(PathState::Exists)).then_some(e)
    }

    /// Forgets every answer but "exists".
    pub(super) fn retain_exists(&mut self) {
        self.set_aside();
        for (_, only) in &mut self.older {
            *only = true;
        }
    }

    fn set_aside(&mut self) {
        if !self.now.is_empty() {
            self.older.insert(0, (std::mem::take(&mut self.now), false));
        }
    }

    /// The host's answers for `batch`, applied later (`answer_on`); ignored unless it is asked
    /// about still.
    pub(super) fn receive(&mut self, batch: u64, results: Vec<(String, PathState)>) {
        if self.open.remove(&batch) {
            self.answers.push_back((batch, results.into_iter()));
        }
    }

    /// Applies answers as far as `budget` goes; whether all are.
    pub(super) fn answer_on(&mut self, budget: &mut Budget) -> bool {
        while let Some((batch, results)) = self.answers.front_mut() {
            let batch = *batch;
            for (path, state) in results.by_ref() {
                budget.spend(1);
                for map in
                    std::iter::once(&mut self.now).chain(self.older.iter_mut().map(|o| &mut o.0))
                {
                    if let Some(e) = map.get_mut(&path)
                        && *e == Existence::Requested(batch)
                    {
                        *e = Existence::Answered(state);
                    }
                }
                if budget.spent() {
                    return false;
                }
            }
            // (a path the host did not answer counts as unreachable)
            self.closed.insert(batch);
            self.answers.pop_front();
        }
        true
    }

    pub(super) fn answering(&self) -> bool {
        !self.answers.is_empty()
    }

    /// Everything, to be let go of.
    pub(super) fn take(&mut self) -> Vec<HashMap<String, Existence>> {
        let mut maps: Vec<_> = std::mem::take(&mut self.older)
            .into_iter()
            .map(|(m, _)| m)
            .collect();
        maps.push(std::mem::take(&mut self.now));
        self.open.clear();
        self.closed.clear();
        // unapplied answers are only strings: few enough per event to let go of at once
        self.answers.clear();
        maps
    }

    /// The answers set aside before the selection was walked: let go of when it is.
    fn take_older(&mut self) -> Vec<HashMap<String, Existence>> {
        std::mem::take(&mut self.older)
            .into_iter()
            .map(|(m, _)| m)
            .collect()
    }

    /// Keeps the answer about selected `path`, if any still counts; whether one does.
    fn keep(&mut self, path: &str) -> bool {
        if self.now.contains_key(path) {
            return true;
        }
        for k in 0..self.older.len() {
            if let Some((path, e)) = self.older[k].0.remove_entry(path) {
                let only = self.older[k].1;
                if only && self.resolve(e) != Existence::Answered(PathState::Exists) {
                    return false;
                }
                self.now.insert(path, e);
                return true;
            }
        }
        false
    }

    fn ask(&mut self, path: String, batch: u64) {
        self.open.insert(batch);
        self.now.insert(path, Existence::Requested(batch));
    }
}

/// Facts made from the selection as it was at `selection_gen` `made_for`.
#[derive(Default)]
pub(super) struct Facts {
    made_for: u64,
    pub(super) selection: Selection,
    pub(super) actions: Vec<ActionItem>,
}

/// What the selected Hits come to, gathered one at a time.
#[derive(Default)]
pub(super) struct Tally {
    count: u64,
    total_size: u64,
    first: Option<Pick>,
    not_all_server: bool,
    lacks_web_link: bool,
    lacks_web_folder_link: bool,
    content_refused: bool,
    /// The first one's folder (as is and lowercased), and whether another is elsewhere.
    folder: Option<(String, String)>,
    several_folders: bool,
    unmapped: Option<String>,
    missing: Option<String>,
    unreachable: Option<String>,
    unchecked: bool,
}

impl Tally {
    /// Why Open cannot run, if it cannot: as `file_reason`, but it does not wait for the
    /// existence check, as the Preview pane's Open button does not (a gone file fails in the
    /// host). A double-click is a click and then Open at once, before any answer.
    pub(super) fn open_reason(&self) -> Option<Message> {
        self.file_reason()
            .filter(|reason| reason.id != "action-checking-path")
    }

    /// Why file actions (and dragging out) cannot run, if they cannot: unmapped beats missing
    /// beats unreachable beats not yet checked, the first of each kind.
    pub(super) fn file_reason(&self) -> Option<Message> {
        let reason = |id: &'static str, path: &String| {
            Some(Message {
                id,
                args: vec![("path", MessageArg::Text(path.clone()))],
            })
        };
        if let Some(published) = &self.unmapped {
            return reason("action-disabled-no-remap", published);
        }
        if let Some(path) = &self.missing {
            return reason("action-disabled-path-missing", path);
        }
        if let Some(path) = &self.unreachable {
            return reason("action-disabled-path-unreachable", path);
        }
        self.unchecked.then(|| Message {
            id: "action-checking-path",
            args: vec![],
        })
    }
}

/// The walk of the selection under way.
pub(super) struct FactsJob {
    made_for: u64,
    /// The Sources' `hits_epoch`s it began with: the picks mean other Hits after a change.
    epochs: Vec<u64>,
    order: Arc<RowOrder>,
    /// Whether the selected paths are asked about (and the others' answers forgotten).
    check: bool,
    stage: Stage,
    tally: Tally,
    asking: Vec<String>,
    batch: Option<u64>,
}

enum Stage {
    /// The named Hits looked up (`keys` then Select all's `except`), from the `k`th.
    Resolve {
        k: usize,
        named: HashSet<Pick>,
        except: HashSet<Pick>,
    },
    /// The rows (or the `picks` of a few named Hits) walked from `at`.
    Walk {
        at: usize,
        picks: Option<Vec<Pick>>,
        named: HashSet<Pick>,
        except: HashSet<Pick>,
    },
}

/// A Select all carried into a new search: the Published paths' hashes of the Hits it held,
/// so the same Hits are selected again where they come back (no key per Hit).
pub(super) enum Carry {
    /// Hashes made of `hits[..n]` (those not in `except`) from `next`.
    Make {
        selection: u64,
        source: SourceId,
        hits: Hits,
        n: usize,
        next: usize,
        except: HashSet<HitKey>,
    },
    /// Once a search has settled, only the hashes of Hits held stay (as keys of Hits not held go).
    Prune {
        selection: u64,
        source: SourceId,
        epoch: u64,
        next: usize,
        kept: HashSet<u64>,
    },
}

impl SearchWindow {
    /// The facts if they are those of the selection as it is.
    pub(super) fn made_facts(&self) -> Option<&Facts> {
        (self.facts.made_for == self.selection_gen && !self.facts_check_owed())
            .then_some(&self.facts)
    }

    fn facts_check_owed(&self) -> bool {
        self.facts_check && !self.platform.web
    }

    /// Adds Hit `p` to `t`.
    fn tally(&self, t: &mut Tally, p: Pick) {
        let (state, hit) = self.pick(p);
        t.count += 1;
        t.total_size += hit.display_size().unwrap_or(0);
        t.first.get_or_insert(p);
        t.lacks_web_link |= hit.web_link().is_none();
        t.lacks_web_folder_link |= hit.web_folder_link().is_none();
        if self.platform.web {
            t.content_refused |= !self.content_allowed(&state.source, hit);
            return;
        }
        t.not_all_server |= state.source.kind != SourceKind::Server;
        let (path, reachable) = path_with(&self.remap_rules, state, hit);
        if self.platform.can_shell_menu && !t.several_folders {
            // Core's same-folder test (by path text) is stricter than the platform's, which is
            // the real guard (it refuses a subset).
            let end = path.rfind(['/', '\\']).unwrap_or(0);
            let folder = &path[..end];
            match &t.folder {
                None => t.folder = Some((folder.to_string(), folder.to_lowercase())),
                Some((first, lower)) => {
                    t.several_folders = folder != first && folder.to_lowercase() != *lower;
                }
            }
        }
        if t.unmapped.is_some() {
            return;
        }
        if !reachable {
            t.unmapped = Some(hit.published_path().to_string());
            return;
        }
        match self.known.get(&path) {
            Some(Existence::Answered(PathState::Exists)) => {}
            Some(Existence::Answered(PathState::Missing)) => {
                t.missing.get_or_insert_with(|| path.into_owned());
            }
            Some(Existence::Answered(PathState::Unreachable)) => {
                t.unreachable.get_or_insert_with(|| path.into_owned());
            }
            _ => t.unchecked = true,
        }
    }

    /// What `picks` come to, at once.
    pub(super) fn tally_of(&self, picks: &[Pick]) -> Tally {
        let mut t = Tally::default();
        for &p in picks {
            self.tally(&mut t, p);
        }
        t
    }

    /// The Action bar for a selection that comes to `t`.
    pub(super) fn actions_of(&self, t: &Tally) -> Vec<ActionItem> {
        if t.count == 0 {
            return Vec::new();
        }
        let web = self.platform.web;
        let disabled = |id: &'static str| Some(Message { id, args: vec![] });
        let kinds: &[Action] = if web {
            &[Action::CopyPath, Action::Download, Action::CopyLink]
        } else {
            &[
                Action::Open,
                Action::OpenFolder,
                Action::CopyPath,
                Action::OpenWith,
                Action::CopyAsFile,
            ]
        };
        let shell_menu = (!web && self.platform.can_shell_menu).then_some(Action::ExplorerMenu);
        let copy_hit_link = (!web && !t.not_all_server).then_some(Action::CopyLink);
        // Open: exactly one selected Hit has the link; Copy: every one has it.
        let one = t.count == 1;
        let link =
            |lacks: bool, open, copy| ((one && !lacks).then_some(open), (!lacks).then_some(copy));
        let (open_web_link, copy_web_link) =
            link(t.lacks_web_link, Action::OpenWebLink, Action::CopyWebLink);
        let (open_web_folder_link, copy_web_folder_link) = link(
            t.lacks_web_folder_link,
            Action::OpenWebFolderLink,
            Action::CopyWebFolderLink,
        );
        let add_web_link = t.first.filter(|_| one).and_then(|p| {
            let (state, hit) = self.pick(p);
            (hit.kind() == crate::EntryKind::Dir
                && state.source.kind == SourceKind::Server
                && !state.source.guest)
                .then_some(Action::AddWebLink)
        });
        kinds
            .iter()
            .copied()
            .chain(copy_hit_link)
            .chain(open_web_link)
            .chain(copy_web_link)
            .chain(open_web_folder_link)
            .chain(copy_web_folder_link)
            .chain(add_web_link)
            .chain(shell_menu)
            .map(|action| {
                let disabled_reason = match action {
                    Action::CopyAsFile if !self.platform.can_copy_files => {
                        disabled("action-disabled-unsupported")
                    }
                    Action::Open => t.open_reason(),
                    Action::OpenFolder | Action::OpenWith | Action::CopyAsFile => t.file_reason(),
                    Action::ExplorerMenu if t.several_folders => {
                        disabled("action-disabled-several-folders")
                    }
                    Action::ExplorerMenu => t.file_reason(),
                    Action::Download if !self.platform.content_permission || t.content_refused => {
                        disabled("action-disabled-no-content-permission")
                    }
                    _ => None,
                };
                ActionItem {
                    action,
                    enabled: disabled_reason.is_none(),
                    disabled_reason,
                }
            })
            .collect()
    }

    /// Makes the selection's facts (and asks about its paths when owed) as far as `budget` goes.
    /// Whether they are made.
    pub(super) fn settle_facts(&mut self, budget: &mut Budget) -> bool {
        loop {
            let made_for = self.selection_gen;
            let check = self.facts_check_owed();
            if let Some(job) = self.facts_job.take() {
                let epochs = self.sources.iter().map(|s| s.hits_epoch);
                if job.made_for == made_for
                    && job.epochs.iter().copied().eq(epochs)
                    && (job.check || !check)
                {
                    self.facts_job = Some(job);
                } else {
                    self.ask_now(job);
                }
            }
            let mut job = match self.facts_job.take() {
                Some(job) => job,
                None if self.facts.made_for == made_for && !check => return true,
                None if self.selection.is_empty() => {
                    if check {
                        // nothing is selected: no answer is needed
                        let known = self.known.take();
                        self.discarded.let_go(known);
                        self.facts_check = false;
                    }
                    self.facts = Facts {
                        made_for,
                        ..Facts::default()
                    };
                    self.view_changed_by_work = true;
                    return true;
                }
                None => self.facts_job_now(made_for, check),
            };
            if !self.walk_on(&mut job, budget) {
                self.facts_job = Some(job);
                return false;
            }
            if job.check {
                let older = self.known.take_older();
                self.discarded.let_go(older);
                self.facts_check = false;
            }
            self.facts = Facts {
                made_for: job.made_for,
                selection: Selection {
                    count: job.tally.count,
                    total_size: job.tally.total_size,
                },
                actions: self.actions_of(&job.tally),
            };
            self.ask_now(job);
            self.view_changed_by_work = true;
        }
    }

    fn facts_job_now(&mut self, made_for: u64, check: bool) -> FactsJob {
        let order = self.row_order();
        if check {
            self.known.set_aside();
            // (growing a large table at once would cost a slice)
            self.known
                .now
                .reserve(order.rows.len().min(self.known_reserve()));
        }
        let sel = &self.selection;
        let few = sel.all.is_none() && sel.carried.is_empty() && sel.keys.len() <= FEW_SELECTED;
        let stage = if few {
            Stage::Walk {
                at: 0,
                picks: Some(self.selected_picks(&order)),
                named: HashSet::new(),
                except: HashSet::new(),
            }
        } else {
            Stage::Resolve {
                k: 0,
                named: HashSet::new(),
                except: HashSet::new(),
            }
        };
        FactsJob {
            made_for,
            epochs: self.sources.iter().map(|s| s.hits_epoch).collect(),
            order,
            check,
            stage,
            tally: Tally::default(),
            asking: Vec::new(),
            batch: None,
        }
    }

    /// Asks the host about the paths `job` found (they are marked as asked already).
    fn ask_now(&mut self, job: FactsJob) {
        if let Some(batch) = job.batch
            && !job.asking.is_empty()
        {
            self.commands.push(SearchWindowCommand::CheckPathsExist {
                batch,
                paths: job.asking,
            });
        }
    }

    /// Walks on; whether the walk is done.
    fn walk_on(&mut self, job: &mut FactsJob, budget: &mut Budget) -> bool {
        loop {
            match &mut job.stage {
                Stage::Resolve { k, named, except } => {
                    let sel = &self.selection;
                    let keys = sel.keys.len();
                    let none = HashSet::new();
                    let excepted = sel.all.as_ref().map_or(&none, |a| &a.except);
                    if *k == 0 {
                        // (growing a large table at once would cost a slice)
                        named.reserve(keys);
                        except.reserve(excepted.len());
                    }
                    for key in sel.keys.iter().chain(excepted).skip(*k) {
                        if budget.spent() {
                            return false;
                        }
                        budget.spend(1);
                        if let Some((pos, i)) = self.find_hit(key) {
                            let pick = (pos as u32, i as u32);
                            if *k < keys {
                                named.insert(pick);
                            } else {
                                except.insert(pick);
                            }
                        }
                        *k += 1;
                    }
                    job.stage = Stage::Walk {
                        at: 0,
                        picks: None,
                        named: std::mem::take(named),
                        except: std::mem::take(except),
                    };
                }
                Stage::Walk {
                    at,
                    picks,
                    named,
                    except,
                } => {
                    let rows = picks.as_deref().unwrap_or(&job.order.rows);
                    let from = *at;
                    while *at < rows.len() {
                        if budget.spent() {
                            super::count(&self.work.picks_walked, *at - from);
                            return false;
                        }
                        let pick = rows[*at];
                        *at += 1;
                        budget.spend(1);
                        if picks.is_none() && !self.walked_is_selected(pick, named, except) {
                            continue;
                        }
                        self.tally(&mut job.tally, pick);
                        if job.check {
                            self.keep_known(pick, &mut job.asking, &mut job.batch);
                        }
                    }
                    super::count(&self.work.picks_walked, *at - from);
                    return true;
                }
            }
        }
    }

    fn walked_is_selected(
        &self,
        pick: Pick,
        named: &HashSet<Pick>,
        except: &HashSet<Pick>,
    ) -> bool {
        let (pos, i) = (pick.0 as usize, pick.1 as usize);
        if self.selection.covers(pos, i) {
            !except.contains(&pick)
        } else {
            named.contains(&pick) || self.carried_has(pos, i)
        }
    }

    /// Whether Hit `i` of the Source at `pos` is selected by a carried Select all.
    pub(super) fn carried_has(&self, pos: usize, i: usize) -> bool {
        let state = &self.sources[pos];
        self.selection
            .carried
            .get(&state.source.id)
            .is_some_and(|c| c.contains(&path_hash(state.hits[i].published_path())))
    }

    /// How many selected Hits there can be, about.
    fn known_reserve(&self) -> usize {
        let sel = &self.selection;
        let all: usize = sel.all.as_ref().map_or(0, |a| a.lens.iter().sum());
        all + sel.named()
    }

    /// Keeps what is known of the selected Hit's path, or asks about it.
    fn keep_known(&mut self, pick: Pick, asking: &mut Vec<String>, batch: &mut Option<u64>) {
        let state = &self.sources[pick.0 as usize];
        let hit = &state.hits[pick.1 as usize];
        let (path, reachable) = path_with(&self.remap_rules, state, hit);
        if !reachable || self.known.keep(&path) {
            return;
        }
        let batch = *batch.get_or_insert_with(|| {
            let b = self.next_check_batch;
            self.next_check_batch += 1;
            b
        });
        let path = path.into_owned();
        self.known.ask(path.clone(), batch);
        asking.push(path);
    }

    /// Carries the Select all's share of the Source at `pos` into what comes next: its Hits are
    /// taken (their indexes will mean other Hits) and named by hash a slice at a time.
    pub(super) fn carry_source(&mut self, pos: usize) {
        let Some(all) = &mut self.selection.all else {
            return;
        };
        let n = all.lens.get(pos).copied().unwrap_or(0);
        if n == 0 {
            return;
        }
        all.lens[pos] = 0;
        let except = if all.lens.iter().all(|&n| n == 0) {
            let except = std::mem::take(&mut all.except);
            self.selection.all = None;
            except
        } else {
            all.except.clone()
        };
        let source = self.sources[pos].source.id.clone();
        let hits = self.sources[pos].replace_hits(Hits::default());
        self.selection.carried.entry(source.clone()).or_default();
        self.carrying.push(Carry::Make {
            selection: self.selection.serial,
            source,
            hits,
            n,
            next: 0,
            except,
        });
    }

    /// Once a search has settled: a carried Select all keeps only Hits held.
    pub(super) fn prune_carried(&mut self) {
        let shown: HashSet<SourceId> = self
            .sources
            .iter()
            .filter(|s| s.checked)
            .map(|s| s.source.id.clone())
            .collect();
        let before = self.selection.carried.len();
        self.selection.carried.retain(|id, _| shown.contains(id));
        if self.selection.carried.len() != before {
            self.selection_gen += 1;
        }
        let selection = self.selection.serial;
        for source in self.selection.carried.keys() {
            let Some(state) = self.sources.iter().find(|s| &s.source.id == source) else {
                continue;
            };
            let queued = self.carrying.iter().any(|c| {
                matches!(c, Carry::Prune { source: s, epoch, selection: sel, .. }
                    if s == source && *epoch == state.hits_epoch && *sel == selection)
            });
            if !queued {
                self.carrying.push(Carry::Prune {
                    selection,
                    source: source.clone(),
                    epoch: state.hits_epoch,
                    next: 0,
                    kept: HashSet::new(),
                });
            }
        }
    }

    /// Carries on as far as `budget` goes; whether all is carried.
    pub(super) fn carry_on(&mut self, budget: &mut Budget) -> bool {
        while !self.carrying.is_empty() {
            let serial = self.selection.serial;
            let done = match &mut self.carrying[0] {
                Carry::Make {
                    selection,
                    source,
                    hits,
                    n,
                    next,
                    except,
                } => {
                    if *selection != serial {
                        true
                    } else {
                        let set = self.selection.carried.entry(source.clone()).or_default();
                        set.reserve(*n - *next);
                        while *next < *n {
                            if budget.spent() {
                                return false;
                            }
                            budget.spend(1);
                            let path = hits[*next].published_path();
                            *next += 1;
                            if !except.is_empty()
                                && except.contains(&HitKey::new(source.clone(), path))
                            {
                                continue;
                            }
                            set.insert(path_hash(path));
                        }
                        // the Hits come back selected as they come
                        self.selection_gen += 1;
                        self.facts_check = true;
                        true
                    }
                }
                Carry::Prune {
                    selection,
                    source,
                    epoch,
                    next,
                    kept,
                } => {
                    let state = self.sources.iter().find(|s| &s.source.id == source);
                    match (state, self.selection.carried.get(source)) {
                        (Some(state), Some(carried))
                            if *selection == serial && state.hits_epoch == *epoch =>
                        {
                            if *next == 0 {
                                // (growing a large table at once would cost a slice)
                                kept.reserve(carried.len());
                            }
                            for hit in state.hits.iter_from(*next) {
                                if budget.spent() {
                                    return false;
                                }
                                budget.spend(1);
                                *next += 1;
                                let hash = path_hash(hit.published_path());
                                if carried.contains(&hash) {
                                    kept.insert(hash);
                                }
                            }
                            if kept.len() != carried.len() {
                                self.selection_gen += 1;
                                let kept = std::mem::take(kept);
                                if kept.is_empty() {
                                    self.selection.carried.remove(source);
                                } else {
                                    self.selection.carried.insert(source.clone(), kept);
                                }
                            }
                            true
                        }
                        _ => true,
                    }
                }
            };
            if done && let Carry::Make { hits, .. } = self.carrying.remove(0) {
                self.discard(hits);
            }
        }
        true
    }

    /// Indexes the Hits held by path (`find_hit`'s index) as far as `budget` goes; whether all are.
    pub(super) fn index_on(&self, budget: &mut Budget) -> bool {
        let mut index = self.hit_index.lock().unwrap_or_else(|e| e.into_inner());
        if index.epoch != self.order_epoch || index.sources.len() != self.sources.len() {
            index.epoch = self.order_epoch;
            index.sources = self.sources.iter().map(|_| (0, HashMap::new())).collect();
        }
        for (state, (indexed, by_hash)) in self.sources.iter().zip(index.sources.iter_mut()) {
            let hits = &state.hits;
            if *indexed > hits.len() {
                *indexed = 0;
                by_hash.clear();
            }
            // (growing a large table at once would cost a slice)
            by_hash.reserve(hits.len() - *indexed);
            while *indexed < hits.len() {
                if budget.spent() {
                    return false;
                }
                let end = (*indexed + 256).min(hits.len());
                budget.spend((end - *indexed) as u64);
                for (k, hit) in hits.iter_from(*indexed).take(end - *indexed).enumerate() {
                    by_hash
                        .entry(path_hash(hit.published_path()))
                        .or_insert((*indexed + k) as u32);
                }
                *indexed = end;
            }
        }
        true
    }

    /// Applies the host's answers about paths as far as `budget` goes; whether all are.
    pub(super) fn answered_paths(&mut self, budget: &mut Budget) -> bool {
        if !self.known.answering() {
            return true;
        }
        if !self.known.answer_on(budget) {
            return false;
        }
        // the answers change what the Actions say
        self.selection_gen += 1;
        self.view_changed_by_work = true;
        if std::mem::take(&mut self.pending_shell_menu) {
            self.show_shell_menu_or_ours();
        }
        true
    }

    pub(super) fn facts_pending(&self) -> bool {
        self.known.answering()
            || self.facts_job.is_some()
            || !self.carrying.is_empty()
            || self.facts.made_for != self.selection_gen
            || self.facts_check_owed()
    }
}
