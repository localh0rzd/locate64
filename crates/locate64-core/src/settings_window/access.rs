//! Server administration, Access rules part (Admin only): the per-Database
//! rule editor, the subtree picker and the effective Rule-set preview.
//!
//! Endpoints (host side, all Admin-only): `GET /api/v1/databases` (names),
//! `GET /api/v1/users/{name}/rules` (`[{id, database, path, effect,
//! permission}]`), `POST /api/v1/users/{name}/rules` and `PUT
//! /api/v1/users/{name}/rules/{id}` with `{database, path, effect,
//! permission}` (`path` null for the whole Database), `DELETE
//! /api/v1/users/{name}/rules/{id}`, and `GET
//! /api/v1/users/{name}/effective-rules[?database=]` (`[{database, access:
//! none|full|restricted, allow: [{path, permission}], deny: [path], entries}]`).
//! The subtree picker uses the ordinary search API as the Admin: `POST
//! /api/v1/search {query, databases: [db], sort: "path"}` and keeps the
//! `path` of every `dir` Hit (`AccessAction::BrowseDirectories`).
//!
//! Rules are per User; the Admin sees everything whatever the rules say, so
//! the Admin has none to edit. Deny wins where rules overlap: such rules get
//! a `note` and the view's `overlap` flag is set, so the UI can explain it.
//!
//! Which control sends what: choosing a User `AccessUserSelected`; the
//! Database filter `AccessDatabaseSelected`; the rule form `AccessRuleAdded`
//! / `AccessRuleReplaced`; a row's delete `AccessRuleRemoved`; "Preview"
//! `AccessPreviewRequested`; the folder button of the rule form
//! `AccessPickerOpened`, then `AccessPickerEntered` per folder (the Up button
//! enters `parent`) and `AccessPickerClosed`. The picked folder is the
//! picker's `path`; the host puts it into the rule form.

use super::closing::FormDraft;
use super::managed::ManagedBy;
use super::{AccessPrincipal, AdminOutcome, problem};
use crate::RulePath;
use crate::message::{Message, MessageArg};

/// Whether a rule grants or withholds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum AccessEffect {
    /// The User may see the subtree.
    Allow,
    /// The User may not; wins over any allow.
    Deny,
}

/// What an allow grants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum AccessPermission {
    /// Names, sizes and times.
    Metadata,
    /// Also the contents (thumbnails, previews).
    Content,
}

/// An Access rule as sent to the Server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct RuleSpec {
    /// The Database.
    pub database: String,
    /// A Published path (subtree); `None` for the whole Database.
    pub path: Option<String>,
    /// Allow or deny.
    pub effect: AccessEffect,
    /// `metadata` or `content`.
    pub permission: AccessPermission,
}

/// An Access rule as the Server lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ListedRule {
    /// The Server's id of the rule.
    pub id: i64,
    /// The rule.
    pub rule: RuleSpec,
}

/// What a User can see of a Database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum PreviewAccess {
    /// Nothing.
    None,
    /// Everything.
    Full,
    /// The allowed subtrees minus the denied ones.
    Restricted,
}

/// An allowed subtree in a preview.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct PreviewAllow {
    /// The Published path.
    pub path: String,
    /// What is granted.
    pub permission: AccessPermission,
}

/// The effective Rule set for one Database, as the Server computed it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct DatabasePreview {
    /// The Database.
    pub database: String,
    /// What the User can see of it.
    pub access: PreviewAccess,
    /// Allowed subtrees (when restricted).
    pub allow: Vec<PreviewAllow>,
    /// Denied subtrees (when restricted).
    pub deny: Vec<String>,
    /// Entries visible to the User; `None` when the Database has no Index yet.
    pub entries: Option<u64>,
}

