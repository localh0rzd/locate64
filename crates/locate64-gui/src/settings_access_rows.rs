//! The Admin → Access rules part of the Settings window as flat lines (one
//! list for every administered Server), and what each control on them does:
//! a model event, or an edit of the rule form that the window keeps. The
//! window decides nothing: which Users and Databases exist, which rules
//! overlap, what the preview and the picker show, and every error comes from
//! the model's view.

use crate::format::{
    ACCESS_ALL_DATABASES, ACCESS_CHOOSE_USER, ACCESS_DENY_WINS, ACCESS_PICKER_TRUNCATED,
    access_effect_at, access_effect_index, access_effect_labels, access_permission_at,
    access_permission_index, access_permission_labels, access_preview_node, access_preview_text,
    access_rule_text, message_text,
};
use crate::settings_admin_rows::server_of;
use locate64_core::settings_window::{
    AccessAction, AccessEffect, AccessPermission, AccessPrincipal, AccessRuleForm, AccessRuleView,
    AccessView, AdminCall, PreviewNodeKind, SettingsWindowEvent as Ev, ViewState,
};
use std::collections::BTreeMap;

/// What a line shows. The numbers are the `kind` the Slint list switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessKind {
    /// A Server's title.
    Server = 0,
    /// The User chooser.
    UserChoice = 1,
    /// The Database filter.
    DatabaseFilter = 2,
    /// The last failure or refusal.
    Error = 3,
    /// Why the rules are read-only.
    Managed = 4,
    /// The "deny wins" explanation.
    Explain = 5,
    /// A rule, with Edit and Delete.
    Rule = 6,
    /// The rule form's title.
    FormHeader = 7,
    /// The rule form's Database.
    FormDatabase = 8,
    /// The rule form's path field and the folder button.
    FormPath = 9,
    /// The rule form's effect.
    FormEffect = 10,
    /// The rule form's permission.
    FormPermission = 11,
    /// The rule form's buttons.
    FormTools = 12,
    /// The Preview button.
    PreviewTools = 13,
    /// A previewed Database.
    PreviewDatabase = 14,
    /// An allowed or denied subtree of a preview.
    PreviewNode = 15,
    /// The picker's folder, Up, "Use this folder" and Close.
    PickerHeader = 16,
    /// A folder of the picker.
    PickerChild = 17,
    /// The picker's progress, truncation note or error.
    PickerNote = 18,
}

/// What a line stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessRow {
    Server,
    UserChoice,
    DatabaseFilter,
    Error,
    Managed,
    Explain,
    Rule(i64),
    FormHeader,
    FormDatabase,
    FormPath,
    FormEffect,
    FormPermission,
    FormTools,
    PreviewTools,
    PreviewDatabase(String),
    PreviewNode(String, usize),
    PickerHeader,
    PickerChild(String),
    PickerNote,
}

/// A line and the Server it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessRef {
    pub server: String,
    pub row: AccessRow,
}

/// The text of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessLine {
    pub kind: AccessKind,
    /// The line's main text (a rule, a path, a name, the field's content).
    pub text: String,
    /// A rule's note.
    pub note: String,
    /// On the picker header: the Database browsed.
    pub database: String,
    /// On a preview node: what it is (allowed with which permission, denied).
    pub status: String,
    /// A failure or refusal.
    pub error: String,
    /// The choices of a chooser, and the one shown.
    pub choices: Vec<String>,
    pub choice: usize,
    /// The line's controls work (false: read-only, or nothing to act on).
    pub enabled: bool,
    /// On the picker header and the Preview line: a call is under way.
    pub loading: bool,
    /// On the path line: the subtree picker is open.
    pub picker_open: bool,
    /// On the path line: the folder button works.
    pub can_browse: bool,
    /// On the picker header: Up is possible.
    pub can_go_up: bool,
    /// On a preview node: the subtree is denied.
    pub denied: bool,
    /// On a Rule line: it is the one in the form.
    pub editing: bool,
    /// On a Rule line: its deletion is being asked about.
    pub asking: bool,
    /// On a form line: the form edits a rule (Save) rather than adds one.
    pub saves: bool,
    /// Indent of a preview node.
    pub depth: usize,
}

