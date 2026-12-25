//! The Admin → Access rules part of the Settings window as flat lines, and
//! the model events their controls stand for.

use locate64_core::settings_window::{
    AccessAction, AccessEffect, AccessPermission, AccessPrincipal, AdminAction, AdminCall,
    AdminFailure, AdminOutcome, DatabasePreview, FooterButton, ListedRule, ListedUser, ManagedBy,
    Platform, PreviewAccess, PreviewAllow, RuleSpec, SettingsWindow, SettingsWindowCommand,
    SettingsWindowEvent as Ev,
};
use locate64_gui::settings_access_rows::{
    AccessAct, AccessKind, AccessLine, AccessRef, AccessRow, AccessUi,
};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn user(name: &str, is_admin: bool, rules: Option<ManagedBy>) -> ListedUser {
    let mut u = ListedUser {
        name: name.into(),
        is_admin,
        disabled: false,
        managed: Default::default(),
    };
    u.managed.rules = rules;
    u
}

fn respond(w: &mut SettingsWindow, call: AdminCall, result: Result<AdminOutcome, AdminFailure>) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call,
        result,
    });
}

fn access_ok(w: &mut SettingsWindow, a: AccessAction, o: AdminOutcome) {
    respond(w, AdminCall::Access(a), Ok(o));
}

fn rule(id: i64, db: &str, path: Option<&str>, effect: AccessEffect) -> ListedRule {
    ListedRule {
        id,
        rule: RuleSpec {
            database: db.into(),
            path: path.map(String::from),
            effect,
            permission: AccessPermission::Metadata,
        },
    }
}

/// admin, ann, sam (rules from the seed); Databases main and other; ann has
/// an allow of /r and a deny of /r/x in main.
fn window(select: Option<&str>) -> SettingsWindow {
    let mut w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    respond(
        &mut w,
        AdminAction::ListUsers.call(),
        Ok(AdminOutcome::Users(vec![
            user("admin", true, None),
            user("ann", false, None),
            user("sam", false, Some(ManagedBy::Seed)),
        ])),
    );
    w.drain_commands();
    if let Some(u) = select {
        w.send(Ev::AccessUserSelected {
            server: SRV.into(),
            user: u.into(),
        });
        w.drain_commands();
        access_ok(
            &mut w,
            AccessAction::ListDatabases,
            AdminOutcome::Databases(vec!["main".into(), "other".into()]),
        );
        access_ok(
            &mut w,
            AccessAction::ListRules {
                who: AccessPrincipal::User(u.into()),
            },
            AdminOutcome::Rules(vec![
                rule(1, "main", Some("/r"), AccessEffect::Allow),
                rule(2, "main", Some("/r/x"), AccessEffect::Deny),
                rule(3, "other", None, AccessEffect::Allow),
            ]),
        );
        w.drain_commands();
    }
    w
}

fn target(row: AccessRow) -> AccessRef {
    AccessRef {
        server: SRV.into(),
        row,
    }
}

fn find(lines: &[(AccessRef, AccessLine)], row: AccessRow) -> &AccessLine {
    &lines
        .iter()
        .find(|(r, _)| r.row == row)
        .unwrap_or_else(|| panic!("no line for {row:?}"))
        .1
}

fn kinds(lines: &[(AccessRef, AccessLine)]) -> Vec<AccessKind> {
    lines.iter().map(|(_, l)| l.kind).collect()
}

fn act(ui: &mut AccessUi, w: &SettingsWindow, row: AccessRow, act: AccessAct) -> Option<Ev> {
    ui.act(&target(row), act, &w.view())
}

#[test]
fn there_are_no_lines_without_an_administered_server() {
    let w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    assert!(AccessUi::default().lines(&w.view()).is_empty());
}

