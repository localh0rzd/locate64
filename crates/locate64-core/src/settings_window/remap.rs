//! The Remap rules section (ADR-0006): an ordered list of Published-path
//! prefix to local target per Server, first match wins.
//!
//! Natively the rules live in the config file, as `[[servers."<url>".remap]]`
//! tables with `from` and `to`, and an edit is written at once (as Server
//! changes are), like every other change. On the web they live in the browser: an edit
//! emits [`SettingsWindowCommand::StoreRemapRules`] and the config is never
//! touched; the host answers the section opening with `RemapRulesLoaded`.
//!
//! "Test a path" runs [`remap_path`], the function the search-window model
//! shows Hits with, so Settings and results agree.
//!
//! Which control sends what: the list's add form sends `RemapRuleAdded`, a
//! row's fields `RemapRuleEdited`, its delete button `RemapRuleRemoved`, its
//! drag or Alt+Up / Alt+Down `RemapRuleMoved`; the test box sends
//! `RemapTestPathEdited`; "Import suggested rules" sends `RemapImportRequested`,
//! then the check boxes `RemapSuggestionToggled` and the buttons
//! `RemapImportConfirmed` / `RemapImportCancelled`.

use super::SettingsWindowCommand;
use crate::message::{Message, MessageArg};
use crate::remap::{RemapRule, remap_path};
use crate::search_window::PathState;
use crate::{RemapProblem, RemapRuleText};
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

/// Why a Server's list (the suggested Remap rules, the Databases) could not be fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ServerListFailure {
    /// There is no API token for the Server.
    NotSignedIn,
    /// The Server could not be reached.
    Unreachable,
    /// The Server answered with this HTTP status.
    Status(u16),
}

impl ServerListFailure {
    /// What to tell the user; the same for the Remap rules and the sync
    /// options, which both ask the Server with the signed-in token.
    pub(super) fn message(self) -> Message {
        match self {
            Self::NotSignedIn => Message::plain("settings-remap-error-suggestions-not-signed-in"),
            Self::Unreachable => Message::plain("settings-remap-error-suggestions-unreachable"),
            Self::Status(status) => Message {
                id: "settings-remap-error-suggestions-status",
                args: vec![("status", MessageArg::Number(u64::from(status)))],
            },
        }
    }
}

/// One Remap rule of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct RemapRuleView {
    /// The Published-path prefix.
    pub from: String,
    /// The local target.
    pub to: String,
    /// What the fields hold, while that is an edit that is not saved (typed,
    /// or refused).
    pub typed: Option<RemapRuleText>,
    /// Native only: the target is not there on this machine
    /// (`settings-remap-warning-target-missing`, or
    /// `settings-remap-warning-target-unreachable` when it could not be
    /// checked). `None` while unchecked or when it exists.
    pub target_warning: Option<Message>,
}

/// What "test a path" found.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct RemapTestView {
    /// The position of the rule that matched; `None` when no rule does.
    pub matched: Option<usize>,
    /// The remapped path (the path itself when no rule matches).
    pub result: String,
}

/// A suggested rule offered for import.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct RemapSuggestionView {
    /// The Published-path prefix.
    pub from: String,
    /// The suggested target.
    pub to: String,
    /// Whether it will be imported.
    pub selected: bool,
    /// A rule with this prefix is in the list already; it cannot be selected.
    pub already_present: bool,
}