fn line(kind: AccessKind) -> AccessLine {
    AccessLine {
        kind,
        text: String::new(),
        note: String::new(),
        database: String::new(),
        status: String::new(),
        error: String::new(),
        choices: Vec::new(),
        choice: 0,
        enabled: true,
        loading: false,
        picker_open: false,
        can_browse: false,
        can_go_up: false,
        denied: false,
        editing: false,
        asking: false,
        saves: false,
        depth: 0,
    }
}

/// What a control does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessAct {
    /// A chooser's entry was picked.
    Chosen(usize),
    /// The path field was edited.
    Edited(String),
    /// The form's Add rule / Save.
    Submit,
    /// Leave editing a rule.
    CancelEdit,
    /// A rule's Edit.
    Edit,
    /// A rule's Delete: asks first.
    Delete,
    /// The answer "delete it" to that question.
    Confirm,
    /// The answer "keep it".
    Keep,
    /// Preview.
    Preview,
    /// The folder button of the path field.
    Browse,
    /// A folder of the picker was entered.
    Enter,
    /// The picker goes up.
    Up,
    /// The picker's folder is taken as the rule's path.
    Use,
    /// Close the picker.
    Close,
}

/// A Server's rule form.
#[derive(Debug)]
struct Form {
    /// The User the form was filled for.
    user: Option<String>,
    database: Option<String>,
    path: String,
    effect: AccessEffect,
    permission: AccessPermission,
    editing: Option<i64>,
}

impl Default for Form {
    fn default() -> Self {
        Form {
            user: None,
            database: None,
            path: String::new(),
            effect: AccessEffect::Allow,
            permission: AccessPermission::Metadata,
            editing: None,
        }
    }
}

impl Form {
    /// The form as the model holds it, while there is something in it to save:
    /// anything a new rule does not start with, a change of an edited one.
    fn typed(&self, access: &AccessView) -> Option<AccessRuleForm> {
        let form = AccessRuleForm {
            id: self.editing,
            database: self.database(access)?.to_string(),
            path: self.path.clone(),
            effect: self.effect,
            permission: self.permission,
        };
        let changed = match self.editing.and_then(|id| rule_of(access, id)) {
            Some(r) => {
                r.database != form.database
                    || r.path.clone().unwrap_or_default() != form.path
                    || r.effect != form.effect
                    || r.permission != form.permission
            }
            None => {
                let new = Form::default();
                !form.path.trim().is_empty()
                    || form.effect != new.effect
                    || form.permission != new.permission
                    || new.database(access) != Some(form.database.as_str())
            }
        };
        changed.then_some(form)
    }

    /// Empties the form, for the same User: its choices too, which would be
    /// something to save otherwise.
    fn clear(&mut self) {
        *self = Form {
            user: self.user.take(),
            ..Form::default()
        };
    }

    /// The Database the form is about: its own choice if the Server still has
    /// it, else the filter's, else the first.
    fn database<'a>(&'a self, access: &'a AccessView) -> Option<&'a str> {
        let has = |d: &&str| access.databases.iter().any(|x| x == d);
        self.database
            .as_deref()
            .filter(has)
            .or(access.database.as_deref().filter(has))
            .or(access.databases.first().map(String::as_str))
    }
}

/// What the Access rules part keeps between renders: each Server's rule form.
#[derive(Debug, Default)]
pub struct AccessUi {
    forms: BTreeMap<String, Form>,
    /// Each form as the model was last told it.
    reported: BTreeMap<String, AccessRuleForm>,
    /// The rule (Server, id) whose deletion is asked about.
    asking: Option<(String, i64)>,
}

fn rule_of(access: &AccessView, id: i64) -> Option<&AccessRuleView> {
    access.rules.iter().find(|r| r.id == id)
}

impl AccessUi {
    /// Lets go of what the view no longer has: a Server, a User's form, the
    /// rule being edited once it is gone.
    fn settle(&mut self, view: &ViewState) {
        self.forms.retain(|server, form| {
            let Some(s) = server_of(view, server) else {
                return false;
            };
            if form.user != s.access.user {
                *form = Form {
                    user: s.access.user.clone(),
                    ..Form::default()
                };
            }
            if form
                .editing
                .is_some_and(|id| rule_of(&s.access, id).is_none())
            {
                form.editing = None;
            }
            true
        });
    }