#[test]
fn before_a_user_is_chosen_only_the_chooser_shows() {
    let w = window(None);
    let lines = AccessUi::default().lines(&w.view());
    assert_eq!(
        kinds(&lines),
        vec![AccessKind::Server, AccessKind::UserChoice]
    );
    let chooser = find(&lines, AccessRow::UserChoice);
    assert_eq!(chooser.choices[1..], ["admin", "ann", "sam"]);
    assert_eq!(chooser.choice, 0);
}

#[test]
fn choosing_a_user_sends_the_selection_and_the_admin_shows_the_error() {
    let mut w = window(None);
    let mut ui = AccessUi::default();
    assert_eq!(
        act(&mut ui, &w, AccessRow::UserChoice, AccessAct::Chosen(2)),
        Some(Ev::AccessUserSelected {
            server: SRV.into(),
            user: "ann".into()
        })
    );
    assert_eq!(
        act(&mut ui, &w, AccessRow::UserChoice, AccessAct::Chosen(0)),
        None
    );
    w.send(act(&mut ui, &w, AccessRow::UserChoice, AccessAct::Chosen(1)).unwrap());
    let lines = ui.lines(&w.view());
    assert_eq!(
        find(&lines, AccessRow::Error).error,
        "The Admin cannot be changed this way."
    );
    // nothing to edit for the Admin
    assert!(!kinds(&lines).contains(&AccessKind::FormTools));
}

#[test]
fn rules_show_with_notes_and_the_deny_wins_explanation_once() {
    let w = window(Some("ann"));
    let lines = AccessUi::default().lines(&w.view());
    assert_eq!(find(&lines, AccessRow::UserChoice).choice, 2);
    assert_eq!(
        find(&lines, AccessRow::Rule(1)).text,
        "Allow main: /r (metadata only)"
    );
    assert_eq!(
        find(&lines, AccessRow::Rule(3)).text,
        "Allow other: whole Database (metadata only)"
    );
    assert_eq!(find(&lines, AccessRow::Rule(2)).text, "Deny main: /r/x");
    assert_eq!(
        find(&lines, AccessRow::Rule(2)).note,
        "Denied inside the allowed /r."
    );
    assert_eq!(
        find(&lines, AccessRow::Rule(1)).note,
        "Some of this is denied by another rule."
    );
    assert_eq!(
        kinds(&lines)
            .iter()
            .filter(|k| **k == AccessKind::Explain)
            .count(),
        1
    );
}

#[test]
fn the_database_filter_sends_the_choice_and_narrows_the_list() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    let filter = ui.lines(&w.view());
    assert_eq!(
        find(&filter, AccessRow::DatabaseFilter).choices,
        ["All Databases", "main", "other"]
    );
    let ev = act(&mut ui, &w, AccessRow::DatabaseFilter, AccessAct::Chosen(2)).unwrap();
    assert_eq!(
        ev,
        Ev::AccessDatabaseSelected {
            server: SRV.into(),
            database: Some("other".into())
        }
    );
    w.send(ev);
    let lines = ui.lines(&w.view());
    assert_eq!(find(&lines, AccessRow::DatabaseFilter).choice, 2);
    assert!(!lines.iter().any(|(r, _)| r.row == AccessRow::Rule(1)));
    // a single remaining rule overlaps nothing: no explanation
    assert!(!kinds(&lines).contains(&AccessKind::Explain));
    assert_eq!(
        act(&mut ui, &w, AccessRow::DatabaseFilter, AccessAct::Chosen(0)),
        Some(Ev::AccessDatabaseSelected {
            server: SRV.into(),
            database: None
        })
    );
}