/// The Remap rules of one Server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct RemapServerView {
    /// The Server's base URL.
    pub url: String,
    /// The rules, in the order they are tried.
    pub rules: Vec<RemapRuleView>,
    /// Why the last edit was refused (`settings-remap-error-*`).
    pub error: Option<Message>,
    /// The rule whose refused edit `error` is about; `None` when the error is
    /// of an add (or there is none).
    pub error_row: Option<usize>,
    /// The rule the last move put at this position: the window keeps the
    /// keyboard on it, so that a repeated Alt+Up moves the same rule.
    pub moved_row: Option<usize>,
    /// Counts the moves: a rule moved to the same position again is a new
    /// move, which the window follows with the keyboard again.
    pub move_serial: u64,
    /// What the "add a rule" row holds: the Published-path prefix typed so far.
    pub new_from: String,
    /// What the "add a rule" row holds: the target typed so far.
    pub new_to: String,
    /// A rule in the config file that Config refuses (hand-edited), with its
    /// position; the rule is not in `rules`. The message is the one the same
    /// rule gets when typed.
    pub config_error: Option<(usize, Message)>,
    /// The path in the test box.
    pub test_path: String,
    /// The test's answer; `None` while the box is empty.
    pub test: Option<RemapTestView>,
    /// Suggested rules are being fetched.
    pub import_fetching: bool,
    /// Why the suggestions could not be fetched
    /// (`settings-remap-error-suggestions-failed`, arg `problem`).
    pub import_error: Option<Message>,
    /// The suggestions to pick from, while the import is open.
    pub import: Option<Vec<RemapSuggestionView>>,
    /// Whether "Import suggested rules" can be used now.
    pub import_enabled: bool,
}

/// A rule being added from a link: Settings opens at the Remap rules with it
/// half-filled (`from` is the Published-path folder, `to` is still to type).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct RemapDraftView {
    /// The Server whose rules get it.
    pub server: String,
    /// The Published-path prefix.
    pub from: String,
    /// The target typed so far.
    pub to: String,
    /// Why the last attempt to add it was refused (`settings-remap-error-*`).
    pub error: Option<Message>,
}

/// The Remap rules section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct RemapView {
    /// A rule waiting to be completed; when present, the window opens at the
    /// Remap rules and shows it.
    pub draft: Option<RemapDraftView>,
    /// "First match wins" (`settings-remap-first-match-wins`), shown with the list.
    pub first_match_wins: Message,
    /// One entry per Server: the config's Servers natively, the Servers whose
    /// rules were loaded on the web.
    pub servers: Vec<RemapServerView>,
}

/// An edit of one Server's rules.
pub(super) enum RemapChange {
    Add(RemapRuleText),
    Edit(usize, RemapRuleText),
    Remove(usize),
    Move(usize, usize),
}

#[derive(Default)]
enum Import {
    #[default]
    Closed,
    Fetching,
    Failed(Message),
    Choosing(Vec<(RemapRuleText, bool)>),
}

#[derive(Default)]
struct ServerUi {
    error: Option<Message>,
    error_row: Option<usize>,
    moved_row: Option<usize>,
    move_serial: u64,
    new_from: String,
    new_to: String,
    /// Edits of rules that are typed or refused, by the rule as it is, so that
    /// they follow it when it moves.
    typed: Vec<(RemapRuleText, RemapRuleText)>,
    test_path: String,
    import: Import,
}

/// A rule being added from a link.
struct Draft {
    server: String,
    from: String,
    to: String,
}

pub(super) struct RemapSection {
    draft: Option<Draft>,
    web: bool,
    web_rules: BTreeMap<String, Vec<RemapRuleText>>,
    servers: BTreeMap<String, ServerUi>,
    /// What the host found out about targets.
    known: BTreeMap<String, PathState>,
    /// Targets the host was asked about.
    requested: BTreeSet<String>,
}

impl RemapSection {
    pub(super) fn new(web: bool) -> RemapSection {
        RemapSection {
            draft: None,
            web,
            web_rules: BTreeMap::new(),
            servers: BTreeMap::new(),
            known: BTreeMap::new(),
            requested: BTreeSet::new(),
        }
    }

    pub(super) fn start_draft(&mut self, server: String, prefix: String) {
        self.servers.entry(server.clone()).or_default().error = None;
        self.draft = Some(Draft {
            server,
            from: prefix,
            to: String::new(),
        });
    }

    /// The fields of `rule`, at `index`, hold `text`.
    pub(super) fn typed(
        &mut self,
        server: String,
        index: usize,
        rule: RemapRuleText,
        text: RemapRuleText,
    ) {
        let ui = self.servers.entry(server).or_default();
        ui.typed.retain(|(r, _)| *r != rule);
        if text != rule {
            ui.typed.push((rule, text));
        } else if ui.error_row == Some(index) {
            // nothing of the refused edit is left
            ui.error = None;
            ui.error_row = None;
        }
    }