    /// An event is on its way to the model: an add or replacement the Server
    /// accepted empties the form (a refused or failed one keeps it).
    pub fn observe(&mut self, event: &Ev) {
        if let Ev::AdminResponded {
            server,
            call:
                AdminCall::Access(
                    AccessAction::AddRule {
                        who: AccessPrincipal::User(user),
                        ..
                    }
                    | AccessAction::ReplaceRule {
                        who: AccessPrincipal::User(user),
                        ..
                    },
                ),
            result: Ok(_),
        } = event
            && let Some(form) = self.forms.get_mut(server)
            // the answer may be for a User the window has left since
            && form.user.as_deref() == Some(user.as_str())
        {
            form.clear();
        }
    }

    /// The reports of the forms that changed since the last ones: a form
    /// while something was typed in it, `None` once it is as it was.
    pub fn form_reports(&mut self, view: &ViewState) -> Vec<Ev> {
        let mut out = Vec::new();
        for (server, form) in &self.forms {
            let now = server_of(view, server).and_then(|s| form.typed(&s.access));
            if now.as_ref() == self.reported.get(server) {
                continue;
            }
            match &now {
                Some(f) => self.reported.insert(server.clone(), f.clone()),
                None => self.reported.remove(server),
            };
            out.push(Ev::AccessRuleFormEdited {
                server: server.clone(),
                form: now,
            });
        }
        out
    }

    /// Empties the forms the model was told of and has no more: they were
    /// saved, or discarded with the rest.
    pub fn settle_forms(&mut self, view: &ViewState) {
        self.settle(view);
        let forms = &mut self.forms;
        self.reported.retain(|server, _| {
            let held = server_of(view, server).is_some_and(|s| s.access.form.is_some());
            if !held && let Some(form) = forms.get_mut(server) {
                form.clear();
            }
            held
        });
    }