#[test]
fn the_form_adds_a_rule_from_what_was_typed_and_chosen() {
    let w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    assert_eq!(
        act(&mut ui, &w, AccessRow::FormDatabase, AccessAct::Chosen(1)),
        None
    );
    act(
        &mut ui,
        &w,
        AccessRow::FormPath,
        AccessAct::Edited(" /srv/pub ".into()),
    );
    act(&mut ui, &w, AccessRow::FormEffect, AccessAct::Chosen(1));
    act(&mut ui, &w, AccessRow::FormPermission, AccessAct::Chosen(1));
    let lines = ui.lines(&w.view());
    assert_eq!(find(&lines, AccessRow::FormDatabase).choice, 1);
    assert_eq!(find(&lines, AccessRow::FormPath).text, " /srv/pub ");
    assert_eq!(
        act(&mut ui, &w, AccessRow::FormTools, AccessAct::Submit),
        Some(Ev::AccessRuleAdded {
            server: SRV.into(),
            database: "other".into(),
            path: Some("/srv/pub".into()),
            effect: AccessEffect::Deny,
            permission: AccessPermission::Content,
        })
    );
}

#[test]
fn an_empty_path_adds_a_whole_database_rule_in_the_first_database() {
    let w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    assert_eq!(
        act(&mut ui, &w, AccessRow::FormTools, AccessAct::Submit),
        Some(Ev::AccessRuleAdded {
            server: SRV.into(),
            database: "main".into(),
            path: None,
            effect: AccessEffect::Allow,
            permission: AccessPermission::Metadata,
        })
    );
}

#[test]
fn editing_a_rule_fills_the_form_and_saving_replaces_it() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    act(&mut ui, &w, AccessRow::Rule(2), AccessAct::Edit);
    let lines = ui.lines(&w.view());
    assert!(find(&lines, AccessRow::Rule(2)).editing);
    assert!(find(&lines, AccessRow::FormTools).saves);
    assert_eq!(find(&lines, AccessRow::FormPath).text, "/r/x");
    assert_eq!(find(&lines, AccessRow::FormEffect).choice, 1);
    act(
        &mut ui,
        &w,
        AccessRow::FormPath,
        AccessAct::Edited("/r/y".into()),
    );
    assert_eq!(
        act(&mut ui, &w, AccessRow::FormTools, AccessAct::Submit),
        Some(Ev::AccessRuleReplaced {
            server: SRV.into(),
            id: 2,
            database: "main".into(),
            path: Some("/r/y".into()),
            effect: AccessEffect::Deny,
            permission: AccessPermission::Metadata,
        })
    );
    // the Server accepted it: the form empties
    ui.observe(&Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Access(AccessAction::ReplaceRule {
            who: AccessPrincipal::User("ann".into()),
            id: 2,
            rule: RuleSpec {
                database: "main".into(),
                path: Some("/r/y".into()),
                effect: AccessEffect::Deny,
                permission: AccessPermission::Metadata,
            },
        }),
        result: Ok(AdminOutcome::Done),
    });
    w.drain_commands();
    let lines = ui.lines(&w.view());
    assert_eq!(find(&lines, AccessRow::FormPath).text, "");
    assert!(!find(&lines, AccessRow::FormTools).saves);
}

#[test]
fn a_refused_rule_keeps_what_was_typed() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    act(
        &mut ui,
        &w,
        AccessRow::FormPath,
        AccessAct::Edited("relative".into()),
    );
    w.send(act(&mut ui, &w, AccessRow::FormTools, AccessAct::Submit).unwrap());
    let lines = ui.lines(&w.view());
    assert_eq!(find(&lines, AccessRow::FormPath).text, "relative");
    assert_eq!(
        find(&lines, AccessRow::Error).error,
        "The path must be absolute, with / separators (for example /srv/pub)."
    );
}

#[test]
fn delete_asks_first_and_confirming_sends_the_rule_id() {
    let w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    assert_eq!(
        act(&mut ui, &w, AccessRow::Rule(3), AccessAct::Delete),
        None
    );
    let lines = ui.lines(&w.view());
    assert!(find(&lines, AccessRow::Rule(3)).asking);
    assert_eq!(
        act(&mut ui, &w, AccessRow::Rule(3), AccessAct::Confirm),
        Some(Ev::AccessRuleRemoved {
            server: SRV.into(),
            id: 3
        })
    );
    assert!(!find(&ui.lines(&w.view()), AccessRow::Rule(3)).asking);
}

