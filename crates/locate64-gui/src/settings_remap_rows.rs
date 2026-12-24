//! The Remap rules section as flat lines (one list for every Server): the
//! "first match wins" text, a rule being added from a link (the draft), and
//! per Server its ordered rules, the add form, "Test a path" and "Import
//! suggested rules". The window decides nothing: what is shown, which rule
//! matched, which warnings and errors there are, and whether a button can be
//! used come from the model's view (`ViewState.remap`); a control becomes one
//! model event.
//!
//! Reordering is Move up / Move down buttons plus Alt+Up / Alt+Down in a
//! rule's fields; no list of the Slint window offers drag, so drag is not
//! drawn (the model's `RemapRuleMoved` serves all three).
//!
//! Rules act at once, not on Apply: the model writes the config.

use crate::format::message_text;
use crate::settings_page::shows;
use locate64_core::settings_window::{
    RemapServerView, SettingsSection, SettingsWindowEvent as Ev, ViewState,
};
use locate64_core::{Message, MessageArg};

/// What a line shows. The numbers are the `kind` the Slint list switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemapKind {
    /// "The first matching rule wins".
    Intro = 0,
    /// A rule being added from a link: its Server, prefix, target field.
    Draft = 1,
    /// A Server's title.
    Server = 2,
    /// A rule the config file has and Config refuses.
    ConfigError = 3,
    /// One rule.
    Row = 4,
    /// The "add a rule" row.
    AddForm = 5,
    /// Why the last add or edit was refused.
    Error = 6,
    /// The "Test a path" box.
    TestPath = 7,
    /// What "Test a path" found.
    TestResult = 8,
    /// "Import suggested rules", its progress and why it failed.
    ImportTools = 9,
    /// One suggested rule with its check box.
    Suggestion = 10,
    /// Import selected / Cancel.
    ImportActions = 11,
    /// "Suggested rules", above the check list.
    SuggestionsHeading = 12,
}

/// What a line stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemapRef {
    /// The Server's base URL.
    pub server: String,
    /// The rule (or suggestion), on its line.
    pub index: Option<usize>,
}

/// The text and state of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemapLine {
    pub kind: RemapKind,
    /// A title, the "Test a path" text or the remapped path.
    pub text: String,
    /// A rule's Published path (the add form's and the draft's too).
    pub from: String,
    /// A rule's target.
    pub to: String,
    /// A rule as it is, while `from` and `to` hold an edit of it that is not
    /// saved.
    pub saved: Option<(String, String)>,
    /// An error (a row's: why its edit was refused), a progress text, "No rule matches", "already a rule".
    pub note: String,
    /// The target's warning (not there, or not checkable).
    pub warning: String,
    /// The rule is the one "Test a path" matched.
    pub matched: bool,
    /// The row can go up / down.
    pub can_up: bool,
    pub can_down: bool,
    /// The control of the line can be used.
    pub enabled: bool,
    /// A suggestion is ticked.
    pub selected: bool,
    /// The suggestions are being fetched.
    pub busy: bool,
    /// Not 0 on the row a move just put a rule at: the move's number. The row's
    /// first field takes the keyboard when it changes to a new number.
    pub focus_serial: u64,
}

/// What a control does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemapAct {
    /// A rule's fields were committed (Return, or the focus left one), with
    /// both texts. Typing alone writes nothing: a half-typed target must not
    /// be written to the config, checked or followed by the search window.
    Commit { from: String, to: String },
    /// A rule's fields were typed into, with both texts.
    Typed { from: String, to: String },
    /// A rule's delete button.
    Remove,
    /// A rule's Move up (button or Alt+Up).
    MoveUp,
    /// A rule's Move down (button or Alt+Down).
    MoveDown,
    /// The add form was typed into, with both its fields.
    NewEdited { from: String, to: String },
    /// The add form's button, with its two fields.
    Add { from: String, to: String },
    /// The "Test a path" box was typed into.
    TestEdited(String),
    /// "Import suggested rules".
    Import,
    /// A suggestion's check box.
    Toggle,
    /// Import selected.
    ConfirmImport,
    /// Cancel of the import.
    CancelImport,
    /// The draft's target was typed into.
    DraftTargetEdited(String),
    /// The draft's Add.
    DraftConfirm,
    /// The draft's Cancel.
    DraftCancel,
}

fn line(kind: RemapKind) -> RemapLine {
    RemapLine {
        kind,
        text: String::new(),
        from: String::new(),
        to: String::new(),
        saved: None,
        note: String::new(),
        warning: String::new(),
        matched: false,
        can_up: false,
        can_down: false,
        enabled: true,
        selected: false,
        busy: false,
        focus_serial: 0,
    }
}

fn label(id: &'static str) -> String {
    message_text(&Message::plain(id))
}