    /// The lines of every administered Server, in display order.
    pub fn lines(&mut self, view: &ViewState) -> Vec<(AccessRef, AccessLine)> {
        self.settle(view);
        let asking = self.asking.clone();
        let mut out = Vec::new();
        for s in view.admin.iter().flat_map(|a| &a.servers) {
            let a = &s.access;
            let form = self.forms.entry(s.server.clone()).or_insert_with(|| Form {
                user: a.user.clone(),
                ..Form::default()
            });
            let mut push = |row: AccessRow, l: AccessLine| {
                out.push((
                    AccessRef {
                        server: s.server.clone(),
                        row,
                    },
                    l,
                ))
            };
            push(
                AccessRow::Server,
                AccessLine {
                    text: s.server.clone(),
                    ..line(AccessKind::Server)
                },
            );
            let mut users = vec![ACCESS_CHOOSE_USER.to_string()];
            users.extend(s.users.iter().map(|u| u.name.clone()));
            let chosen = a
                .user
                .as_ref()
                .and_then(|u| s.users.iter().position(|x| x.name == *u))
                .map_or(0, |i| i + 1);
            push(
                AccessRow::UserChoice,
                AccessLine {
                    choices: users,
                    choice: chosen,
                    ..line(AccessKind::UserChoice)
                },
            );
            if let Some(e) = &a.error {
                push(
                    AccessRow::Error,
                    AccessLine {
                        error: message_text(e),
                        ..line(AccessKind::Error)
                    },
                );
            }
            let Some(user) = &a.user else { continue };
            if s.users.iter().any(|u| u.name == *user && u.is_admin) {
                continue;
            }
            let mut filter = vec![ACCESS_ALL_DATABASES.to_string()];
            filter.extend(a.databases.iter().cloned());
            let filtered = a
                .database
                .as_ref()
                .and_then(|d| a.databases.iter().position(|x| x == d))
                .map_or(0, |i| i + 1);
            push(
                AccessRow::DatabaseFilter,
                AccessLine {
                    choices: filter,
                    choice: filtered,
                    ..line(AccessKind::DatabaseFilter)
                },
            );
            let read_only = a.managed_reason.is_some();
            if let Some(reason) = &a.managed_reason {
                push(
                    AccessRow::Managed,
                    AccessLine {
                        text: message_text(reason),
                        ..line(AccessKind::Managed)
                    },
                );
            }
            if a.overlap {
                push(
                    AccessRow::Explain,
                    AccessLine {
                        text: ACCESS_DENY_WINS.to_string(),
                        ..line(AccessKind::Explain)
                    },
                );
            }
            for r in &a.rules {
                push(
                    AccessRow::Rule(r.id),
                    AccessLine {
                        text: access_rule_text(
                            &r.database,
                            r.path.as_deref(),
                            r.effect,
                            r.permission,
                        ),
                        note: r.note.as_ref().map(message_text).unwrap_or_default(),
                        enabled: !read_only,
                        editing: form.editing == Some(r.id),
                        asking: asking.as_ref() == Some(&(s.server.clone(), r.id)),
                        ..line(AccessKind::Rule)
                    },
                );
            }
            let database = form.database(a).map(str::to_string);
            let saves = form.editing.is_some();
            let enabled = !read_only;
            push(
                AccessRow::FormHeader,
                AccessLine {
                    saves,
                    ..line(AccessKind::FormHeader)
                },
            );
            push(
                AccessRow::FormDatabase,
                AccessLine {
                    choices: a.databases.clone(),
                    choice: a
                        .databases
                        .iter()
                        .position(|d| Some(d.as_str()) == database.as_deref())
                        .unwrap_or(0),
                    enabled,
                    ..line(AccessKind::FormDatabase)
                },
            );
            push(
                AccessRow::FormPath,
                AccessLine {
                    text: form.path.clone(),
                    enabled,
                    can_browse: enabled && database.is_some(),
                    picker_open: a.picker.is_some(),
                    ..line(AccessKind::FormPath)
                },
            );
            push(
                AccessRow::FormEffect,
                AccessLine {
                    choices: access_effect_labels(),
                    choice: access_effect_index(form.effect),
                    enabled,
                    ..line(AccessKind::FormEffect)
                },
            );
            push(
                AccessRow::FormPermission,
                AccessLine {
                    choices: access_permission_labels(),
                    choice: access_permission_index(form.permission),
                    // a deny withholds whatever the permission
                    enabled: enabled && form.effect == AccessEffect::Allow,
                    ..line(AccessKind::FormPermission)
                },
            );
            push(
                AccessRow::FormTools,
                AccessLine {
                    saves,
                    enabled: enabled && database.is_some(),
                    ..line(AccessKind::FormTools)
                },
            );
            if let Some(p) = &a.picker {
                push(
                    AccessRow::PickerHeader,
                    AccessLine {
                        text: p.path.clone(),
                        database: p.database.clone(),
                        loading: p.loading,
                        can_go_up: p.parent.is_some(),
                        ..line(AccessKind::PickerHeader)
                    },
                );
                for c in &p.children {
                    push(
                        AccessRow::PickerChild(c.path.clone()),
                        AccessLine {
                            text: c.name.clone(),
                            ..line(AccessKind::PickerChild)
                        },
                    );
                }
                if p.truncated || p.error.is_some() {
                    push(
                        AccessRow::PickerNote,
                        AccessLine {
                            error: p.error.as_ref().map(message_text).unwrap_or_default(),
                            text: if p.truncated {
                                ACCESS_PICKER_TRUNCATED.to_string()
                            } else {
                                String::new()
                            },
                            ..line(AccessKind::PickerNote)
                        },
                    );
                }
            }
            push(
                AccessRow::PreviewTools,
                AccessLine {
                    loading: a.preview_loading,
                    enabled: !a.preview_loading,
                    ..line(AccessKind::PreviewTools)
                },
            );
            for p in a.preview.iter().flatten() {
                push(
                    AccessRow::PreviewDatabase(p.database.clone()),
                    AccessLine {
                        text: access_preview_text(&p.database, p.access, p.entries),
                        ..line(AccessKind::PreviewDatabase)
                    },
                );
                for (i, n) in p.tree.iter().enumerate() {
                    push(
                        AccessRow::PreviewNode(p.database.clone(), i),
                        AccessLine {
                            text: n.path.clone(),
                            status: access_preview_node(n.kind),
                            depth: n.depth,
                            denied: n.kind == PreviewNodeKind::Denied,
                            ..line(AccessKind::PreviewNode)
                        },
                    );
                }
            }
        }
        // a question about a rule that is gone is over
        if let Some((server, id)) = &self.asking
            && !out
                .iter()
                .any(|(r, _)| r.server == *server && r.row == AccessRow::Rule(*id))
        {
            self.asking = None;
        }
        out
    }