#[test]
fn keeping_a_rule_ends_the_question_and_sends_nothing() {
    let w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    act(&mut ui, &w, AccessRow::Rule(3), AccessAct::Delete);
    assert_eq!(act(&mut ui, &w, AccessRow::Rule(3), AccessAct::Keep), None);
    assert!(!find(&ui.lines(&w.view()), AccessRow::Rule(3)).asking);
}

#[test]
fn seed_managed_rules_disable_the_form_and_the_delete_buttons() {
    let w = window(Some("sam"));
    let mut ui = AccessUi::default();
    let lines = ui.lines(&w.view());
    assert_eq!(
        find(&lines, AccessRow::Managed).text,
        "This User's rules are set by the seed file; changes here would be overwritten."
    );
    for row in [
        AccessRow::Rule(1),
        AccessRow::FormDatabase,
        AccessRow::FormPath,
        AccessRow::FormEffect,
        AccessRow::FormPermission,
        AccessRow::FormTools,
    ] {
        assert!(!find(&lines, row.clone()).enabled, "{row:?}");
    }
    assert!(!find(&lines, AccessRow::FormPath).can_browse);
    // Edit does not load the form either
    act(&mut ui, &w, AccessRow::Rule(1), AccessAct::Edit);
    let lines = ui.lines(&w.view());
    assert!(!find(&lines, AccessRow::Rule(1)).editing);
}

#[test]
fn preview_asks_for_the_filtered_database_and_shows_an_indented_tree() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    assert_eq!(
        act(&mut ui, &w, AccessRow::PreviewTools, AccessAct::Preview),
        Some(Ev::AccessPreviewRequested {
            server: SRV.into(),
            database: None
        })
    );
    w.send(Ev::AccessPreviewRequested {
        server: SRV.into(),
        database: None,
    });
    let lines = ui.lines(&w.view());
    let tools = find(&lines, AccessRow::PreviewTools);
    assert!(tools.loading && !tools.enabled);
    access_ok(
        &mut w,
        AccessAction::Preview {
            who: AccessPrincipal::User("ann".into()),
            database: None,
        },
        AdminOutcome::Preview(vec![
            DatabasePreview {
                database: "main".into(),
                access: PreviewAccess::Restricted,
                allow: vec![PreviewAllow {
                    path: "/r".into(),
                    permission: AccessPermission::Content,
                }],
                deny: vec!["/r/x".into()],
                entries: Some(12_345),
            },
            DatabasePreview {
                database: "other".into(),
                access: PreviewAccess::Full,
                allow: vec![],
                deny: vec![],
                entries: None,
            },
        ]),
    );
    let lines = ui.lines(&w.view());
    assert!(!find(&lines, AccessRow::PreviewTools).loading);
    assert_eq!(
        find(&lines, AccessRow::PreviewDatabase("main".into())).text,
        "main: only these folders (12,345 Entries)"
    );
    let root = find(&lines, AccessRow::PreviewNode("main".into(), 0));
    assert_eq!((root.text.as_str(), root.depth), ("/r", 0));
    assert_eq!(root.status, "allowed, metadata and content");
    assert!(!root.denied);
    let inner = find(&lines, AccessRow::PreviewNode("main".into(), 1));
    assert_eq!(
        (
            inner.text.as_str(),
            inner.depth,
            inner.status.as_str(),
            inner.denied
        ),
        ("/r/x", 1, "denied", true)
    );
    assert_eq!(
        find(&lines, AccessRow::PreviewDatabase("other".into())).text,
        "other: everything"
    );
}

fn open_picker(w: &mut SettingsWindow, ui: &mut AccessUi) {
    ui.lines(&w.view());
    w.send(act(ui, w, AccessRow::FormPath, AccessAct::Browse).unwrap());
    w.drain_commands();
    access_ok(
        w,
        AccessAction::BrowseDirectories {
            database: "main".into(),
            query: "type:dir".into(),
        },
        AdminOutcome::Directories {
            paths: vec!["/r".into(), "/r/pub".into(), "/o".into()],
            truncated: true,
        },
    );
}