/// A call to the Access rule endpoints. `who` is the User, or the Guest
/// (`/api/v1/guest/...` instead of `/api/v1/users/{user}/...`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum AccessAction {
    /// `GET /api/v1/databases`. Answered with `AdminOutcome::Databases`.
    ListDatabases,
    /// `GET /api/v1/users/{user}/rules` or `GET /api/v1/guest/rules`.
    /// Answered with `AdminOutcome::Rules`.
    ListRules {
        /// Whose rules.
        who: AccessPrincipal,
    },
    /// `POST /api/v1/users/{user}/rules` or `POST /api/v1/guest/rules`.
    AddRule {
        /// Whose rules.
        who: AccessPrincipal,
        /// The rule.
        rule: RuleSpec,
    },
    /// `PUT /api/v1/users/{user}/rules/{id}` or `PUT /api/v1/guest/rules/{id}`.
    ReplaceRule {
        /// Whose rules.
        who: AccessPrincipal,
        /// The rule's id.
        id: i64,
        /// The new rule.
        rule: RuleSpec,
    },
    /// `DELETE /api/v1/users/{user}/rules/{id}` or
    /// `DELETE /api/v1/guest/rules/{id}`.
    DeleteRule {
        /// Whose rules.
        who: AccessPrincipal,
        /// The rule's id.
        id: i64,
    },
    /// `GET /api/v1/users/{user}/effective-rules[?database=]` or
    /// `GET /api/v1/guest/effective-rules[?database=]`. Answered with
    /// `AdminOutcome::Preview`.
    Preview {
        /// Whose rules.
        who: AccessPrincipal,
        /// One Database, or all.
        database: Option<String>,
    },
    /// A search as the Admin for the subtree picker. Answered with
    /// `AdminOutcome::Directories`.
    BrowseDirectories {
        /// The Database searched.
        database: String,
        /// The Query (`type:dir [path:<prefix>]`).
        query: String,
    },
}

/// A row of the rule list.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct AccessRuleView {
    /// The Server's id of the rule.
    pub id: i64,
    /// The Database.
    pub database: String,
    /// The subtree; `None` for the whole Database.
    pub path: Option<String>,
    /// Allow or deny.
    pub effect: AccessEffect,
    /// `metadata` or `content`.
    pub permission: AccessPermission,
    /// Why this rule overlaps another (`settings-access-deny-inside-allow`
    /// with `allow`, `-deny-inside-database-allow`, `-allow-has-deny`,
    /// `-allow-overridden` with `deny`, `-allow-overridden-database`).
    pub note: Option<Message>,
}

/// What a preview node is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum PreviewNodeKind {
    /// An allowed subtree.
    Allowed(AccessPermission),
    /// A denied subtree.
    Denied,
}

/// A node of the preview tree, in path order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct PreviewNode {
    /// The Published path.
    pub path: String,
    /// How many other nodes enclose it.
    pub depth: usize,
    /// Allowed or denied.
    pub kind: PreviewNodeKind,
}

/// The preview for one Database.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct PreviewView {
    /// The Database.
    pub database: String,
    /// What the User can see of it.
    pub access: PreviewAccess,
    /// Entries visible to the User, if known.
    pub entries: Option<u64>,
    /// The allowed and denied subtrees as a tree (empty unless restricted).
    pub tree: Vec<PreviewNode>,
}

/// A folder in the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct PickerEntry {
    /// The folder's name.
    pub name: String,
    /// Its Published path.
    pub path: String,
}

/// The subtree picker.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct PickerView {
    /// The Database browsed.
    pub database: String,
    /// The folder shown (`/` at the top); the folder to pick.
    pub path: String,
    /// The folder above it, if any.
    pub parent: Option<String>,
    /// Its sub-folders, by path.
    pub children: Vec<PickerEntry>,
    /// A search is under way.
    pub loading: bool,
    /// The search result was cut off, so folders may be missing.
    pub truncated: bool,
    /// Why the search failed.
    pub error: Option<Message>,
}

/// The inline Access rule form as its host holds it
/// (`AccessRuleFormEdited`): what its button would send.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct AccessRuleForm {
    /// The rule being edited; `None` for a new one.
    pub id: Option<i64>,
    /// The Database.
    pub database: String,
    /// The Subtree as typed; blank for the whole Database.
    pub path: String,
    /// Allow or deny.
    pub effect: AccessEffect,
    /// `metadata` or `content`.
    pub permission: AccessPermission,
}

impl AccessRuleForm {
    fn rule_path(&self) -> Option<String> {
        Some(self.path.trim().to_string()).filter(|p| !p.is_empty())
    }
}