    /// Forgets the typed edits of rules that are gone (the file or a change
    /// took them), so that they do not come back with an equal rule later.
    pub(super) fn retain_typed(&mut self, listed: &[(String, Vec<RemapRuleText>)]) {
        for (server, ui) in &mut self.servers {
            let rules = listed.iter().find(|(s, _)| s == server).map(|(_, r)| r);
            ui.typed
                .retain(|(rule, _)| rules.is_some_and(|r| r.contains(rule)));
        }
    }

    /// The unsaved edits of `rules`, each with its rule's position: those the
    /// rules accept first, so that the reason shown is of a refused one.
    pub(super) fn typed_edits(
        &self,
        server: &str,
        rules: &[RemapRuleText],
    ) -> Vec<(usize, RemapRuleText)> {
        let Some(ui) = self.servers.get(server) else {
            return Vec::new();
        };
        let mut edits: Vec<(usize, RemapRuleText)> = ui
            .typed
            .iter()
            .filter_map(|(rule, text)| Some((rules.iter().position(|r| r == rule)?, text.clone())))
            .collect();
        edits.sort_by_key(|(_, text)| check_rule(text).is_err());
        edits
    }

    /// The "add a rule" row was typed into.
    pub(super) fn edit_new_rule(&mut self, server: String, from: String, to: String) {
        let ui = self.servers.entry(server).or_default();
        ui.new_from = from;
        ui.new_to = to;
    }

    /// The rule of the "add a rule" row was added: the row is empty again.
    pub(super) fn new_rule_added(&mut self, server: &str) {
        if let Some(ui) = self.servers.get_mut(server) {
            ui.new_from.clear();
            ui.new_to.clear();
        }
    }

    pub(super) fn edit_draft_target(&mut self, to: String) {
        if let Some(d) = &mut self.draft {
            d.to = to;
        }
    }

    /// The draft as a rule to add, with its Server.
    pub(super) fn draft_rule(&self) -> Option<(String, RemapRuleText)> {
        self.draft.as_ref().map(|d| {
            (
                d.server.clone(),
                RemapRuleText::new(d.from.as_str(), d.to.as_str()),
            )
        })
    }

    /// After an attempt to add it: the draft is done unless it was refused.
    pub(super) fn draft_attempted(&mut self) {
        let refused = self.draft.as_ref().is_some_and(|d| {
            self.servers
                .get(&d.server)
                .is_some_and(|ui| ui.error.is_some())
        });
        if !refused {
            self.draft = None;
        }
    }

    pub(super) fn cancel_draft(&mut self) {
        self.draft = None;
    }

    /// What the "add a rule" row of `server` holds, when it holds anything.
    pub(super) fn new_rule(&self, server: &str) -> Option<(String, String)> {
        self.servers
            .get(server)
            .filter(|ui| !ui.new_from.trim().is_empty() || !ui.new_to.trim().is_empty())
            .map(|ui| (ui.new_from.clone(), ui.new_to.clone()))
    }

    /// A target was typed into the draft rule.
    pub(super) fn draft_typed(&self) -> bool {
        self.draft.as_ref().is_some_and(|d| !d.to.trim().is_empty())
    }

    /// The Servers of `listed` with a rule being added or edited.
    pub(super) fn pending(&self, listed: &[(String, Vec<RemapRuleText>)]) -> Vec<String> {
        listed
            .iter()
            .filter(|(s, rules)| {
                self.new_rule(s).is_some()
                    || !self.typed_edits(s, rules).is_empty()
                    || (self.draft_typed() && self.draft.as_ref().is_some_and(|d| d.server == *s))
            })
            .map(|(s, _)| s.clone())
            .collect()
    }