fn server_lines(out: &mut Vec<(RemapRef, RemapLine)>, server: &RemapServerView) {
    let at = |index: Option<usize>| RemapRef {
        server: server.url.clone(),
        index,
    };
    out.push((
        at(None),
        RemapLine {
            text: server.url.clone(),
            ..line(RemapKind::Server)
        },
    ));
    if let Some((i, message)) = &server.config_error {
        out.push((
            at(Some(*i)),
            RemapLine {
                note: message_text(&Message {
                    id: "ui-settings-remap-config-error",
                    args: vec![
                        ("number", MessageArg::Number(*i as u64 + 1)),
                        ("reason", MessageArg::Text(message_text(message))),
                    ],
                }),
                ..line(RemapKind::ConfigError)
            },
        ));
    }
    let matched = server.test.as_ref().and_then(|t| t.matched);
    let last = server.rules.len().saturating_sub(1);
    for (i, rule) in server.rules.iter().enumerate() {
        out.push((
            at(Some(i)),
            RemapLine {
                from: rule.typed.as_ref().map_or(&rule.from, |t| &t.from).clone(),
                to: rule.typed.as_ref().map_or(&rule.to, |t| &t.to).clone(),
                saved: rule
                    .typed
                    .as_ref()
                    .map(|_| (rule.from.clone(), rule.to.clone())),
                warning: rule
                    .target_warning
                    .as_ref()
                    .map(message_text)
                    .unwrap_or_default(),
                matched: matched == Some(i),
                can_up: i > 0,
                can_down: i < last,
                // a refused edit's reason is in its row, which always has a line for it
                note: server
                    .error
                    .as_ref()
                    .filter(|_| server.error_row == Some(i))
                    .map(message_text)
                    .unwrap_or_default(),
                focus_serial: if server.moved_row == Some(i) {
                    server.move_serial
                } else {
                    0
                },
                ..line(RemapKind::Row)
            },
        ));
    }
    out.push((
        at(None),
        RemapLine {
            from: server.new_from.clone(),
            to: server.new_to.clone(),
            ..line(RemapKind::AddForm)
        },
    ));
    if let (Some(error), None) = (&server.error, server.error_row) {
        out.push((
            at(None),
            RemapLine {
                note: message_text(error),
                ..line(RemapKind::Error)
            },
        ));
    }
    out.push((
        at(None),
        RemapLine {
            text: server.test_path.clone(),
            ..line(RemapKind::TestPath)
        },
    ));
    if let Some(test) = &server.test {
        out.push((
            at(None),
            RemapLine {
                text: test.result.clone(),
                note: match test.matched {
                    Some(i) => message_text(&Message {
                        id: "ui-settings-remap-matched-rule",
                        args: vec![("number", MessageArg::Number(i as u64 + 1))],
                    }),
                    None => label("ui-settings-remap-no-match"),
                },
                ..line(RemapKind::TestResult)
            },
        ));
    }
    out.push((
        at(None),
        RemapLine {
            text: label("ui-settings-remap-import"),
            note: server
                .import_error
                .as_ref()
                .map(message_text)
                .unwrap_or_else(|| {
                    if server.import_fetching {
                        label("ui-settings-remap-fetching")
                    } else {
                        String::new()
                    }
                }),
            busy: server.import_fetching,
            enabled: server.import_enabled,
            ..line(RemapKind::ImportTools)
        },
    ));
    if let Some(suggestions) = &server.import {
        out.push((
            at(None),
            RemapLine {
                text: label("ui-settings-remap-suggestions"),
                ..line(RemapKind::SuggestionsHeading)
            },
        ));
        for (i, s) in suggestions.iter().enumerate() {
            out.push((
                at(Some(i)),
                RemapLine {
                    from: s.from.clone(),
                    to: s.to.clone(),
                    note: if s.already_present {
                        label("ui-settings-remap-present")
                    } else {
                        String::new()
                    },
                    enabled: !s.already_present,
                    selected: s.selected,
                    ..line(RemapKind::Suggestion)
                },
            ));
        }
        out.push((
            at(None),
            RemapLine {
                note: if suggestions.is_empty() {
                    label("ui-settings-remap-no-suggestions")
                } else {
                    String::new()
                },
                enabled: suggestions.iter().any(|s| s.selected),
                ..line(RemapKind::ImportActions)
            },
        ));
    }
}

/// The lines of every Server, in display order; none while the section is
/// not on the open page or there is no Server.
pub fn lines(view: &ViewState) -> Vec<(RemapRef, RemapLine)> {
    if !shows(view, SettingsSection::Remap) || view.remap.servers.is_empty() {
        return Vec::new();
    }
    let mut out = vec![(
        RemapRef {
            server: String::new(),
            index: None,
        },
        RemapLine {
            text: message_text(&view.remap.first_match_wins),
            ..line(RemapKind::Intro)
        },
    )];
    if let Some(draft) = &view.remap.draft {
        out.push((
            RemapRef {
                server: draft.server.clone(),
                index: None,
            },
            RemapLine {
                text: draft.server.clone(),
                from: draft.from.clone(),
                to: draft.to.clone(),
                note: draft.error.as_ref().map(message_text).unwrap_or_default(),
                ..line(RemapKind::Draft)
            },
        ));
    }
    for server in &view.remap.servers {
        server_lines(&mut out, server);
    }
    out
}