/// The Access rules part of the section, for one Server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct AccessView {
    /// The Server's Databases.
    pub databases: Vec<String>,
    /// The User whose rules are edited.
    pub user: Option<String>,
    /// The Guest's rules are edited (`user` is `None` then).
    pub guest: bool,
    /// The Database the list is filtered to (all when `None`).
    pub database: Option<String>,
    /// The User's rules.
    pub rules: Vec<AccessRuleView>,
    /// Some rules overlap: show the "deny wins" explanation.
    pub overlap: bool,
    /// The effective Rule set, as last previewed.
    pub preview: Option<Vec<PreviewView>>,
    /// A preview is being fetched.
    pub preview_loading: bool,
    /// The subtree picker, while open.
    pub picker: Option<PickerView>,
    /// Why the last call failed or was refused (`settings-admin-error-*`,
    /// `settings-access-error-database`, `settings-access-error-path`).
    pub error: Option<Message>,
    /// What manages the selected User's rules, if anything.
    pub rules_managed_by: Option<ManagedBy>,
    /// Why the rules are read-only (`settings-access-managed-seed|env`):
    /// the seed states them and overwrites changes on restart. Adding,
    /// replacing and removing a rule is refused with it.
    pub managed_reason: Option<Message>,
    /// The inline form the window holds: the host closes its form when this
    /// goes.
    pub form: Option<AccessRuleForm>,
}

/// The Databases a preview covers.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PreviewScope {
    All,
    Database(String),
}

impl PreviewScope {
    fn of(database: Option<String>) -> PreviewScope {
        database.map_or(PreviewScope::All, PreviewScope::Database)
    }

    fn database(&self) -> Option<String> {
        match self {
            PreviewScope::All => None,
            PreviewScope::Database(d) => Some(d.clone()),
        }
    }
}

#[derive(Default)]
pub(super) struct AccessState {
    databases: Vec<String>,
    /// Whose rules are shown: a User (whatever their name) or the Guest.
    selected: Option<AccessPrincipal>,
    database: Option<String>,
    rules: Vec<ListedRule>,
    preview: Option<Vec<DatabasePreview>>,
    /// What the preview shown or being fetched covers.
    preview_for: Option<PreviewScope>,
    preview_loading: bool,
    picker: Option<Picker>,
    error: Option<Message>,
    /// What manages the selected User's rules.
    rules_managed: Option<ManagedBy>,
    form: Option<FormDraft<AccessRuleForm, AccessAction>>,
}

struct Picker {
    database: String,
    path: String,
    query: String,
    children: Vec<PickerEntry>,
    loading: bool,
    truncated: bool,
    error: Option<Message>,
}

/// The rule path, normalised; `None` for the whole Database or a path the
/// Server would refuse.
fn rule_path(path: &Option<String>) -> Option<RulePath> {
    RulePath::new(path.as_deref()?).ok()
}

/// Whether `outer` is `inner` or encloses it; `None` is the whole Database.
fn encloses(outer: &Option<String>, inner: &Option<String>) -> bool {
    match (outer, inner) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(_), Some(_)) => match (rule_path(outer), rule_path(inner)) {
            (Some(o), Some(i)) => o.covers(i.as_str()),
            _ => false,
        },
    }
}

/// The picker's query for the subtree at `base` (`""` for the top). Every
/// value is quoted; inside quotes `\` and `"` are escaped.
fn browse_query(base: &str) -> String {
    if base.is_empty() {
        return "type:dir".to_string();
    }
    let escaped = base.replace('\\', "\\\\").replace('"', "\\\"");
    format!("type:dir path:\"{escaped}\"")
}

fn text(s: &str) -> MessageArg {
    MessageArg::Text(s.to_string())
}

/// The note for rule `i` among `rules` (same Database), if it overlaps.
fn note_for(rules: &[&ListedRule], i: usize) -> Option<Message> {
    let me = &rules[i].rule;
    let others = || {
        rules
            .iter()
            .enumerate()
            .filter(move |(j, _)| *j != i)
            .map(|(_, r)| &r.rule)
    };
    let msg = |id, args| Some(Message { id, args });
    match me.effect {
        AccessEffect::Deny => {
            // an allow that encloses this deny, and is not the same subtree
            let allow = others().find(|o| {
                o.effect == AccessEffect::Allow && encloses(&o.path, &me.path) && o.path != me.path
            })?;
            match &allow.path {
                Some(p) => msg(
                    "settings-access-deny-inside-allow",
                    vec![("allow", text(p))],
                ),
                None => msg("settings-access-deny-inside-database-allow", vec![]),
            }
        }
        AccessEffect::Allow => {
            if let Some(deny) =
                others().find(|o| o.effect == AccessEffect::Deny && encloses(&o.path, &me.path))
            {
                return match &deny.path {
                    Some(p) => msg("settings-access-allow-overridden", vec![("deny", text(p))]),
                    None => msg("settings-access-allow-overridden-database", vec![]),
                };
            }
            others()
                .any(|o| {
                    o.effect == AccessEffect::Deny
                        && encloses(&me.path, &o.path)
                        && o.path != me.path
                })
                .then(|| Message::plain("settings-access-allow-has-deny"))
        }
    }
}