    /// Drops what is typed for the Server's rules, and the reason it was
    /// refused.
    pub(super) fn discard_typed(&mut self, server: &str) {
        if let Some(ui) = self.servers.get_mut(server) {
            ui.new_from.clear();
            ui.new_to.clear();
            ui.typed.clear();
            ui.error = None;
            ui.error_row = None;
        }
        if self.draft.as_ref().is_some_and(|d| d.server == server) {
            self.draft = None;
        }
    }

    pub(super) fn is_web(&self) -> bool {
        self.web
    }

    pub(super) fn web_rules(&self, server: &str) -> Option<&Vec<RemapRuleText>> {
        self.web_rules.get(server)
    }

    pub(super) fn web_servers(&self) -> Vec<(String, Vec<RemapRuleText>)> {
        self.web_rules
            .iter()
            .map(|(u, r)| (u.clone(), r.clone()))
            .collect()
    }

    pub(super) fn loaded(&mut self, server: String, rules: Vec<RemapRuleText>) {
        if self.web {
            let rules = rules.iter().filter_map(|r| check_rule(r).ok()).collect();
            self.web_rules.insert(server, rules);
        }
    }

    pub(super) fn store_command(
        &mut self,
        server: &str,
        rules: Vec<RemapRuleText>,
    ) -> SettingsWindowCommand {
        self.web_rules.insert(server.to_string(), rules.clone());
        SettingsWindowCommand::StoreRemapRules {
            server: server.to_string(),
            rules,
        }
    }

    /// Applies `change` to `rules`; whether they changed. A refused edit
    /// leaves the list alone and says why.
    pub(super) fn change(
        &mut self,
        server: &str,
        rules: &mut Vec<RemapRuleText>,
        change: RemapChange,
    ) -> bool {
        let ui = self.servers.entry(server.to_string()).or_default();
        let edited = match &change {
            RemapChange::Edit(i, _) => Some(*i),
            _ => None,
        };
        let moved = match &change {
            RemapChange::Move(_, to) => Some(*to),
            _ => None,
        };
        // the rule that an edit or a removal takes away
        let gone = match &change {
            RemapChange::Edit(i, _) | RemapChange::Remove(i) => rules.get(*i).cloned(),
            _ => None,
        };
        let result = match change {
            RemapChange::Add(rule) => check_rule(&rule).map(|rule| rules.push(rule)),
            RemapChange::Edit(i, rule) if i < rules.len() => {
                check_rule(&rule).map(|rule| rules[i] = rule)
            }
            RemapChange::Remove(i) if i < rules.len() => {
                rules.remove(i);
                Ok(())
            }
            RemapChange::Move(i, to) if i < rules.len() && to < rules.len() => {
                let rule = rules.remove(i);
                rules.insert(to, rule);
                Ok(())
            }
            _ => return false,
        };
        match result {
            Ok(()) => {
                if let Some(gone) = gone {
                    ui.typed.retain(|(r, _)| *r != gone);
                }
                ui.error = None;
                ui.error_row = None;
                ui.moved_row = moved;
                if moved.is_some() {
                    ui.move_serial += 1;
                }
                true
            }
            Err(e) => {
                ui.error = Some(e);
                ui.error_row = edited;
                false
            }
        }
    }

    pub(super) fn set_test_path(&mut self, server: &str, path: String) {
        self.servers
            .entry(server.to_string())
            .or_default()
            .test_path = path;
    }

    /// Whether a fetch should start: not while one is under way.
    pub(super) fn import_requested(&mut self, server: &str) -> bool {
        let ui = self.servers.entry(server.to_string()).or_default();
        if matches!(ui.import, Import::Fetching) {
            return false;
        }
        ui.import = Import::Fetching;
        true
    }