/// The model event a control of `target` (with its current `shown` state)
/// stands for. A field edit that leaves the text as it is sends nothing, so
/// that a row the model has just rewritten does not echo.
pub fn event(target: &(RemapRef, RemapLine), act: RemapAct) -> Option<Ev> {
    let (r, shown) = target;
    let server = r.server.clone();
    match act {
        RemapAct::Typed { from, to } => {
            (from != shown.from || to != shown.to).then_some(Ev::RemapRuleTyped {
                server,
                index: r.index?,
                from,
                to,
            })
        }
        RemapAct::Commit { from, to } => {
            let (saved_from, saved_to) = shown
                .saved
                .as_ref()
                .map_or((&shown.from, &shown.to), |(f, t)| (f, t));
            (from != *saved_from || to != *saved_to).then_some(Ev::RemapRuleEdited {
                server,
                index: r.index?,
                from,
                to,
            })
        }
        RemapAct::Remove => Some(Ev::RemapRuleRemoved {
            server,
            index: r.index?,
        }),
        RemapAct::MoveUp => {
            let index = r.index?;
            (shown.can_up).then_some(Ev::RemapRuleMoved {
                server,
                index,
                to_index: index.checked_sub(1)?,
            })
        }
        RemapAct::MoveDown => {
            let index = r.index?;
            shown.can_down.then_some(Ev::RemapRuleMoved {
                server,
                index,
                to_index: index + 1,
            })
        }
        RemapAct::NewEdited { from, to } => (from != shown.from || to != shown.to)
            .then_some(Ev::RemapNewRuleEdited { server, from, to }),
        RemapAct::Add { from, to } => {
            (!from.is_empty() || !to.is_empty()).then_some(Ev::RemapRuleAdded { server, from, to })
        }
        RemapAct::TestEdited(path) => {
            (path != shown.text).then_some(Ev::RemapTestPathEdited { server, path })
        }
        RemapAct::Import => shown.enabled.then_some(Ev::RemapImportRequested { server }),
        RemapAct::Toggle => shown.enabled.then_some(Ev::RemapSuggestionToggled {
            server,
            index: r.index?,
        }),
        RemapAct::ConfirmImport => shown.enabled.then_some(Ev::RemapImportConfirmed { server }),
        RemapAct::CancelImport => Some(Ev::RemapImportCancelled { server }),
        RemapAct::DraftTargetEdited(to) => {
            (to != shown.to).then_some(Ev::RemapRuleDraftTargetEdited { to })
        }
        RemapAct::DraftConfirm => Some(Ev::RemapRuleDraftConfirmed),
        RemapAct::DraftCancel => Some(Ev::RemapRuleDraftCancelled),
    }
}

/// The example target a text field shows while empty: a drive letter or a
/// share on Windows, a mount point elsewhere.
fn placeholder_target(windows: bool) -> String {
    if windows {
        "Z:\\, \\\\host\\share".into()
    } else {
        "/mnt/media".into()
    }
}

/// The fixed texts of the section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemapLabels {
    pub title: String,
    pub from: String,
    pub to: String,
    pub add: String,
    pub test: String,
    pub import_selected: String,
    pub remove: String,
    pub move_up: String,
    pub move_down: String,
    pub cancel: String,
    pub placeholder_from: String,
    pub placeholder_test: String,
    /// The marker beside the rule "Test a path" matched.
    pub matched: String,
    pub placeholder_to: String,
}

impl RemapLabels {
    /// The texts, with the example of the platform (`windows`).
    pub fn new(windows: bool) -> RemapLabels {
        RemapLabels {
            title: label("ui-settings-remap"),
            from: label("ui-settings-remap-from"),
            to: label("ui-settings-remap-to"),
            add: label("ui-settings-remap-add"),
            test: label("ui-settings-remap-test"),
            import_selected: label("ui-settings-remap-import-selected"),
            remove: label("ui-settings-remap-remove"),
            move_up: label("ui-settings-remap-move-up"),
            move_down: label("ui-settings-remap-move-down"),
            cancel: label("ui-settings-remap-cancel"),
            placeholder_from: label("ui-settings-remap-from-example"),
            placeholder_test: label("ui-settings-remap-test-placeholder"),
            matched: label("ui-settings-remap-matched"),
            placeholder_to: placeholder_target(windows),
        }
    }
}