fn preview_tree(p: &DatabasePreview) -> Vec<PreviewNode> {
    if p.access != PreviewAccess::Restricted {
        return Vec::new();
    }
    let mut nodes: Vec<(String, PreviewNodeKind)> = p
        .allow
        .iter()
        .map(|a| (a.path.clone(), PreviewNodeKind::Allowed(a.permission)))
        .chain(p.deny.iter().map(|d| (d.clone(), PreviewNodeKind::Denied)))
        .collect();
    nodes.sort_by(|a, b| a.0.cmp(&b.0));
    let paths: Vec<Option<String>> = nodes.iter().map(|(p, _)| Some(p.clone())).collect();
    nodes
        .iter()
        .enumerate()
        .map(|(i, (path, kind))| PreviewNode {
            path: path.clone(),
            depth: paths
                .iter()
                .enumerate()
                .filter(|(j, p)| *j != i && *p != &paths[i] && encloses(p, &paths[i]))
                .count(),
            kind: *kind,
        })
        .collect()
}

impl AccessState {
    pub(super) fn view(&self) -> AccessView {
        let shown: Vec<&ListedRule> = self
            .rules
            .iter()
            .filter(|r| self.database.as_ref().is_none_or(|d| *d == r.rule.database))
            .collect();
        let mut overlap = false;
        let rules = shown
            .iter()
            .map(|r| {
                // overlaps only count within one Database
                let same: Vec<&ListedRule> = self
                    .rules
                    .iter()
                    .filter(|o| o.rule.database == r.rule.database)
                    .collect();
                let at = same
                    .iter()
                    .position(|o| o.id == r.id)
                    .expect("a shown rule is among the rules of its Database");
                let note = note_for(&same, at);
                overlap |= note.is_some();
                AccessRuleView {
                    id: r.id,
                    database: r.rule.database.clone(),
                    path: r.rule.path.clone(),
                    effect: r.rule.effect,
                    permission: r.rule.permission,
                    note,
                }
            })
            .collect();
        AccessView {
            databases: self.databases.clone(),
            user: self.user().map(str::to_string),
            guest: self.selected == Some(AccessPrincipal::Guest),
            database: self.database.clone(),
            rules,
            overlap,
            preview: self.preview.as_ref().map(|ps| {
                ps.iter()
                    .map(|p| PreviewView {
                        database: p.database.clone(),
                        access: p.access,
                        entries: p.entries,
                        tree: preview_tree(p),
                    })
                    .collect()
            }),
            preview_loading: self.preview_loading,
            picker: self.picker.as_ref().map(|p| {
                let base = p.path.trim_end_matches('/');
                let parent = if base.is_empty() {
                    None
                } else {
                    Some(match base.rfind('/') {
                        // `/x` and the UNC host `//host` sit at the top
                        Some(0 | 1) | None => "/".to_string(),
                        Some(i) => base[..i].to_string(),
                    })
                };
                PickerView {
                    database: p.database.clone(),
                    path: p.path.clone(),
                    parent,
                    children: p.children.clone(),
                    loading: p.loading,
                    truncated: p.truncated,
                    error: p.error.clone(),
                }
            }),
            error: self.error.clone(),
            rules_managed_by: self.rules_managed,
            managed_reason: self.rules_managed.map(ManagedBy::rules_reason),
            form: self.form.as_ref().map(|f| f.form.clone()),
        }
    }

    /// A User was chosen. `is_admin`: the Admin has no rules.
    /// The selected User, if any.
    pub(super) fn user(&self) -> Option<&str> {
        match &self.selected {
            Some(AccessPrincipal::User(name)) => Some(name),
            _ => None,
        }
    }