    pub(super) fn suggestions_reported(
        &mut self,
        server: &str,
        result: Result<Vec<RemapRuleText>, ServerListFailure>,
        present: &[RemapRuleText],
    ) {
        let Some(ui) = self.servers.get_mut(server) else {
            return;
        };
        if !matches!(ui.import, Import::Fetching) {
            return;
        }
        ui.import = match result {
            Err(failure) => Import::Failed(failure.message()),
            Ok(rules) => {
                let mut offered: Vec<(RemapRuleText, bool)> = Vec::new();
                for rule in rules.iter().filter_map(|r| check_rule(r).ok()) {
                    if offered.iter().any(|(o, _)| o.from == rule.from) {
                        continue;
                    }
                    let selected = !present.iter().any(|p| p.from == rule.from);
                    offered.push((rule, selected));
                }
                Import::Choosing(offered)
            }
        };
    }

    pub(super) fn toggle_suggestion(
        &mut self,
        server: &str,
        index: usize,
        present: &[RemapRuleText],
    ) {
        if let Some(Import::Choosing(offered)) = self.servers.get_mut(server).map(|u| &mut u.import)
            && let Some((rule, selected)) = offered.get_mut(index)
            && !present.iter().any(|p| p.from == rule.from)
        {
            *selected = !*selected;
        }
    }

    /// Appends the chosen suggestions to `rules`, in the order offered.
    pub(super) fn confirm_import(&mut self, server: &str, rules: &mut Vec<RemapRuleText>) -> bool {
        let Some(ui) = self.servers.get_mut(server) else {
            return false;
        };
        let Import::Choosing(offered) = std::mem::take(&mut ui.import) else {
            return false;
        };
        let before = rules.len();
        for (rule, selected) in offered {
            if selected && !rules.iter().any(|r| r.from == rule.from) {
                rules.push(rule);
            }
        }
        rules.len() != before
    }

    pub(super) fn cancel_import(&mut self, server: &str) {
        if let Some(ui) = self.servers.get_mut(server) {
            ui.import = Import::Closed;
        }
    }

    /// Asks about every target again (the config was reloaded, or a target
    /// changed): an earlier answer may be out of date.
    pub(super) fn refresh_checks(&mut self) {
        self.requested.clear();
    }

    pub(super) fn target_checked(&mut self, path: String, state: PathState) {
        if self.requested.contains(&path) {
            self.known.insert(path, state);
        }
    }

    /// Checks to ask the host for: every target not asked about yet. Never
    /// on the web, where the target is on another computer.
    pub(super) fn checks_needed(
        &mut self,
        servers: &[(String, Vec<RemapRuleText>)],
    ) -> Vec<SettingsWindowCommand> {
        if self.web {
            return Vec::new();
        }
        servers
            .iter()
            .flat_map(|(_, rules)| rules.iter())
            .filter(|r| self.requested.insert(r.to.clone()))
            .map(|r| SettingsWindowCommand::CheckPathExists { path: r.to.clone() })
            .collect()
    }

    pub(super) fn view(
        &self,
        servers: Vec<(String, Vec<RemapRuleText>)>,
        problems: &[(String, usize, RemapProblem)],
    ) -> RemapView {
        let empty = ServerUi::default();
        RemapView {
            draft: self.draft.as_ref().map(|d| RemapDraftView {
                server: d.server.clone(),
                from: d.from.clone(),
                to: d.to.clone(),
                error: self.servers.get(&d.server).and_then(|ui| ui.error.clone()),
            }),
            first_match_wins: Message::plain("settings-remap-first-match-wins"),
            servers: servers
                .into_iter()
                .map(|(url, rules)| {
                    let ui = self.servers.get(&url).unwrap_or(&empty);
                    let config_error = problems
                        .iter()
                        .find(|(u, _, _)| *u == url)
                        .map(|(_, i, p)| (*i, problem_message(*p)));
                    self.server_view(url, rules, ui, config_error)
                })
                .collect(),
        }
    }