#[test]
fn the_picker_opens_for_the_forms_database_and_lists_folders_with_a_truncated_note() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    open_picker(&mut w, &mut ui);
    let lines = ui.lines(&w.view());
    let header = find(&lines, AccessRow::PickerHeader);
    assert_eq!(
        (header.text.as_str(), header.database.as_str()),
        ("/", "main")
    );
    assert!(!header.can_go_up);
    assert!(find(&lines, AccessRow::FormPath).picker_open);
    assert_eq!(find(&lines, AccessRow::PickerChild("/r".into())).text, "r");
    assert!(
        lines
            .iter()
            .any(|(r, _)| r.row == AccessRow::PickerChild("/o".into()))
    );
    assert_eq!(
        find(&lines, AccessRow::PickerNote).text,
        "The Database is large: some folders may be missing from this list."
    );
}

#[test]
fn the_picker_enters_a_folder_goes_up_and_closes() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    open_picker(&mut w, &mut ui);
    let enter = act(
        &mut ui,
        &w,
        AccessRow::PickerChild("/r".into()),
        AccessAct::Enter,
    )
    .unwrap();
    assert_eq!(
        enter,
        Ev::AccessPickerEntered {
            server: SRV.into(),
            path: "/r".into()
        }
    );
    w.send(enter);
    let lines = ui.lines(&w.view());
    assert!(find(&lines, AccessRow::PickerHeader).loading);
    assert!(find(&lines, AccessRow::PickerHeader).can_go_up);
    // loading alone adds no note line
    assert!(!kinds(&lines).contains(&AccessKind::PickerNote));
    assert_eq!(
        act(&mut ui, &w, AccessRow::PickerHeader, AccessAct::Up),
        Some(Ev::AccessPickerEntered {
            server: SRV.into(),
            path: "/".into()
        })
    );
    assert_eq!(
        act(&mut ui, &w, AccessRow::PickerHeader, AccessAct::Close),
        Some(Ev::AccessPickerClosed { server: SRV.into() })
    );
}

#[test]
fn using_the_folder_fills_the_path_and_closes_the_picker() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    open_picker(&mut w, &mut ui);
    let enter = act(
        &mut ui,
        &w,
        AccessRow::PickerChild("/r".into()),
        AccessAct::Enter,
    )
    .unwrap();
    w.send(enter);
    let closed = act(&mut ui, &w, AccessRow::PickerHeader, AccessAct::Use).unwrap();
    assert_eq!(closed, Ev::AccessPickerClosed { server: SRV.into() });
    w.send(closed);
    let lines = ui.lines(&w.view());
    assert_eq!(find(&lines, AccessRow::FormPath).text, "/r");
    assert!(!kinds(&lines).contains(&AccessKind::PickerHeader));
}

#[test]
fn a_failed_picker_search_shows_its_error() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    w.send(act(&mut ui, &w, AccessRow::FormPath, AccessAct::Browse).unwrap());
    w.drain_commands();
    respond(
        &mut w,
        AdminCall::Access(AccessAction::BrowseDirectories {
            database: "main".into(),
            query: "type:dir".into(),
        }),
        Err(AdminFailure::Unreachable),
    );
    let lines = ui.lines(&w.view());
    assert_eq!(
        find(&lines, AccessRow::PickerNote).error,
        "The Server could not be reached."
    );
}

#[test]
fn choosing_another_user_resets_the_form() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    act(
        &mut ui,
        &w,
        AccessRow::FormPath,
        AccessAct::Edited("/x".into()),
    );
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "sam".into(),
    });
    let lines = ui.lines(&w.view());
    assert_eq!(find(&lines, AccessRow::FormPath).text, "");
}