    /// What manages the selected User's rules, as the Users list says.
    pub(super) fn set_rules_managed(&mut self, by: Option<ManagedBy>) {
        self.rules_managed = by;
    }

    pub(super) fn select_user(
        &mut self,
        user: &str,
        is_admin: bool,
        rules_managed: Option<ManagedBy>,
    ) -> Vec<AccessAction> {
        // a form belongs to the one it was opened for
        if self.user() != Some(user) {
            self.form = None;
        }
        self.selected = Some(AccessPrincipal::User(user.to_string()));
        self.rules_managed = rules_managed;
        self.rules.clear();
        self.preview = None;
        self.preview_for = None;
        self.preview_loading = false;
        self.picker = None;
        if is_admin {
            self.error = Some(Message::plain("settings-admin-error-admin-protected"));
            return Vec::new();
        }
        self.error = None;
        let mut calls = Vec::new();
        if self.databases.is_empty() {
            calls.push(AccessAction::ListDatabases);
        }
        calls.push(AccessAction::ListRules {
            who: AccessPrincipal::User(user.to_string()),
        });
        calls
    }

    /// The Guest was chosen: their rules are listed. The seed never manages
    /// them.
    pub(super) fn select_guest(&mut self) -> Vec<AccessAction> {
        if self.selected != Some(AccessPrincipal::Guest) {
            self.form = None;
        }
        self.selected = Some(AccessPrincipal::Guest);
        self.rules_managed = None;
        self.rules.clear();
        self.preview = None;
        self.preview_for = None;
        self.preview_loading = false;
        self.picker = None;
        self.error = None;
        let mut calls = Vec::new();
        if self.databases.is_empty() {
            calls.push(AccessAction::ListDatabases);
        }
        calls.push(AccessAction::ListRules {
            who: AccessPrincipal::Guest,
        });
        calls
    }

    /// The rules of the selected principal again (not cleared meanwhile).
    pub(super) fn reload(&self) -> Vec<AccessAction> {
        match self.selected.clone() {
            Some(who) => vec![AccessAction::ListRules { who }],
            None => Vec::new(),
        }
    }

    /// The Server's Databases, as the Admin's Database list has them.
    pub(super) fn set_databases(&mut self, names: Vec<String>) {
        self.databases = names;
    }

    /// The Databases of the picker again, once they were listed.
    pub(super) fn list_databases(&self) -> Option<AccessAction> {
        (!self.databases.is_empty()).then_some(AccessAction::ListDatabases)
    }

    pub(super) fn select_database(&mut self, database: Option<String>) {
        self.database = database;
    }

    /// Checks a rule form; the rule when it is fine.
    fn checked(
        &mut self,
        database: &str,
        path: Option<String>,
        effect: AccessEffect,
        permission: AccessPermission,
    ) -> Option<RuleSpec> {
        if database.is_empty() {
            self.error = Some(Message::plain("settings-access-error-database"));
            return None;
        }
        if path.as_deref().is_some_and(|p| RulePath::new(p).is_err()) {
            self.error = Some(Message::plain("settings-access-error-path"));
            return None;
        }
        self.error = None;
        // the Server's normalised form of the path
        let path = path.map(|p| {
            RulePath::new(&p)
                .map(|r| r.as_str().to_string())
                .unwrap_or(p)
        });
        Some(RuleSpec {
            database: database.to_string(),
            path,
            effect,
            permission,
        })
    }

    /// Shows why the rules cannot be changed, when the seed manages them.
    fn refuse_managed(&mut self) -> bool {
        match self.rules_managed {
            Some(by) => {
                self.error = Some(by.rules_reason());
                true
            }
            None => false,
        }
    }

    /// The rules may be changed for the selected one: not a User the seed
    /// manages.
    fn editable(&mut self) -> Option<AccessPrincipal> {
        let who = self.selected.clone()?;
        if who != AccessPrincipal::Guest && self.refuse_managed() {
            return None;
        }
        Some(who)
    }

    pub(super) fn add_rule(
        &mut self,
        database: &str,
        path: Option<String>,
        effect: AccessEffect,
        permission: AccessPermission,
    ) -> Option<AccessAction> {
        let who = self.editable()?;
        let rule = self.checked(database, path, effect, permission)?;
        Some(AccessAction::AddRule { who, rule })
    }