    fn server_view(
        &self,
        url: String,
        rules: Vec<RemapRuleText>,
        ui: &ServerUi,
        config_error: Option<(usize, Message)>,
    ) -> RemapServerView {
        let test = (!ui.test_path.is_empty()).then(|| {
            let list: Vec<RemapRule> = rules.iter().map(RemapRuleText::to_rule).collect();
            let (result, prefix) = remap_path(&list, &ui.test_path);
            // the first rule that alone changes the answer is the one that matched
            let matched = prefix.and_then(|_| {
                (0..list.len()).find(|&i| remap_path(&list[..=i], &ui.test_path).1.is_some())
            });
            RemapTestView { matched, result }
        });
        let import = match &ui.import {
            Import::Choosing(offered) => Some(
                offered
                    .iter()
                    .map(|(rule, selected)| {
                        let already_present = rules.iter().any(|r| r.from == rule.from);
                        RemapSuggestionView {
                            from: rule.from.clone(),
                            to: rule.to.clone(),
                            selected: *selected && !already_present,
                            already_present,
                        }
                    })
                    .collect(),
            ),
            _ => None,
        };
        // two equal rules: the edit shows on the first, which it goes to
        let mut typed = ui.typed.clone();
        RemapServerView {
            rules: rules
                .into_iter()
                .map(|r| RemapRuleView {
                    typed: typed
                        .iter()
                        .position(|(rule, _)| *rule == r)
                        .map(|i| typed.remove(i).1),
                    target_warning: self.warning(&r.to),
                    from: r.from,
                    to: r.to,
                })
                .collect(),
            error: ui.error.clone(),
            error_row: ui.error.as_ref().and(ui.error_row),
            moved_row: ui.moved_row,
            move_serial: ui.move_serial,
            new_from: ui.new_from.clone(),
            new_to: ui.new_to.clone(),
            config_error,
            test_path: ui.test_path.clone(),
            test,
            import_fetching: matches!(ui.import, Import::Fetching),
            import_error: match &ui.import {
                Import::Failed(m) => Some(m.clone()),
                _ => None,
            },
            import,
            import_enabled: !matches!(ui.import, Import::Fetching),
            url,
        }
    }

    fn warning(&self, target: &str) -> Option<Message> {
        match self.known.get(target)? {
            PathState::Exists => None,
            PathState::Missing => Some(Message::plain("settings-remap-warning-target-missing")),
            PathState::Unreachable => {
                Some(Message::plain("settings-remap-warning-target-unreachable"))
            }
        }
    }
}

/// The message for a malformed rule: the same one whether the rule was typed
/// or found in the config (`Config` reports the [`RemapProblem`]).
pub(super) fn problem_message(problem: RemapProblem) -> Message {
    Message::plain(match problem {
        RemapProblem::FromEmpty => "settings-remap-error-from-empty",
        RemapProblem::FromNotAbsolute => "settings-remap-error-from-not-absolute",
        RemapProblem::ToEmpty => "settings-remap-error-to-empty",
        RemapProblem::ToMalformed => "settings-remap-error-to-malformed",
    })
}

fn check_rule(rule: &RemapRuleText) -> Result<RemapRuleText, Message> {
    rule.checked().map_err(problem_message)
}

/// Stores `rules` as the Server's `remap` array, leaving the rest of the
/// document alone.
pub(super) fn write_rules(doc: &mut DocumentMut, url: &str, rules: &[RemapRuleText]) {
    let Some(servers) = doc.get_mut("servers").and_then(Item::as_table_like_mut) else {
        return;
    };
    let is_table = servers.get(url).is_some_and(Item::is_table);
    let Some(entry) = servers.get_mut(url).and_then(Item::as_table_like_mut) else {
        return;
    };
    if rules.is_empty() {
        entry.remove("remap");
        return;
    }
    let item = if is_table {
        let mut tables = ArrayOfTables::new();
        for r in rules {
            let mut t = Table::new();
            t.insert("from", toml_edit::value(r.from.as_str()));
            t.insert("to", toml_edit::value(r.to.as_str()));
            tables.push(t);
        }
        Item::ArrayOfTables(tables)
    } else {
        let mut array = toml_edit::Array::new();
        for r in rules {
            let mut t = toml_edit::InlineTable::new();
            t.insert("from", r.from.as_str().into());
            t.insert("to", r.to.as_str().into());
            array.push(t);
        }
        toml_edit::value(array)
    };
    entry.insert("remap", item);
}