    /// What the control `act` on the line `target` does; the model event it
    /// stands for, if it sends one.
    pub fn act(&mut self, target: &AccessRef, act: AccessAct, view: &ViewState) -> Option<Ev> {
        let server = target.server.clone();
        let s = server_of(view, &server)?;
        let a = &s.access;
        let read_only = a.managed_reason.is_some();
        let form = self.forms.entry(server.clone()).or_default();
        match (&target.row, act) {
            (AccessRow::UserChoice, AccessAct::Chosen(i)) => {
                let user = s.users.get(i.checked_sub(1)?)?.name.clone();
                Some(Ev::AccessUserSelected { server, user })
            }
            (AccessRow::DatabaseFilter, AccessAct::Chosen(i)) => {
                let database = match i.checked_sub(1) {
                    None => None,
                    Some(i) => Some(a.databases.get(i)?.clone()),
                };
                Some(Ev::AccessDatabaseSelected { server, database })
            }
            (AccessRow::FormDatabase, AccessAct::Chosen(i)) => {
                form.database = Some(a.databases.get(i)?.clone());
                None
            }
            (AccessRow::FormEffect, AccessAct::Chosen(i)) => {
                form.effect = access_effect_at(i)?;
                None
            }
            (AccessRow::FormPermission, AccessAct::Chosen(i)) => {
                form.permission = access_permission_at(i)?;
                None
            }
            (AccessRow::FormPath, AccessAct::Edited(t)) => {
                form.path = t;
                None
            }
            (AccessRow::FormPath, AccessAct::Browse) => {
                let database = form.database(a)?.to_string();
                Some(Ev::AccessPickerOpened { server, database })
            }
            (AccessRow::FormTools, AccessAct::Submit) => {
                let database = form.database(a)?.to_string();
                let path = Some(form.path.trim().to_string()).filter(|p| !p.is_empty());
                Some(match form.editing {
                    Some(id) => Ev::AccessRuleReplaced {
                        server,
                        id,
                        database,
                        path,
                        effect: form.effect,
                        permission: form.permission,
                    },
                    None => Ev::AccessRuleAdded {
                        server,
                        database,
                        path,
                        effect: form.effect,
                        permission: form.permission,
                    },
                })
            }
            (AccessRow::FormTools, AccessAct::CancelEdit) => {
                form.clear();
                None
            }
            (AccessRow::Rule(id), AccessAct::Edit) => {
                if read_only {
                    return None;
                }
                let r = rule_of(a, *id)?;
                form.database = Some(r.database.clone());
                form.path = r.path.clone().unwrap_or_default();
                form.effect = r.effect;
                form.permission = r.permission;
                form.editing = Some(*id);
                None
            }
            (AccessRow::Rule(id), AccessAct::Delete) => {
                if !read_only {
                    self.asking = Some((server, *id));
                }
                None
            }
            (AccessRow::Rule(_), AccessAct::Keep) => {
                self.asking = None;
                None
            }
            (AccessRow::Rule(id), AccessAct::Confirm) => {
                self.asking = None;
                Some(Ev::AccessRuleRemoved { server, id: *id })
            }
            (AccessRow::PreviewTools, AccessAct::Preview) => Some(Ev::AccessPreviewRequested {
                server,
                database: a.database.clone(),
            }),
            (AccessRow::PickerChild(path), AccessAct::Enter) => Some(Ev::AccessPickerEntered {
                server,
                path: path.clone(),
            }),
            (AccessRow::PickerHeader, AccessAct::Up) => {
                let path = a.picker.as_ref()?.parent.clone()?;
                Some(Ev::AccessPickerEntered { server, path })
            }
            (AccessRow::PickerHeader, AccessAct::Use) => {
                let p = a.picker.as_ref()?;
                form.path = p.path.clone();
                form.database = Some(p.database.clone());
                Some(Ev::AccessPickerClosed { server })
            }
            (AccessRow::PickerHeader, AccessAct::Close) => Some(Ev::AccessPickerClosed { server }),
            _ => None,
        }
    }
}