    pub(super) fn replace_rule(
        &mut self,
        id: i64,
        database: &str,
        path: Option<String>,
        effect: AccessEffect,
        permission: AccessPermission,
    ) -> Option<AccessAction> {
        let who = self.editable()?;
        let rule = self.checked(database, path, effect, permission)?;
        Some(AccessAction::ReplaceRule { who, id, rule })
    }

    pub(super) fn remove_rule(&mut self, id: i64) -> Option<AccessAction> {
        let who = self.editable()?;
        self.error = None;
        Some(AccessAction::DeleteRule { who, id })
    }

    pub(super) fn request_preview(&mut self, database: Option<String>) -> Option<AccessAction> {
        let who = self.selected.clone()?;
        self.preview_loading = true;
        self.preview_for = Some(PreviewScope::of(database.clone()));
        Some(AccessAction::Preview { who, database })
    }

    pub(super) fn open_picker(&mut self, database: &str) -> AccessAction {
        self.picker = Some(Picker {
            database: database.to_string(),
            path: "/".into(),
            query: String::new(),
            children: Vec::new(),
            loading: false,
            truncated: false,
            error: None,
        });
        self.enter("/").expect("the picker is open")
    }

    pub(super) fn enter(&mut self, path: &str) -> Option<AccessAction> {
        let picker = self.picker.as_mut()?;
        let Ok(path) = RulePath::new(path) else {
            picker.error = Some(Message::plain("settings-access-error-path"));
            return None;
        };
        picker.path = path.as_str().to_string();
        picker.query = browse_query(picker.path.trim_end_matches('/'));
        picker.children.clear();
        picker.loading = true;
        picker.truncated = false;
        picker.error = None;
        Some(AccessAction::BrowseDirectories {
            database: picker.database.clone(),
            query: picker.query.clone(),
        })
    }

    pub(super) fn close_picker(&mut self) {
        self.picker = None;
    }

    /// The inline form changed; `None` when it was closed.
    pub(super) fn form_edited(&mut self, form: Option<AccessRuleForm>) {
        // the same form reported again: the call it was sent with still stands
        if form.is_some() && self.form.as_ref().map(|f| &f.form) == form.as_ref() {
            return;
        }
        self.form = form.map(FormDraft::new);
    }

    /// The form's own button sent `action`.
    pub(super) fn form_sent(&mut self, action: &AccessAction) {
        if let Some(f) = &mut self.form {
            f.sent = Some(action.clone());
        }
    }

    /// Something was typed in or chosen: anything a new form does not open
    /// with, any change in an edit.
    pub(super) fn form_has_content(&self) -> bool {
        let Some(form) = self.form.as_ref().map(|f| &f.form) else {
            return false;
        };
        let Some(id) = form.id else {
            // it opens with the filter's Database, or the first
            let opened_with = self.databases.first();
            let other_database = opened_with.is_some_and(|d| *d != form.database)
                && self.database.as_ref() != Some(&form.database);
            return form.rule_path().is_some()
                || form.effect != AccessEffect::Allow
                || form.permission != AccessPermission::Metadata
                || other_database;
        };
        self.rules.iter().find(|r| r.id == id).is_none_or(|r| {
            let same_path = r.rule.path == form.rule_path()
                || (rule_path(&r.rule.path).is_some()
                    && rule_path(&r.rule.path).map(|p| p.as_str().to_string())
                        == rule_path(&form.rule_path()).map(|p| p.as_str().to_string()));
            !same_path
                || r.rule.database != form.database
                || r.rule.effect != form.effect
                || r.rule.permission != form.permission
        })
    }

    /// Submits the form, or closes it when it is empty: the call to send, and
    /// the one whose answer a close waits for. A refused form stays.
    pub(super) fn submit_form(&mut self) -> (Option<AccessAction>, Option<AccessAction>) {
        if !self.form_has_content() {
            self.form = None;
        }
        let Some(f) = &self.form else {
            return (None, None);
        };
        if let Some(sent) = &f.sent {
            return (None, Some(sent.clone()));
        }
        let form = f.form.clone();
        let path = form.rule_path();
        let action = match form.id {
            Some(id) => self.replace_rule(id, &form.database, path, form.effect, form.permission),
            None => self.add_rule(&form.database, path, form.effect, form.permission),
        };
        if let Some(a) = &action {
            self.form_sent(a);
        }
        (action.clone(), action)
    }