#[test]
fn an_answer_for_the_previous_user_leaves_the_new_users_form_alone() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    act(
        &mut ui,
        &w,
        AccessRow::FormPath,
        AccessAct::Edited("/ann".into()),
    );
    let submit = act(&mut ui, &w, AccessRow::FormTools, AccessAct::Submit).unwrap();
    w.send(submit);
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "sam".into(),
    });
    ui.lines(&w.view());
    act(
        &mut ui,
        &w,
        AccessRow::FormPath,
        AccessAct::Edited("/sam".into()),
    );
    ui.observe(&Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Access(AccessAction::AddRule {
            who: AccessPrincipal::User("ann".into()),
            rule: RuleSpec {
                database: "main".into(),
                path: Some("/ann".into()),
                effect: AccessEffect::Allow,
                permission: AccessPermission::Metadata,
            },
        }),
        result: Ok(AdminOutcome::Done),
    });
    let lines = ui.lines(&w.view());
    assert_eq!(find(&lines, AccessRow::FormPath).text, "/sam");
}

#[test]
fn a_refused_delete_keeps_the_rule_being_edited() {
    let mut w = window(Some("ann"));
    let mut ui = AccessUi::default();
    ui.lines(&w.view());
    act(&mut ui, &w, AccessRow::Rule(2), AccessAct::Edit);
    act(&mut ui, &w, AccessRow::Rule(2), AccessAct::Delete);
    let del = act(&mut ui, &w, AccessRow::Rule(2), AccessAct::Confirm).unwrap();
    w.send(del);
    respond(
        &mut w,
        AdminCall::Access(AccessAction::DeleteRule {
            who: AccessPrincipal::User("ann".into()),
            id: 2,
        }),
        Err(AdminFailure::Unreachable),
    );
    let lines = ui.lines(&w.view());
    assert!(find(&lines, AccessRow::FormTools).saves);
    assert_eq!(find(&lines, AccessRow::FormPath).text, "/r/x");
}

#[test]
fn a_deny_has_no_permission_to_choose() {
    let w = window(Some("ann"));
    let mut ui = AccessUi::default();
    let lines = ui.lines(&w.view());
    assert!(find(&lines, AccessRow::FormPermission).enabled);
    act(&mut ui, &w, AccessRow::FormEffect, AccessAct::Chosen(1));
    let lines = ui.lines(&w.view());
    assert!(!find(&lines, AccessRow::FormPermission).enabled);
}

/// Sends the form's reports, as the host does after every control.
fn report(ui: &mut AccessUi, w: &mut SettingsWindow) {
    for ev in ui.form_reports(&w.view()) {
        w.send(ev);
    }
    ui.settle_forms(&w.view());
}

#[test]
fn a_choice_alone_makes_a_new_rule_pending_and_an_added_rule_leaves_nothing() {
    let choices = [
        (AccessRow::FormEffect, 1),
        (AccessRow::FormPermission, 1),
        (AccessRow::FormDatabase, 1),
    ];
    for (row, choice) in choices {
        let mut w = window(Some("ann"));
        let mut ui = AccessUi::default();
        ui.lines(&w.view());
        report(&mut ui, &mut w);
        assert_eq!(w.view().footer.button, FooterButton::Close);
        act(&mut ui, &w, row.clone(), AccessAct::Chosen(choice));
        report(&mut ui, &mut w);
        assert_eq!(w.view().footer.button, FooterButton::Save, "{row:?}");

        let add = act(&mut ui, &w, AccessRow::FormTools, AccessAct::Submit).unwrap();
        w.send(add);
        let call = w
            .drain_commands()
            .into_iter()
            .find_map(|c| match c {
                SettingsWindowCommand::AdminRequest { action, .. } => Some(action.call()),
                _ => None,
            })
            .expect("the rule is added");
        let added = Ev::AdminResponded {
            server: SRV.into(),
            call,
            result: Ok(AdminOutcome::Done),
        };
        ui.observe(&added);
        w.send(added);
        report(&mut ui, &mut w);
        assert_eq!(w.view().footer.button, FooterButton::Close, "{row:?}");
    }
}