    pub(super) fn drop_form(&mut self) {
        self.form = None;
    }

    /// The calls that were open get no answer.
    pub(super) fn calls_lost(&mut self) {
        if let Some(f) = &mut self.form {
            f.sent = None;
        }
    }

    /// Takes the Server's answer; the calls that should follow.
    pub(super) fn responded(
        &mut self,
        call: &AccessAction,
        result: Result<super::AdminOutcome, super::AdminFailure>,
    ) -> Vec<AccessAction> {
        let mut next = Vec::new();
        if let Some(f) = &mut self.form
            && f.sent.as_ref() == Some(call)
        {
            if matches!(result, Ok(AdminOutcome::Done)) {
                self.form = None;
            } else {
                f.sent = None;
            }
        }
        match (call, result) {
            (AccessAction::BrowseDirectories { database, query }, result) => {
                // an answer for a folder the picker has left is dropped
                let Some(p) = self
                    .picker
                    .as_mut()
                    .filter(|p| p.loading && p.database == *database && p.query == *query)
                else {
                    return next;
                };
                p.loading = false;
                match result {
                    Ok(AdminOutcome::Directories { paths, truncated }) => {
                        // A Root's Entry holds its whole Published path, so
                        // there may be no Entry for a folder above it: the
                        // children are the next path segment of every Hit.
                        let base = p.path.trim_end_matches('/');
                        let prefix = format!("{base}/");
                        let mut kids: Vec<PickerEntry> = paths
                            .iter()
                            .filter_map(|path| {
                                let rest = path.strip_prefix(&prefix)?;
                                // at the top, `//host/..` (a UNC Root) has
                                // `//host` as its first segment
                                let (lead, rest) = match (base.is_empty(), rest.strip_prefix('/')) {
                                    (true, Some(unc)) => ("/", unc),
                                    _ => ("", rest),
                                };
                                let name = rest.split('/').next()?;
                                (!name.is_empty()).then(|| PickerEntry {
                                    name: format!(
                                        "{}{name}",
                                        if lead.is_empty() { "" } else { "//" }
                                    ),
                                    path: format!("{prefix}{lead}{name}"),
                                })
                            })
                            .collect();
                        kids.sort_by(|a, b| a.path.cmp(&b.path));
                        kids.dedup_by(|a, b| a.path == b.path);
                        p.children = kids;
                        p.truncated = truncated;
                    }
                    other => p.error = Some(problem(other)),
                }
            }
            (AccessAction::Preview { who, database }, result) => {
                // an answer for another User or Database than the one asked
                // for last is dropped
                if self.selected.as_ref() != Some(who)
                    || self
                        .preview_for
                        .as_ref()
                        .map(PreviewScope::database)
                        .as_ref()
                        != Some(database)
                {
                    return next;
                }
                self.preview_loading = false;
                match result {
                    Ok(AdminOutcome::Preview(p)) => {
                        self.preview = Some(p);
                        self.error = None;
                    }
                    other => self.error = Some(problem(other)),
                }
            }
            (AccessAction::ListDatabases, result) => match result {
                Ok(AdminOutcome::Databases(d)) => self.databases = d,
                other => self.error = Some(problem(other)),
            },
            (AccessAction::ListRules { who }, result) => {
                if self.selected.as_ref() != Some(who) {
                    return next;
                }
                match result {
                    Ok(AdminOutcome::Rules(r)) => {
                        self.rules = r;
                        self.error = None;
                    }
                    other => self.error = Some(problem(other)),
                }
            }
            (
                AccessAction::AddRule { who, .. }
                | AccessAction::ReplaceRule { who, .. }
                | AccessAction::DeleteRule { who, .. },
                result,
            ) => match result {
                // a change made for one no longer selected has nothing to show
                _ if self.selected.as_ref() != Some(who) => {}
                Ok(AdminOutcome::Done) => {
                    self.error = None;
                    next.push(AccessAction::ListRules { who: who.clone() });
                    // a preview that is showing would be stale
                    if let Some(scope) = self.preview_for.as_ref()
                        && (self.preview.is_some() || self.preview_loading)
                    {
                        next.push(AccessAction::Preview {
                            who: who.clone(),
                            database: scope.database(),
                        });
                        self.preview_loading = true;
                    }
                }
                other => self.error = Some(problem(other)),
            },
        }
        next
    }
}
