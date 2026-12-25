//! What is pending in the Settings window, the footer button (Close / Save)
//! and the close question (spec `settings-save`, ADR-0019).

use crate::common;
use locate64_core::settings_window::{
    AccessAction, AccessEffect, AccessPermission, AccessRuleForm, AdminAction, AdminCall,
    AdminFailure, AdminOutcome, AdminServerView, CloseAnswer, DatabaseRowId, FieldId, FooterButton,
    ListedUser, MessageArg, NewUserForm, PasswordResetForm, Platform, RootRowId, Secret,
    ServerDatabase, ServerDatabaseAction as Db, ServerDatabaseForm, ServerDatabaseSpec,
    ServerDatabaseView, ServerFieldProblem, ServerGlobalExclusions, ServerRemapSuggestion,
    ServerRootSpec, SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, Theme,
};
use locate64_core::{Fingerprint, TransformPreset};

const DOC: &str = "[history]\nlimit = 50\n\n[databases.media]\n\n[[databases.media.roots]]\nscan_path = \"/data/media\"\n";

fn window() -> SettingsWindow {
    SettingsWindow::new(&common::portable_roots(DOC), Platform::default()).unwrap()
}

fn media(w: &SettingsWindow) -> DatabaseRowId {
    w.view().databases[0].id
}

fn type_name(w: &mut SettingsWindow, to: &str) {
    let field = FieldId::DatabaseName(media(w));
    w.send(Ev::FieldEdited {
        field,
        value: to.into(),
    });
}

fn commit_name(w: &mut SettingsWindow) {
    let field = FieldId::DatabaseName(media(w));
    w.send(Ev::FieldCommitted { field });
}

/// Answers every write as made.
fn written(w: &mut SettingsWindow, cmds: &[Cmd]) {
    for c in cmds {
        if let Cmd::WriteConfig { id, .. } = c {
            w.send(Ev::ConfigWritten { id: *id });
        }
    }
}

fn button(w: &SettingsWindow) -> FooterButton {
    w.view().footer.button
}

#[test]
fn typing_makes_the_footer_save_and_committing_makes_it_close() {
    let mut w = window();
    assert_eq!(button(&w), FooterButton::Close);
    type_name(&mut w, "movies");
    assert_eq!(button(&w), FooterButton::Save);
    commit_name(&mut w);
    assert_eq!(button(&w), FooterButton::Close);
    w.send(Ev::HistoryLimitEdited("60".into()));
    assert_eq!(button(&w), FooterButton::Save);
    w.send(Ev::HistoryLimitEdited("50".into()));
    assert_eq!(button(&w), FooterButton::Close, "the value it has");
}

#[test]
fn an_invalid_commit_stays_save() {
    let mut w = window();
    type_name(&mut w, "bad name");
    commit_name(&mut w);
    assert!(w.view().databases[0].error.is_some());
    assert_eq!(button(&w), FooterButton::Save);
    let mut w = window();
    w.send(Ev::HistoryLimitEdited("abc".into()));
    w.send(Ev::HistoryLimitCommitted);
    assert_eq!(button(&w), FooterButton::Save);
}

#[test]
fn a_root_added_and_not_typed_in_is_not_pending() {
    let mut w = window();
    let database = media(&w);
    w.send(Ev::AddRoot { database });
    assert_eq!(button(&w), FooterButton::Close);
    w.send(Ev::AddDatabase);
    assert_eq!(button(&w), FooterButton::Close);
}

#[test]
fn the_footer_with_nothing_pending_closes() {
    let mut w = window();
    w.send(Ev::FooterPressed);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
}

#[test]
fn the_footer_writes_a_typed_field_and_closes_once_it_is_written() {
    let mut w = window();
    type_name(&mut w, "movies");
    w.send(Ev::HistoryLimitEdited("60".into()));
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    let [Cmd::WriteConfig { text, .. }] = cmds.as_slice() else {
        panic!("{cmds:?}")
    };
    assert!(text.contains("[databases.movies]") && text.contains("limit = 60"));
    assert_eq!(
        w.view().footer.saving.map(|m| m.id),
        Some("settings-footer-saving")
    );
    written(&mut w, &cmds);
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn an_invalid_field_keeps_the_window_open_with_its_error() {
    let mut w = window();
    type_name(&mut w, "bad name");
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    let v = w.view();
    assert!(v.databases[0].error.is_some());
    assert_eq!(v.footer.saving, None);
    assert_eq!(v.footer.button, FooterButton::Save);
}

#[test]
fn a_close_request_with_nothing_pending_closes() {
    let mut w = window();
    w.send(Ev::CloseRequested);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
}

/// A window with a name and a History limit typed, asked to close.
fn asked() -> SettingsWindow {
    let mut w = window();
    type_name(&mut w, "movies");
    w.send(Ev::HistoryLimitEdited("60".into()));
    w.send(Ev::CloseRequested);
    assert!(w.drain_commands().is_empty());
    w
}

fn answer(w: &mut SettingsWindow, answer: CloseAnswer) {
    w.send(Ev::CloseQuestionAnswered { answer });
}

#[test]
fn a_close_request_with_something_pending_asks_and_lists_it() {
    let question = asked().view().close_question.unwrap();
    assert_eq!(question.question.id, "settings-close-question");
    let ids: Vec<&str> = question.pending.iter().map(|m| m.id).collect();
    assert_eq!(
        ids,
        [
            "settings-pending-database",
            "settings-pending-history-limit"
        ]
    );
    assert_eq!(
        question.pending[0].args,
        [("name", MessageArg::Text("media".into()))]
    );
}

#[test]
fn keep_editing_stays_with_what_was_typed() {
    let mut w = asked();
    answer(&mut w, CloseAnswer::KeepEditing);
    assert!(w.drain_commands().is_empty());
    assert_eq!(w.view().close_question, None);
    assert_eq!(w.view().databases[0].name, "movies");
    assert_eq!(button(&w), FooterButton::Save);
}

#[test]
fn discard_drops_what_was_typed_writes_nothing_and_closes() {
    let mut w = asked();
    answer(&mut w, CloseAnswer::Discard);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
    assert_eq!(w.view().databases[0].name, "media");
    assert_eq!(w.view().history.limit, 50);
    assert_eq!(w.view().history.limit_error, None);
    // a refused edit goes too
    let mut w = window();
    type_name(&mut w, "bad name");
    commit_name(&mut w);
    w.send(Ev::CloseRequested);
    answer(&mut w, CloseAnswer::Discard);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
    assert_eq!(w.view().databases[0].name, "media");
}

#[test]
fn save_in_the_close_question_does_what_the_footer_does() {
    let mut w = asked();
    answer(&mut w, CloseAnswer::Save);
    let cmds = w.drain_commands();
    let mut footer = window();
    type_name(&mut footer, "movies");
    footer.send(Ev::HistoryLimitEdited("60".into()));
    footer.send(Ev::FooterPressed);
    assert_eq!(cmds, footer.drain_commands());
    written(&mut w, &cmds);
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

const SRV: &str = "http://srv.test";

/// A window that administers a Server, its Database `notes` listed and the
/// User ann's rules selected.
fn admin_window() -> SettingsWindow {
    admin_window_with("")
}

/// The same, with more lines in the Server's table.
fn admin_window_with(server: &str) -> SettingsWindow {
    let doc = format!(
        "[history]\nlimit = 50\n[servers.\"{SRV}\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n{server}"
    );
    let mut w = SettingsWindow::new(
        &doc,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    respond(
        &mut w,
        AdminCall::Databases(Db::List),
        Ok(AdminOutcome::ServerDatabases(vec![ServerDatabase {
            spec: spec("notes"),
            managed_by: None,
            schedule_managed_by: None,
            remap_suggestions: vec![],
        }])),
    );
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    w.drain_commands();
    w
}

fn spec(name: &str) -> ServerDatabaseSpec {
    ServerDatabaseSpec {
        name: name.into(),
        transform: None,
        one_filesystem: true,
        schedule: None,
        roots: vec![ServerRootSpec {
            scan_path: if name.is_empty() { "" } else { "/scan" }.into(),
            published_path: String::new(),
            exclude: vec![],
            global_exclude: true,
        }],
    }
}

fn respond(w: &mut SettingsWindow, call: AdminCall, result: Result<AdminOutcome, AdminFailure>) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call,
        result,
    });
}

fn database_form(w: &mut SettingsWindow, name: &str) {
    w.send(Ev::ServerDatabaseFormEdited {
        server: SRV.into(),
        form: Some(ServerDatabaseForm {
            replaces: false,
            spec: spec(name),
        }),
    });
}

fn rule_form(w: &mut SettingsWindow, path: &str) {
    w.send(Ev::AccessRuleFormEdited {
        server: SRV.into(),
        form: Some(AccessRuleForm {
            id: None,
            database: "notes".into(),
            path: path.into(),
            effect: AccessEffect::Allow,
            permission: AccessPermission::Metadata,
        }),
    });
}

fn calls(cmds: &[Cmd]) -> Vec<AdminAction> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::AdminRequest { action, .. } => Some(action.clone()),
            _ => None,
        })
        .collect()
}

fn server(w: &SettingsWindow) -> AdminServerView {
    w.view().admin.unwrap().servers.remove(0)
}

#[test]
fn an_open_empty_form_is_not_pending_and_one_with_content_is() {
    let mut w = admin_window();
    database_form(&mut w, "");
    rule_form(&mut w, "  ");
    assert_eq!(button(&w), FooterButton::Close);
    database_form(&mut w, "films");
    assert_eq!(button(&w), FooterButton::Save);
    database_form(&mut w, "");
    rule_form(&mut w, "/a");
    assert_eq!(button(&w), FooterButton::Save);
    w.send(Ev::AccessRuleFormEdited {
        server: SRV.into(),
        form: None,
    });
    assert_eq!(button(&w), FooterButton::Close);
}

#[test]
fn an_edit_form_is_pending_once_it_differs_from_what_is_listed() {
    let mut w = admin_window();
    let edit = |w: &mut SettingsWindow, schedule: Option<&str>| {
        let mut spec = spec("notes");
        spec.schedule = schedule.map(String::from);
        w.send(Ev::ServerDatabaseFormEdited {
            server: SRV.into(),
            form: Some(ServerDatabaseForm {
                replaces: true,
                spec,
            }),
        });
    };
    edit(&mut w, None);
    assert_eq!(button(&w), FooterButton::Close);
    edit(&mut w, Some("every 6h"));
    assert_eq!(button(&w), FooterButton::Save);
}

#[test]
fn the_footer_submits_a_form_and_closes_only_once_the_server_answers() {
    let mut w = admin_window();
    database_form(&mut w, "films");
    rule_form(&mut w, "/a");
    w.send(Ev::FooterPressed);
    let sent = calls(&w.drain_commands());
    let [AdminAction::Databases(create), AdminAction::Access(add)] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert!(matches!(create, Db::Create(s) if s.name == "films"));
    assert!(matches!(add, AccessAction::AddRule { .. }));
    respond(
        &mut w,
        AdminCall::Databases(create.clone()),
        Ok(AdminOutcome::Done),
    );
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    respond(
        &mut w,
        AdminCall::Access(add.clone()),
        Ok(AdminOutcome::Done),
    );
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn a_refused_form_keeps_the_window_open_while_a_config_field_is_written() {
    let mut w = admin_window();
    database_form(&mut w, "films");
    w.send(Ev::HistoryLimitEdited("60".into()));
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    assert!(
        matches!(&cmds[..], [_, Cmd::WriteConfig { text, .. }] if text.contains("limit = 60")),
        "{cmds:?}"
    );
    written(&mut w, &cmds);
    let sent = calls(&cmds);
    let [AdminAction::Databases(create)] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    respond(
        &mut w,
        AdminCall::Databases(create.clone()),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "name".into(),
            problem: "taken".into(),
        }])),
    );
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    let databases = server(&w).databases;
    assert_eq!(databases.field_errors.len(), 1);
    assert_eq!(databases.form.unwrap().spec.name, "films");
    assert_eq!(button(&w), FooterButton::Save);
    assert_eq!(w.view().footer.saving, None);
}

#[test]
fn a_failed_or_unauthorized_answer_keeps_the_window_open() {
    for failure in [AdminFailure::Unreachable, AdminFailure::NotSignedIn] {
        let mut w = admin_window();
        rule_form(&mut w, "/a");
        w.send(Ev::FooterPressed);
        let sent = calls(&w.drain_commands());
        let [AdminAction::Access(add)] = sent.as_slice() else {
            panic!("{sent:?}")
        };
        respond(&mut w, AdminCall::Access(add.clone()), Err(failure));
        assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
        assert_eq!(w.view().footer.saving, None);
    }
}

#[test]
fn a_form_refused_before_it_is_sent_keeps_the_window_open() {
    let mut w = admin_window();
    rule_form(&mut w, "relative");
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    assert_eq!(
        server(&w).access.error.map(|m| m.id),
        Some("settings-access-error-path")
    );
}

#[test]
fn a_form_already_sent_is_not_sent_again() {
    let mut w = admin_window();
    database_form(&mut w, "films");
    w.send(Ev::ServerDatabaseCreated {
        server: SRV.into(),
        spec: spec("films"),
    });
    let sent = calls(&w.drain_commands());
    let [AdminAction::Databases(create)] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    respond(
        &mut w,
        AdminCall::Databases(create.clone()),
        Ok(AdminOutcome::Done),
    );
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn saving_closes_the_empty_forms_and_discard_closes_the_others_sending_nothing() {
    let mut w = admin_window();
    database_form(&mut w, "");
    type_server_exclusion(&mut w, "   ");
    w.send(Ev::HistoryLimitEdited("abc".into()));
    w.send(Ev::FooterPressed);
    assert_eq!(server(&w).databases.form, None);

    let mut w = admin_window();
    database_form(&mut w, "films");
    rule_form(&mut w, "/a");
    type_server_exclusion(&mut w, "*.tmp");
    w.send(Ev::CloseRequested);
    assert_eq!(w.view().close_question.unwrap().pending.len(), 3);
    answer(&mut w, CloseAnswer::Discard);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
    let server = server(&w);
    assert_eq!(server.databases.form, None);
    assert_eq!(server.access.form, None);
    assert_eq!(server.databases.global_exclusions.block.add_text, "");
}

fn type_server_exclusion(w: &mut SettingsWindow, text: &str) {
    w.send(Ev::ServerGlobalExcludeTextEdited {
        server: SRV.into(),
        text: text.into(),
    });
}

#[test]
fn a_typed_global_exclusion_and_remap_rule_are_pending_and_saved() {
    let mut w = admin_window();
    w.send(Ev::GlobalExcludeTextEdited {
        text: "*.tmp".into(),
    });
    w.send(Ev::RemapNewRuleEdited {
        server: SRV.into(),
        from: "/pub".into(),
        to: String::new(),
    });
    assert_eq!(button(&w), FooterButton::Save);
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    written(&mut w, &cmds);
    // the rule has no target: its row keeps what was typed
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(w.view().global_exclusions.add_text, "");
    w.send(Ev::RemapNewRuleEdited {
        server: SRV.into(),
        from: "/pub".into(),
        to: "/mnt/pub".into(),
    });
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    written(&mut w, &cmds);
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn a_change_that_could_not_be_written_stays_pending_and_discard_gives_it_up() {
    let mut w = window();
    w.send(Ev::ThemeChosen(Theme::Dark));
    let cmds = w.drain_commands();
    let Some(Cmd::WriteConfig { id, .. }) =
        cmds.iter().find(|c| matches!(c, Cmd::WriteConfig { .. }))
    else {
        panic!("{cmds:?}")
    };
    w.send(Ev::ConfigWriteFailed { id: *id });
    assert_eq!(button(&w), FooterButton::Save);
    // Save tries again
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    let [Cmd::WriteConfig { id, text, .. }] = cmds.as_slice() else {
        panic!("{cmds:?}")
    };
    assert!(text.contains("dark"), "{text}");
    w.send(Ev::ConfigWriteFailed { id: *id });
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    w.send(Ev::CloseRequested);
    answer(&mut w, CloseAnswer::Discard);
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(button(&w), FooterButton::Close);
}

fn web_window() -> SettingsWindow {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            ..Platform::default()
        },
    )
    .unwrap();
    w.drain_commands();
    w
}

/// The web has no config file: nothing answers a `WriteConfig`.
fn closes_without_a_write(cmds: &[Cmd]) {
    assert!(
        !cmds.iter().any(|c| matches!(c, Cmd::WriteConfig { .. })),
        "{cmds:?}"
    );
    assert!(cmds.contains(&Cmd::CloseWindow), "{cmds:?}");
}

#[test]
fn on_the_web_a_theme_change_does_not_hold_up_closing() {
    let mut w = web_window();
    w.send(Ev::ThemeChosen(Theme::Dark));
    w.drain_commands();
    w.send(Ev::CloseRequested);
    closes_without_a_write(&w.drain_commands());
}

#[test]
fn on_the_web_the_footer_stores_a_typed_limit_and_closes() {
    let mut w = web_window();
    w.send(Ev::HistoryLimitEdited("60".into()));
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::StorePreferences(p) if format!("{p:?}").contains("60"))),
        "{cmds:?}"
    );
    closes_without_a_write(&cmds);
}

#[test]
fn a_server_that_never_answers_does_not_lock_the_window() {
    let mut w = admin_window();
    database_form(&mut w, "films");
    w.send(Ev::FooterPressed);
    w.drain_commands();
    w.send(Ev::CloseRequested);
    assert!(w.drain_commands().is_empty());
    let v = w.view();
    assert_eq!(v.footer.saving, None);
    assert_eq!(v.close_question.unwrap().pending.len(), 1);
    answer(&mut w, CloseAnswer::Discard);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
}

#[test]
fn a_second_close_request_does_not_wait_for_a_write_that_is_not_answered() {
    let mut w = window();
    type_name(&mut w, "movies");
    w.send(Ev::FooterPressed);
    w.drain_commands();
    w.send(Ev::CloseRequested);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);

    // the first request with nothing pending waits, the second does not
    let mut w = window();
    w.send(Ev::ThemeChosen(Theme::Dark));
    w.drain_commands();
    w.send(Ev::CloseRequested);
    assert!(w.drain_commands().is_empty());
    w.send(Ev::CloseRequested);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
}

#[test]
fn a_close_request_while_saving_asks_about_what_is_still_pending() {
    let mut w = window();
    type_name(&mut w, "movies");
    w.send(Ev::HistoryLimitEdited("abc".into()));
    w.send(Ev::FooterPressed);
    w.drain_commands();
    w.send(Ev::CloseRequested);
    assert!(w.drain_commands().is_empty());
    assert!(w.view().close_question.is_some());
}

fn root(w: &SettingsWindow) -> RootRowId {
    w.view().databases[0].roots[0].id
}

fn type_exclusion(w: &mut SettingsWindow, text: &str) {
    let root = root(w);
    w.send(Ev::ExcludeTextEdited {
        root,
        text: text.into(),
    });
}

#[test]
fn a_pattern_typed_in_a_roots_add_field_is_pending() {
    let mut w = window();
    type_exclusion(&mut w, "*.tmp");
    assert_eq!(button(&w), FooterButton::Save);
    assert_eq!(w.view().databases[0].roots[0].add_text, "*.tmp");
    type_exclusion(&mut w, " ");
    assert_eq!(button(&w), FooterButton::Close);

    type_exclusion(&mut w, "*.tmp");
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    let [Cmd::WriteConfig { text, .. }] = cmds.as_slice() else {
        panic!("{cmds:?}")
    };
    assert!(text.contains("*.tmp"), "{text}");
    assert_eq!(w.view().databases[0].roots[0].add_text, "");
    written(&mut w, &cmds);
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));

    let mut w = window();
    type_exclusion(&mut w, "*.tmp");
    w.send(Ev::CloseRequested);
    answer(&mut w, CloseAnswer::Discard);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
    assert_eq!(w.view().databases[0].roots[0].add_text, "");
}

#[test]
fn the_add_button_empties_the_roots_add_field() {
    let mut w = window();
    type_exclusion(&mut w, "*.tmp");
    let root = root(&w);
    w.send(Ev::ExcludeAdded {
        root,
        glob: "*.tmp".into(),
    });
    assert_eq!(w.view().databases[0].roots[0].add_text, "");
}

const RULES: &str = "[servers.\"http://srv.test\"]\nusername = \"a\"\nremap = [{ from = \"/pub\", to = \"/mnt/pub\" }, { from = \"/b\", to = \"/mnt/b\" }]\n";

fn remap_window() -> SettingsWindow {
    let mut w = SettingsWindow::new(RULES, Platform::default()).unwrap();
    w.drain_commands();
    w
}

fn type_rule(w: &mut SettingsWindow, index: usize, from: &str, to: &str) {
    w.send(Ev::RemapRuleTyped {
        server: SRV.into(),
        index,
        from: from.into(),
        to: to.into(),
    });
}

fn rule_texts(w: &SettingsWindow, index: usize) -> (String, Option<String>) {
    let rule = w.view().remap.servers[0].rules[index].clone();
    (rule.to, rule.typed.map(|t| t.to))
}

#[test]
fn an_edit_typed_into_a_remap_rule_is_pending_until_committed() {
    let mut w = remap_window();
    type_rule(&mut w, 0, "/pub", "/media/pub");
    assert_eq!(button(&w), FooterButton::Save);
    assert_eq!(
        rule_texts(&w, 0),
        ("/mnt/pub".into(), Some("/media/pub".into()))
    );
    type_rule(&mut w, 0, "/pub", "/mnt/pub");
    assert_eq!(button(&w), FooterButton::Close, "the rule as it is");

    type_rule(&mut w, 0, "/pub", "/media/pub");
    w.send(Ev::RemapRuleEdited {
        server: SRV.into(),
        index: 0,
        from: "/pub".into(),
        to: "/media/pub".into(),
    });
    assert_eq!(button(&w), FooterButton::Close);
    assert_eq!(rule_texts(&w, 0), ("/media/pub".into(), None));
}

#[test]
fn a_refused_remap_edit_stays_pending_and_follows_its_rule() {
    let mut w = remap_window();
    w.send(Ev::RemapRuleEdited {
        server: SRV.into(),
        index: 0,
        from: "/pub".into(),
        to: String::new(),
    });
    assert_eq!(button(&w), FooterButton::Save);
    w.send(Ev::RemapRuleMoved {
        server: SRV.into(),
        index: 0,
        to_index: 1,
    });
    assert_eq!(rule_texts(&w, 0).1, None);
    assert_eq!(rule_texts(&w, 1), ("/mnt/pub".into(), Some(String::new())));
    w.send(Ev::RemapRuleRemoved {
        server: SRV.into(),
        index: 1,
    });
    assert_eq!(button(&w), FooterButton::Close);
}

#[test]
fn the_footer_saves_typed_remap_edits_and_keeps_the_error_of_a_refused_one() {
    let mut w = remap_window();
    type_rule(&mut w, 0, "/pub", "");
    type_rule(&mut w, 1, "/b", "/media/b");
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    let Some(Cmd::WriteConfig { text, .. }) =
        cmds.iter().find(|c| matches!(c, Cmd::WriteConfig { .. }))
    else {
        panic!("{cmds:?}")
    };
    assert!(text.contains("/media/b"), "{text}");
    written(&mut w, &cmds);
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    let server = w.view().remap.servers.remove(0);
    assert!(server.error.is_some());
    assert_eq!(server.error_row, Some(0));

    w.send(Ev::CloseRequested);
    answer(&mut w, CloseAnswer::Discard);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
    assert_eq!(rule_texts(&w, 0).1, None);
}

#[test]
fn a_refused_transform_id_on_a_new_database_is_not_dropped_unasked() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    let database = w.view().databases[1].id;
    w.send(Ev::TransformChosen {
        database,
        choice: TransformPreset::Custom,
    });
    assert_eq!(button(&w), FooterButton::Save);
    w.send(Ev::FieldEdited {
        field: FieldId::TransformId(database),
        value: "no such id".into(),
    });
    w.send(Ev::FieldCommitted {
        field: FieldId::TransformId(database),
    });
    w.drain_commands();
    assert_eq!(button(&w), FooterButton::Save);
}

#[test]
fn a_form_reported_again_unchanged_is_not_sent_twice() {
    let mut w = admin_window();
    database_form(&mut w, "films");
    rule_form(&mut w, "/a");
    w.send(Ev::FooterPressed);
    let sent = calls(&w.drain_commands());
    database_form(&mut w, "films");
    rule_form(&mut w, "/a");
    // asked and saved again: still the same calls, waited for and not repeated
    w.send(Ev::CloseRequested);
    answer(&mut w, CloseAnswer::Save);
    assert!(w.drain_commands().is_empty());
    for action in sent {
        respond(&mut w, action.call(), Ok(AdminOutcome::Done));
    }
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn an_exclusion_typed_before_the_server_told_its_list_says_why_it_is_not_saved() {
    let mut w = admin_window();
    type_server_exclusion(&mut w, "*.tmp");
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    let error = server(&w).databases.global_exclusions.block.error;
    assert_eq!(
        error.map(|m| m.id),
        Some("settings-global-exclusions-not-loaded")
    );
    respond(
        &mut w,
        AdminCall::Databases(Db::GetExclude),
        Ok(AdminOutcome::ServerExclusions(ServerGlobalExclusions {
            patterns: vec![],
            managed_by: None,
        })),
    );
    assert_eq!(server(&w).databases.global_exclusions.block.error, None);
}

#[test]
fn a_second_close_request_still_waits_for_a_write_that_deletes_an_index() {
    let mut w = window();
    let database = media(&w);
    w.send(Ev::RemoveDatabaseRequested { database });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let cmds = w.drain_commands();
    w.send(Ev::CloseRequested);
    w.send(Ev::CloseRequested);
    assert!(w.drain_commands().is_empty());
    written(&mut w, &cmds);
    assert_eq!(
        w.drain_commands(),
        [
            Cmd::DeleteIndex {
                database: "media".into()
            },
            Cmd::CloseWindow
        ]
    );
}

fn server_list(patterns: &[&str]) -> Result<AdminOutcome, AdminFailure> {
    Ok(AdminOutcome::ServerExclusions(ServerGlobalExclusions {
        patterns: patterns.iter().map(|p| p.to_string()).collect(),
        managed_by: None,
    }))
}

#[test]
fn a_global_exclusion_typed_while_another_is_being_saved_is_sent_after_it() {
    let mut w = admin_window();
    respond(
        &mut w,
        AdminCall::Databases(Db::GetExclude),
        server_list(&[]),
    );
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "a".into(),
    });
    let first = calls(&w.drain_commands()).remove(0);
    type_server_exclusion(&mut w, "b");
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    assert!(w.view().footer.saving.is_some());

    respond(&mut w, first.call(), server_list(&["a"]));
    let cmds = w.drain_commands();
    assert!(!cmds.contains(&Cmd::CloseWindow), "{cmds:?}");
    let second = calls(&cmds).remove(0);
    assert_eq!(
        second,
        AdminAction::Databases(Db::SetExclude(vec!["a".into(), "b".into()]))
    );
    respond(&mut w, second.call(), server_list(&["a", "b"]));
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn a_typed_remap_edit_does_not_come_back_with_a_rule_the_file_had_changed() {
    let mut w = remap_window();
    type_rule(&mut w, 0, "/pub", "/half");
    w.send(Ev::ConfigReloaded {
        text: RULES.replace("/mnt/pub", "/elsewhere"),
    });
    assert_eq!(button(&w), FooterButton::Close);
    w.send(Ev::ConfigReloaded { text: RULES.into() });
    assert_eq!(button(&w), FooterButton::Close);
    assert_eq!(rule_texts(&w, 0).1, None);
}

#[test]
fn typing_a_rule_back_takes_the_reason_of_its_refused_edit_along() {
    let mut w = remap_window();
    let refuse = |w: &mut SettingsWindow| {
        w.send(Ev::RemapRuleEdited {
            server: SRV.into(),
            index: 0,
            from: "/pub".into(),
            to: String::new(),
        })
    };
    refuse(&mut w);
    // another rule's fields say nothing about it
    type_rule(&mut w, 1, "/b", "/mnt/b");
    assert!(w.view().remap.servers[0].error.is_some());
    type_rule(&mut w, 0, "/pub", "/mnt/pub");
    assert_eq!(w.view().remap.servers[0].error, None);
    assert_eq!(w.view().remap.servers[0].error_row, None);
}

// The suggested Remap rules editor of a Server Database.

fn suggestion(from: &str, to: &str) -> ServerRemapSuggestion {
    ServerRemapSuggestion {
        from: from.into(),
        to: to.into(),
    }
}

/// The Server lists `notes` and `films`, each with one suggested Remap rule.
fn list_remap(w: &mut SettingsWindow, names: &[&str]) {
    let databases = names
        .iter()
        .map(|name| ServerDatabase {
            spec: spec(name),
            managed_by: None,
            schedule_managed_by: None,
            remap_suggestions: vec![suggestion("/srv", "/mnt")],
        })
        .collect();
    respond(
        w,
        AdminCall::Databases(Db::List),
        Ok(AdminOutcome::ServerDatabases(databases)),
    );
}

fn suggestion_window() -> SettingsWindow {
    let mut w = admin_window();
    list_remap(&mut w, &["notes", "films"]);
    w.drain_commands();
    w
}

fn edit_remap(w: &mut SettingsWindow, database: &str, rules: &[(&str, &str)]) {
    w.send(Ev::ServerRemapSuggestionsEdited {
        server: SRV.into(),
        database: database.into(),
        rules: Some(rules.iter().map(|(f, t)| suggestion(f, t)).collect()),
    });
}

fn draft(w: &SettingsWindow, database: &str) -> Option<Vec<ServerRemapSuggestion>> {
    server(w)
        .databases
        .databases
        .into_iter()
        .find(|d| d.spec.name == database)?
        .remap_draft
}

#[test]
fn edited_suggested_remap_rules_are_pending_and_listed_in_the_close_question() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", &[("/srv", "/media")]);
    assert_eq!(button(&w), FooterButton::Save);
    assert_eq!(draft(&w, "notes"), Some(vec![suggestion("/srv", "/media")]));
    w.send(Ev::CloseRequested);
    let lines = w.view().close_question.unwrap().pending;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].id, "settings-pending-remap-suggestions");
    assert_eq!(
        lines[0].args,
        [
            ("database", MessageArg::Text("notes".into())),
            ("server", MessageArg::Text(SRV.into())),
        ]
    );
}

#[test]
fn the_stored_suggested_rules_or_a_cancel_are_not_pending() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", &[("/srv", "/media")]);
    edit_remap(&mut w, "notes", &[("/srv", "/mnt")]);
    assert_eq!(button(&w), FooterButton::Close);
    assert_eq!(draft(&w, "notes"), None);
    edit_remap(&mut w, "notes", &[("/srv", "/media")]);
    w.send(Ev::ServerRemapSuggestionsEdited {
        server: SRV.into(),
        database: "notes".into(),
        rules: None,
    });
    assert_eq!(button(&w), FooterButton::Close);
    // a rule added and not typed in is an empty form
    edit_remap(&mut w, "notes", &[("/srv", "/mnt"), ("", " ")]);
    assert_eq!(button(&w), FooterButton::Close);
    assert!(draft(&w, "notes").is_some(), "the editor keeps its row");
    w.send(Ev::FooterPressed);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
}

fn set_remap(database: &str, rules: &[(&str, &str)]) -> Db {
    Db::SetRemapSuggestions {
        name: database.into(),
        rules: rules.iter().map(|(f, t)| suggestion(f, t)).collect(),
    }
}

fn save_button(w: &mut SettingsWindow, database: &str, rules: &[(&str, &str)]) {
    w.send(Ev::ServerRemapSuggestionsSet {
        server: SRV.into(),
        database: database.into(),
        rules: rules.iter().map(|(f, t)| suggestion(f, t)).collect(),
    });
}

const EDITED: &[(&str, &str)] = &[("/srv", "/media")];

/// The footer's Save pressed with the rules of `notes` edited.
fn submitted() -> SettingsWindow {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", EDITED);
    w.send(Ev::FooterPressed);
    assert_eq!(
        calls(&w.drain_commands()),
        [AdminAction::Databases(set_remap("notes", EDITED))]
    );
    w
}

fn answer_set(w: &mut SettingsWindow, result: Result<AdminOutcome, AdminFailure>) {
    respond(w, AdminCall::Databases(set_remap("notes", EDITED)), result);
}

fn stored(w: &SettingsWindow, database: &str) -> Vec<ServerRemapSuggestion> {
    server(w)
        .databases
        .databases
        .into_iter()
        .find(|d| d.spec.name == database)
        .unwrap()
        .remap_suggestions
}

#[test]
fn the_footer_sends_the_suggested_rules_once_and_closes_after_the_answer() {
    let mut w = submitted();
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    answer_set(&mut w, Ok(AdminOutcome::Done));
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(draft(&w, "notes"), None);
    assert_eq!(stored(&w, "notes"), [suggestion("/srv", "/media")]);
}

#[test]
fn the_editors_own_save_pressed_twice_is_sent_once_and_the_footer_waits_for_it() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", EDITED);
    save_button(&mut w, "notes", EDITED);
    save_button(&mut w, "notes", EDITED);
    assert_eq!(calls(&w.drain_commands()).len(), 1);
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    answer_set(&mut w, Ok(AdminOutcome::Done));
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn a_refusal_keeps_the_edited_rules_the_error_and_the_window() {
    let problem = ServerFieldProblem {
        field: "rules[0].to".into(),
        problem: "no".into(),
    };
    let mut w = submitted();
    answer_set(&mut w, Ok(AdminOutcome::Rejected(vec![problem])));
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(db(&w, "notes").remap_problems, [of_rule("/srv")]);
    assert_eq!(draft(&w, "notes"), Some(vec![suggestion("/srv", "/media")]));
    assert_eq!(button(&w), FooterButton::Save);
    // and it can be sent again
    w.send(Ev::FooterPressed);
    assert_eq!(calls(&w.drain_commands()).len(), 1);
}

#[test]
fn a_suggested_rule_without_a_target_is_not_sent() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", &[("/srv", "")]);
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    assert_eq!(refusal(&w, "notes"), Some("settings-databases-error-remap"));
    assert_eq!(button(&w), FooterButton::Save);
}

#[test]
fn discard_drops_the_edited_rules() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", EDITED);
    edit_remap(&mut w, "films", &[]);
    w.send(Ev::CloseRequested);
    assert_eq!(w.view().close_question.unwrap().pending.len(), 2);
    answer(&mut w, CloseAnswer::Discard);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
    assert_eq!(draft(&w, "notes"), None);
    assert_eq!(draft(&w, "films"), None);
}

#[test]
fn a_server_that_goes_away_keeps_the_window_open_with_the_edited_rules() {
    let mut w = submitted();
    answer_set(&mut w, Err(AdminFailure::Unreachable));
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert!(draft(&w, "notes").is_some());
    assert_eq!(button(&w), FooterButton::Save);
    // signed out: the edited rules went with the Server's state
    let mut w = submitted();
    answer_set(&mut w, Err(AdminFailure::NotSignedIn));
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(button(&w), FooterButton::Close);
}

#[test]
fn rules_typed_back_while_others_are_on_their_way_are_still_pending() {
    let mut w = submitted();
    edit_remap(&mut w, "notes", &[("/srv", "/mnt")]);
    answer_set(&mut w, Ok(AdminOutcome::Done));
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(draft(&w, "notes"), Some(vec![suggestion("/srv", "/mnt")]));
    assert_eq!(button(&w), FooterButton::Save);
    // refused instead, what is typed is what is stored
    let mut w = submitted();
    edit_remap(&mut w, "notes", &[("/srv", "/mnt")]);
    answer_set(&mut w, Err(AdminFailure::Unreachable));
    assert_eq!(draft(&w, "notes"), None);
}

#[test]
fn a_database_that_is_gone_takes_its_edited_rules_along() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", EDITED);
    list_remap(&mut w, &["films"]);
    assert_eq!(button(&w), FooterButton::Close);
    list_remap(&mut w, &["notes", "films"]);
    assert_eq!(draft(&w, "notes"), None);
}

#[test]
fn edited_rules_stay_when_the_stored_ones_change_underneath() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", EDITED);
    // a rule added and not typed in stays with what the rules are now
    edit_remap(&mut w, "films", &[("/srv", "/mnt"), ("", "")]);
    let changed = ["notes", "films"].map(|name| ServerDatabase {
        spec: spec(name),
        managed_by: None,
        schedule_managed_by: None,
        remap_suggestions: vec![suggestion("/other", "/o")],
    });
    respond(
        &mut w,
        AdminCall::Databases(Db::List),
        Ok(AdminOutcome::ServerDatabases(changed.into())),
    );
    // theirs took the place of the rule the user changed: both stay
    let merged = [("/srv", "/media"), ("/other", "/o")];
    assert_eq!(
        draft(&w, "notes"),
        Some(merged.map(|(f, t)| suggestion(f, t)).into())
    );
    assert_eq!(
        draft(&w, "films"),
        Some(vec![suggestion("/other", "/o"), suggestion("", "")])
    );
    edit_remap(&mut w, "notes", &[("/other", "/o")]);
    assert_eq!(button(&w), FooterButton::Close);
}

#[test]
fn a_changed_certificate_lets_the_edited_rules_be_sent_again() {
    let pin = |byte: &str| Fingerprint::parse(&byte.repeat(32)).unwrap();
    let mut w = admin_window_with(&format!("tls_fingerprint = \"{}\"\n", pin("aa")));
    list_remap(&mut w, &["notes"]);
    edit_remap(&mut w, "notes", EDITED);
    w.send(Ev::FooterPressed);
    w.drain_commands();
    w.send(Ev::CertificateChanged {
        url: SRV.into(),
        pinned: pin("aa"),
        presented: pin("bb"),
    });
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(button(&w), FooterButton::Save);
    w.send(Ev::FooterPressed);
    assert_eq!(calls(&w.drain_commands()).len(), 1);
}

#[test]
fn the_saved_mark_of_suggested_rules_goes_when_they_are_edited_again() {
    let mut w = suggestion_window();
    let id = format!("server-remap\n{SRV}\nnotes");
    edit_remap(&mut w, "notes", EDITED);
    save_button(&mut w, "notes", EDITED);
    answer_set(&mut w, Ok(AdminOutcome::Done));
    assert!(w.view().marks.contains_key(&id));
    edit_remap(&mut w, "notes", &[("/srv", "/other")]);
    assert!(!w.view().marks.contains_key(&id));
}

#[test]
fn suggested_rules_sent_before_the_window_was_closed_can_be_sent_again() {
    let mut w = suggestion_window();
    save_button(&mut w, "notes", EDITED);
    w.send(Ev::SettingsClosed);
    w.drain_commands();
    save_button(&mut w, "notes", EDITED);
    assert_eq!(calls(&w.drain_commands()).len(), 1);
}

fn db(w: &SettingsWindow, name: &str) -> ServerDatabaseView {
    server(w)
        .databases
        .databases
        .into_iter()
        .find(|d| d.spec.name == name)
        .unwrap()
}

fn refusal(w: &SettingsWindow, name: &str) -> Option<&'static str> {
    db(w, name).remap_error.map(|m| m.id)
}

#[test]
fn a_refused_database_keeps_its_reason_while_the_others_are_saved() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", &[("/srv", "")]);
    edit_remap(&mut w, "films", EDITED);
    w.send(Ev::FooterPressed);
    let films = set_remap("films", EDITED);
    assert_eq!(
        calls(&w.drain_commands()),
        [AdminAction::Databases(films.clone())]
    );
    respond(&mut w, AdminCall::Databases(films), Ok(AdminOutcome::Done));
    list_remap(&mut w, &["notes", "films"]);
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(refusal(&w, "notes"), Some("settings-databases-error-remap"));
    assert_eq!(refusal(&w, "films"), None);
}

#[test]
fn the_servers_refusals_are_kept_per_database() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", EDITED);
    edit_remap(&mut w, "films", EDITED);
    w.send(Ev::FooterPressed);
    let problem = ServerFieldProblem {
        field: "rules[0].to".into(),
        problem: "no".into(),
    };
    answer_set(&mut w, Ok(AdminOutcome::Rejected(vec![problem])));
    respond(
        &mut w,
        AdminCall::Databases(set_remap("films", EDITED)),
        Err(AdminFailure::Unreachable),
    );
    list_remap(&mut w, &["notes", "films"]);
    assert_eq!(db(&w, "notes").remap_problems, [of_rule("/srv")]);
    assert_eq!(
        refusal(&w, "films"),
        Some("settings-admin-error-unreachable")
    );
    // a new attempt at one Database clears only its own
    save_button(&mut w, "films", EDITED);
    assert_eq!(refusal(&w, "films"), None);
    assert_eq!(db(&w, "notes").remap_problems.len(), 1);
}

#[test]
fn a_refused_database_form_keeps_its_reason_when_suggested_rules_are_saved_too() {
    let mut w = suggestion_window();
    database_form(&mut w, "films2");
    edit_remap(&mut w, "notes", EDITED);
    w.send(Ev::FooterPressed);
    let sent = calls(&w.drain_commands());
    let [AdminAction::Databases(create), AdminAction::Databases(_)] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    respond(
        &mut w,
        AdminCall::Databases(create.clone()),
        Err(AdminFailure::Unreachable),
    );
    answer_set(&mut w, Ok(AdminOutcome::Done));
    list_remap(&mut w, &["notes", "films"]);
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    let error = |w: &SettingsWindow| server(w).databases.error.map(|m| m.id);
    assert_eq!(error(&w), Some("settings-admin-error-unreachable"));
    // and goes with the form
    w.send(Ev::ServerDatabaseFormEdited {
        server: SRV.into(),
        form: None,
    });
    assert_eq!(error(&w), None);
}

#[test]
fn a_refusal_goes_with_the_text_it_is_about() {
    let refused = || {
        let mut w = suggestion_window();
        edit_remap(&mut w, "notes", &[("/srv", "")]);
        w.send(Ev::FooterPressed);
        assert!(refusal(&w, "notes").is_some());
        w
    };
    // the stored rule typed back
    let mut w = refused();
    edit_remap(&mut w, "notes", &[("/srv", "/mnt")]);
    assert_eq!(refusal(&w, "notes"), None);
    let mut w = refused();
    edit_remap(&mut w, "notes", &[("/srv", "/mnt"), ("", "")]);
    assert_eq!(refusal(&w, "notes"), None);
    // discarded
    let mut w = refused();
    w.send(Ev::CloseRequested);
    answer(&mut w, CloseAnswer::Discard);
    assert_eq!(refusal(&w, "notes"), None);
    // the Database went
    let mut w = refused();
    list_remap(&mut w, &["films"]);
    list_remap(&mut w, &["notes", "films"]);
    assert_eq!(refusal(&w, "notes"), None);
}

#[test]
fn fully_blank_rules_are_not_sent() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", &[("/srv", "/media"), (" ", "")]);
    w.send(Ev::FooterPressed);
    assert_eq!(
        calls(&w.drain_commands()),
        [AdminAction::Databases(set_remap("notes", EDITED))]
    );
    answer_set(&mut w, Ok(AdminOutcome::Done));
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(draft(&w, "notes"), None);
}

/// The Server lists `notes` with these suggested Remap rules.
fn list_notes(w: &mut SettingsWindow, rules: &[(&str, &str)]) {
    respond(
        w,
        AdminCall::Databases(Db::List),
        Ok(AdminOutcome::ServerDatabases(vec![ServerDatabase {
            spec: spec("notes"),
            managed_by: None,
            schedule_managed_by: None,
            remap_suggestions: rules.iter().map(|(f, t)| suggestion(f, t)).collect(),
        }])),
    );
}

#[test]
fn another_admins_changes_to_other_rows_survive_the_users_edit() {
    // (stored when typed, typed, stored now, what is sent)
    type Rules = &'static [(&'static str, &'static str)];
    let cases: &[(Rules, Rules, Rules, Rules)] = &[
        // another rule added
        (
            &[("/a", "/1")],
            &[("/a", "/2")],
            &[("/a", "/1"), ("/b", "/3")],
            &[("/a", "/2"), ("/b", "/3")],
        ),
        // another rule changed and one removed
        (
            &[("/a", "/1"), ("/b", "/1"), ("/c", "/1")],
            &[("/a", "/2"), ("/b", "/1"), ("/c", "/1")],
            &[("/a", "/1"), ("/b", "/9")],
            &[("/a", "/2"), ("/b", "/9")],
        ),
        // the same rule changed on both sides
        (
            &[("/a", "/1")],
            &[("/a", "/2")],
            &[("/a", "/3")],
            &[("/a", "/2")],
        ),
        // the user removed one, another was added
        (
            &[("/a", "/1"), ("/b", "/1")],
            &[("/b", "/1")],
            &[("/a", "/1"), ("/b", "/1"), ("/c", "/1")],
            &[("/b", "/1"), ("/c", "/1")],
        ),
        // the user added one, and theirs took the place of the edited one
        (
            &[("/a", "/1")],
            &[("/a", "/2"), ("/new", "/n")],
            &[("/other", "/o")],
            &[("/a", "/2"), ("/new", "/n"), ("/other", "/o")],
        ),
    ];
    for (base, typed, now, sent) in cases {
        let mut w = admin_window();
        list_notes(&mut w, base);
        edit_remap(&mut w, "notes", typed);
        list_notes(&mut w, now);
        w.drain_commands();
        let merged: Vec<_> = sent.iter().map(|(f, t)| suggestion(f, t)).collect();
        assert_eq!(draft(&w, "notes"), Some(merged), "{typed:?} on {now:?}");
        w.send(Ev::FooterPressed);
        assert_eq!(
            calls(&w.drain_commands()),
            [AdminAction::Databases(set_remap("notes", sent))]
        );
    }
}

#[test]
fn a_list_that_shows_the_rules_on_their_way_does_not_double_them() {
    let mut w = admin_window();
    list_notes(&mut w, &[]);
    edit_remap(&mut w, "notes", &[("/a", "/1")]);
    save_button(&mut w, "notes", &[("/a", "/1")]);
    edit_remap(&mut w, "notes", &[("/a", "/12")]);
    list_notes(&mut w, &[("/a", "/1")]);
    assert_eq!(draft(&w, "notes"), Some(vec![suggestion("/a", "/12")]));
    // answered before any list, the same
    let mut w = admin_window();
    list_notes(&mut w, &[]);
    edit_remap(&mut w, "notes", &[("/a", "/1")]);
    save_button(&mut w, "notes", &[("/a", "/1")]);
    edit_remap(&mut w, "notes", &[("/a", "/12")]);
    respond(
        &mut w,
        AdminCall::Databases(set_remap("notes", &[("/a", "/1")])),
        Ok(AdminOutcome::Done),
    );
    list_notes(&mut w, &[("/a", "/1")]);
    assert_eq!(draft(&w, "notes"), Some(vec![suggestion("/a", "/12")]));
}

/// The window pins the Server, which then shows another certificate.
fn after_certificate_change(typed: impl Fn(&mut SettingsWindow)) {
    let pin = |byte: &str| Fingerprint::parse(&byte.repeat(32)).unwrap();
    let mut w = admin_window_with(&format!("tls_fingerprint = \"{}\"\n", pin("aa")));
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    respond(
        &mut w,
        AdminCall::Databases(Db::GetExclude),
        Ok(AdminOutcome::ServerExclusions(ServerGlobalExclusions {
            patterns: vec![],
            managed_by: None,
        })),
    );
    w.drain_commands();
    typed(&mut w);
    w.send(Ev::FooterPressed);
    let first = calls(&w.drain_commands());
    assert_eq!(first.len(), 1, "{first:?}");
    w.send(Ev::CertificateChanged {
        url: SRV.into(),
        pinned: pin("aa"),
        presented: pin("bb"),
    });
    w.drain_commands();
    w.send(Ev::FooterPressed);
    assert_eq!(calls(&w.drain_commands()), first, "sent again");
}

#[test]
fn a_changed_certificate_lets_an_inline_form_or_pattern_be_sent_again() {
    after_certificate_change(|w| database_form(w, "films"));
    after_certificate_change(|w| rule_form(w, "/a"));
    after_certificate_change(|w| {
        w.send(Ev::ServerGlobalExcludeTextEdited {
            server: SRV.into(),
            text: "*.iso".into(),
        })
    });
}

/// A Server's problem as the editor shows it: named by its rule, not by a row.
fn of_rule(prefix: &str) -> ServerFieldProblem {
    ServerFieldProblem {
        field: prefix.into(),
        problem: "no".into(),
    }
}

#[test]
fn a_servers_problem_names_its_rule_whatever_the_rows_are_now() {
    let mut w = admin_window();
    list_notes(&mut w, &[("/a", "/1")]);
    // a blank row above the refused one, which is not sent
    edit_remap(&mut w, "notes", &[("", ""), ("/a", "/2"), ("/b", "nope")]);
    save_button(&mut w, "notes", &[("", ""), ("/a", "/2"), ("/b", "nope")]);
    respond(
        &mut w,
        AdminCall::Databases(set_remap("notes", &[("/a", "/2"), ("/b", "nope")])),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "rules[1].to".into(),
            problem: "no".into(),
        }])),
    );
    assert_eq!(db(&w, "notes").remap_problems, [of_rule("/b")]);
    list_notes(&mut w, &[("/c", "/3")]);
    assert_eq!(db(&w, "notes").remap_problems, [of_rule("/b")]);
}

/// What the editor of `notes` shows after the Server's rules went from `base`
/// to `theirs` while it held `mine`.
fn shown(
    base: &[(&str, &str)],
    mine: &[(&str, &str)],
    theirs: &[(&str, &str)],
) -> Vec<(String, String)> {
    let mut w = admin_window();
    list_notes(&mut w, base);
    edit_remap(&mut w, "notes", mine);
    list_notes(&mut w, theirs);
    pairs(&editor(&w))
}

fn editor(w: &SettingsWindow) -> Vec<ServerRemapSuggestion> {
    let notes = db(w, "notes");
    notes.remap_draft.unwrap_or(notes.remap_suggestions)
}

fn pairs(rules: &[ServerRemapSuggestion]) -> Vec<(String, String)> {
    rules
        .iter()
        .map(|r| (r.from.clone(), r.to.clone()))
        .collect()
}

fn owned(rules: &[(&str, &str)]) -> Vec<(String, String)> {
    rules
        .iter()
        .map(|(f, t)| (f.to_string(), t.to_string()))
        .collect()
}

#[test]
fn a_merge_never_has_one_prefix_twice() {
    assert_eq!(
        shown(&[], &[("/x", "1")], &[("/x", "2")]),
        owned(&[("/x", "1")])
    );
    assert_eq!(
        shown(&[("/a", "1")], &[("/b", "1")], &[("/a", "1"), ("/b", "1")]),
        owned(&[("/b", "1")])
    );
    assert_eq!(
        shown(&[], &[("/a", "/12")], &[("/a", "/1")]),
        owned(&[("/a", "/12")])
    );
    assert_eq!(
        shown(&[], &[("/x", "")], &[("/x", "2")]),
        owned(&[("/x", "")])
    );
}

/// The rules of one side: each prefix at most once, in any order.
fn random_rules(
    next: &mut impl FnMut(usize) -> usize,
    target: impl Fn(&str, usize) -> String,
) -> Vec<(String, String)> {
    let mut rules = Vec::new();
    for prefix in ["/a", "/b", "/c", "/d"] {
        if next(5) < 3 {
            let at = next(rules.len() + 1);
            rules.insert(at, (prefix.to_string(), target(prefix, next(3))));
        }
    }
    rules
}

#[test]
fn merged_suggested_rules_hold_what_each_side_changed() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    for run in 0..3000 {
        // targets of their own per prefix, or shared ones, so that rules are
        // told apart by their target too
        let own = run % 2 == 0;
        let target = |prefix: &str, v: usize| {
            if own {
                format!("{prefix}-{v}")
            } else {
                format!("/t{v}")
            }
        };
        let [base, mine, theirs] = [(); 3].map(|()| random_rules(&mut next, target));
        let borrow = |r: &[(String, String)]| -> Vec<(&'static str, String)> {
            r.iter()
                .map(|(f, t)| {
                    (
                        ["/a", "/b", "/c", "/d"]
                            .into_iter()
                            .find(|p| p == f)
                            .unwrap(),
                        t.clone(),
                    )
                })
                .collect()
        };
        let [b, m, t] = [&base, &mine, &theirs].map(|r| borrow(r));
        fn strs<'a>(r: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
            r.iter().map(|(f, t)| (*f, t.as_str())).collect()
        }
        let out = shown(&strs(&b), &strs(&m), &strs(&t));
        let case = format!("run {run}: base {base:?} mine {mine:?} theirs {theirs:?} -> {out:?}");
        let value = |r: &[(String, String)], p: &str| {
            r.iter().find(|(f, _)| f == p).map(|(_, t)| t.clone())
        };
        for p in ["/a", "/b", "/c", "/d"] {
            assert!(out.iter().filter(|(f, _)| f == p).count() <= 1, "{case}");
            if own {
                let side = if value(&mine, p) == value(&base, p) {
                    &theirs
                } else {
                    &mine
                };
                assert_eq!(value(&out, p), value(side, p), "{p}, {case}");
            }
        }
        if mine == base {
            assert_eq!(out, theirs, "{case}");
        }
        // the same list again changes nothing
        let out: Vec<(&str, &str)> = out.iter().map(|(f, t)| (f.as_str(), t.as_str())).collect();
        let mut w = admin_window();
        list_notes(&mut w, &strs(&b));
        edit_remap(&mut w, "notes", &strs(&m));
        list_notes(&mut w, &strs(&t));
        list_notes(&mut w, &strs(&t));
        assert_eq!(pairs(&editor(&w)), owned(&out), "{case}");
    }
}

#[test]
fn a_new_list_leaves_the_editors_rows_where_they_are() {
    assert_eq!(
        shown(
            &[("/a", "1"), ("/b", "2")],
            &[("/a", "1"), ("/b", "20")],
            &[("/n", "9"), ("/a", "1"), ("/b", "2")]
        ),
        owned(&[("/a", "1"), ("/b", "20"), ("/n", "9")])
    );
}

#[test]
fn a_second_refusal_is_told_from_the_first() {
    let mut w = suggestion_window();
    edit_remap(&mut w, "notes", &[("/srv", "")]);
    w.send(Ev::FooterPressed);
    let first = db(&w, "notes").remap_refused;
    assert!(first > 0);
    list_remap(&mut w, &["notes", "films"]);
    assert_eq!(db(&w, "notes").remap_refused, first);
    w.send(Ev::FooterPressed);
    assert!(db(&w, "notes").remap_refused > first);
}

#[test]
fn deleting_another_database_keeps_the_forms_reason() {
    let mut w = suggestion_window();
    database_form(&mut w, "films2");
    w.send(Ev::FooterPressed);
    let sent = calls(&w.drain_commands());
    let [AdminAction::Databases(create)] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    respond(
        &mut w,
        AdminCall::Databases(create.clone()),
        Ok(AdminOutcome::Rejected(vec![of_rule("name")])),
    );
    let error = |w: &SettingsWindow| server(w).databases.field_errors;
    assert_eq!(error(&w).len(), 1);
    let delete = |w: &mut SettingsWindow| {
        w.send(Ev::ServerDatabaseDeleteRequested {
            server: SRV.into(),
            name: "films".into(),
        });
        w.send(Ev::ServerDatabaseDeleteConfirmed { server: SRV.into() });
    };
    delete(&mut w);
    assert_eq!(error(&w).len(), 1);
    // a reason told before sending
    database_form(&mut w, " ");
    w.send(Ev::ServerDatabaseCreated {
        server: SRV.into(),
        spec: spec(""),
    });
    let reason = |w: &SettingsWindow| server(w).databases.error.map(|m| m.id);
    assert_eq!(reason(&w), Some("settings-databases-error-name"));
    delete(&mut w);
    assert_eq!(reason(&w), Some("settings-databases-error-name"));
}

// The Add User and Reset password forms.

const SECRET: &str = "hunter2-never-shown";

fn list_users(w: &mut SettingsWindow, names: &[&str]) {
    let users = names
        .iter()
        .map(|n| ListedUser {
            name: n.to_string(),
            is_admin: *n == "root",
            disabled: false,
            managed: Default::default(),
        })
        .collect();
    respond(w, AdminCall::ListUsers, Ok(AdminOutcome::Users(users)));
}

fn users_window() -> SettingsWindow {
    let mut w = admin_window();
    list_users(&mut w, &["root", "ann", "bo"]);
    w.drain_commands();
    w
}

fn new_user(w: &mut SettingsWindow, name: &str, password: &str) {
    w.send(Ev::AdminUserFormEdited {
        server: SRV.into(),
        form: Some(NewUserForm {
            name: name.into(),
            password: Secret::new(password),
        }),
    });
}

fn reset_form(w: &mut SettingsWindow, user: &str, password: &str) {
    w.send(Ev::AdminPasswordFormEdited {
        server: SRV.into(),
        form: Some(PasswordResetForm {
            user: user.into(),
            password: Secret::new(password),
        }),
    });
}

fn create_call(name: &str) -> AdminCall {
    AdminCall::CreateUser { name: name.into() }
}

fn reset_call(name: &str) -> AdminCall {
    AdminCall::ResetPassword { name: name.into() }
}

fn create_action(name: &str, password: &str) -> AdminAction {
    AdminAction::CreateUser {
        name: name.into(),
        password: Secret::new(password),
    }
}

fn reset_action(name: &str, password: &str) -> AdminAction {
    AdminAction::ResetPassword {
        name: name.into(),
        password: Secret::new(password),
    }
}

fn new_user_view(w: &SettingsWindow) -> Option<(String, Option<&'static str>)> {
    let s = server(w);
    let error = s.new_user_error.map(|m| m.id);
    s.new_user.map(|f| (f.name, error))
}

fn reset_view(w: &SettingsWindow) -> Option<(String, Option<&'static str>)> {
    let s = server(w);
    let error = s.password_reset_error.map(|m| m.id);
    s.password_reset.map(|f| (f.user, error))
}

#[test]
fn typed_user_forms_are_pending_and_listed_without_the_password() {
    let mut w = users_window();
    new_user(&mut w, "", "");
    reset_form(&mut w, "ann", "");
    assert_eq!(button(&w), FooterButton::Close);
    assert_eq!(reset_view(&w), Some(("ann".into(), None)), "open, empty");
    new_user(&mut w, "carol", "");
    assert_eq!(button(&w), FooterButton::Save);
    new_user(&mut w, "", SECRET);
    assert_eq!(button(&w), FooterButton::Save);
    reset_form(&mut w, "ann", SECRET);
    w.send(Ev::CloseRequested);
    let lines = w.view().close_question.unwrap().pending;
    let ids: Vec<&str> = lines.iter().map(|m| m.id).collect();
    assert_eq!(
        ids,
        [
            "settings-pending-new-user",
            "settings-pending-password-reset"
        ]
    );
    assert_eq!(
        lines[1].args,
        [
            ("name", MessageArg::Text("ann".into())),
            ("server", MessageArg::Text(SRV.into())),
        ]
    );
}

#[test]
fn the_footer_sends_the_user_forms_once_and_closes_after_the_answers() {
    let mut w = users_window();
    new_user(&mut w, " carol ", SECRET);
    reset_form(&mut w, "ann", "n3w");
    w.send(Ev::FooterPressed);
    assert_eq!(
        calls(&w.drain_commands()),
        [create_action("carol", SECRET), reset_action("ann", "n3w")]
    );
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    respond(&mut w, create_call("carol"), Ok(AdminOutcome::Done));
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    respond(&mut w, reset_call("ann"), Ok(AdminOutcome::Done));
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(new_user_view(&w), None);
    assert_eq!(reset_view(&w), None);
}

#[test]
fn a_forms_own_button_pressed_twice_sends_once() {
    let mut w = users_window();
    new_user(&mut w, "carol", "pw");
    reset_form(&mut w, "ann", "n3w");
    for _ in 0..2 {
        w.send(Ev::AdminUserCreateRequested {
            server: SRV.into(),
            name: "carol".into(),
            password: Secret::new("pw"),
        });
        w.send(Ev::AdminPasswordResetRequested {
            server: SRV.into(),
            name: "ann".into(),
            password: Secret::new("n3w"),
        });
    }
    assert_eq!(calls(&w.drain_commands()).len(), 2);
}

#[test]
fn refusals_keep_each_form_its_reason_and_the_window() {
    let mut w = users_window();
    // a name without a password is refused before sending
    new_user(&mut w, "carol", "");
    reset_form(&mut w, "ann", "n3w");
    w.send(Ev::FooterPressed);
    assert_eq!(calls(&w.drain_commands()), [reset_action("ann", "n3w")]);
    let empty = Some("settings-admin-error-password-empty");
    assert_eq!(new_user_view(&w), Some(("carol".into(), empty)));
    respond(&mut w, reset_call("ann"), Err(AdminFailure::Unreachable));
    // the Users listed again do not take the reasons with them
    list_users(&mut w, &["root", "ann", "bo"]);
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(new_user_view(&w), Some(("carol".into(), empty)));
    assert_eq!(
        reset_view(&w),
        Some(("ann".into(), Some("settings-admin-error-unreachable")))
    );
    assert_eq!(server(&w).error, None, "said at the forms only");
    assert_eq!(button(&w), FooterButton::Save);
    // the reason goes with the text
    new_user(&mut w, "", "");
    assert_eq!(new_user_view(&w), Some((String::new(), None)));
    reset_form(&mut w, "ann", "");
    assert_eq!(reset_view(&w), Some(("ann".into(), None)));
}

#[test]
fn the_servers_refusal_of_a_new_user_keeps_what_was_typed() {
    let mut w = users_window();
    new_user(&mut w, "ann", "pw");
    w.send(Ev::FooterPressed);
    w.drain_commands();
    respond(&mut w, create_call("ann"), Err(AdminFailure::UserExists));
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(
        new_user_view(&w),
        Some(("ann".into(), Some("settings-admin-error-user-exists")))
    );
    w.send(Ev::FooterPressed);
    assert_eq!(calls(&w.drain_commands()), [create_action("ann", "pw")]);
}

#[test]
fn a_form_typed_in_after_sending_outlives_the_answer() {
    let mut w = users_window();
    new_user(&mut w, "carol", "pw");
    w.send(Ev::FooterPressed);
    w.drain_commands();
    new_user(&mut w, "dora", "pw");
    respond(&mut w, create_call("carol"), Ok(AdminOutcome::Done));
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(new_user_view(&w), Some(("dora".into(), None)));
}

#[test]
fn discard_drops_the_user_forms_and_sends_nothing() {
    let mut w = users_window();
    new_user(&mut w, "carol", SECRET);
    reset_form(&mut w, "ann", SECRET);
    w.send(Ev::CloseRequested);
    answer(&mut w, CloseAnswer::Discard);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
    assert_eq!(new_user_view(&w), None);
    assert_eq!(reset_view(&w), None);
    // closed the other way, too
    new_user(&mut w, "carol", SECRET);
    w.send(Ev::SettingsClosed);
    assert_eq!(new_user_view(&w), None);
}

#[test]
fn a_password_reset_goes_with_its_user_and_every_form_with_the_sign_in() {
    let mut w = users_window();
    new_user(&mut w, "carol", "pw");
    reset_form(&mut w, "ann", "n3w");
    list_users(&mut w, &["root", "bo"]);
    assert_eq!(reset_view(&w), None);
    assert!(new_user_view(&w).is_some());
    respond(&mut w, AdminCall::ListUsers, Err(AdminFailure::NotSignedIn));
    assert_eq!(button(&w), FooterButton::Close);
    assert!(w.view().admin.is_none());
}

#[test]
fn a_changed_certificate_lets_the_user_forms_be_sent_again() {
    after_certificate_change(|w| new_user(w, "carol", "pw"));
    after_certificate_change(|w| reset_form(w, "ann", "n3w"));
}

#[test]
fn each_server_has_its_own_user_forms() {
    const OTHER: &str = "http://other.test";
    let doc = format!(
        "[servers.\"{SRV}\"]\nusername = \"admin\"\n[servers.\"{OTHER}\"]\nusername = \"admin\"\n"
    );
    let platform = Platform {
        admin_servers: vec![SRV.into(), OTHER.into()],
        ..Platform::default()
    };
    let mut w = SettingsWindow::new(&doc, platform).unwrap();
    for url in [SRV, OTHER] {
        w.send(Ev::AdminUserFormEdited {
            server: url.into(),
            form: Some(NewUserForm {
                name: "carol".into(),
                password: Secret::new(url),
            }),
        });
    }
    w.send(Ev::FooterPressed);
    let mut passwords: Vec<String> = calls(&w.drain_commands())
        .into_iter()
        .map(|a| match a {
            AdminAction::CreateUser { password, .. } => password.expose().to_string(),
            other => panic!("{other:?}"),
        })
        .collect();
    passwords.sort();
    assert_eq!(passwords, [OTHER, SRV]);
}

#[test]
fn a_typed_password_is_in_no_debug_output() {
    let mut w = users_window();
    let event = Ev::AdminUserFormEdited {
        server: SRV.into(),
        form: Some(NewUserForm {
            name: "carol".into(),
            password: Secret::new(SECRET),
        }),
    };
    assert!(!format!("{event:?}").contains(SECRET));
    w.send(event);
    reset_form(&mut w, "ann", SECRET);
    w.send(Ev::CloseRequested);
    assert!(!format!("{:?}", w.view()).contains(SECRET));
    answer(&mut w, CloseAnswer::Save);
    assert!(!format!("{:?}", w.drain_commands()).contains(SECRET));
    respond(&mut w, create_call("carol"), Err(AdminFailure::UserExists));
    assert!(!format!("{:?}", w.view()).contains(SECRET));
}

/// Both forms, as one: type a password, press the form's button, and the call
/// that goes out.
struct Form {
    type_in: fn(&mut SettingsWindow, &str),
    button: fn(&mut SettingsWindow, &str),
    call: AdminCall,
    action: fn(&str) -> AdminAction,
    error: fn(&SettingsWindow) -> Option<&'static str>,
}

fn user_forms() -> [Form; 2] {
    [
        Form {
            type_in: |w, pw| new_user(w, "carol", pw),
            button: |w, pw| {
                w.send(Ev::AdminUserCreateRequested {
                    server: SRV.into(),
                    name: "carol".into(),
                    password: Secret::new(pw),
                })
            },
            call: create_call("carol"),
            action: |pw| create_action("carol", pw),
            error: |w| new_user_view(w).and_then(|v| v.1),
        },
        Form {
            type_in: |w, pw| reset_form(w, "ann", pw),
            button: |w, pw| {
                w.send(Ev::AdminPasswordResetRequested {
                    server: SRV.into(),
                    name: "ann".into(),
                    password: Secret::new(pw),
                })
            },
            call: reset_call("ann"),
            action: |pw| reset_action("ann", pw),
            error: |w| reset_view(w).and_then(|v| v.1),
        },
    ]
}

/// What a Server says to the second of two sends.
fn second_refusal(form: &Form) -> (AdminFailure, &'static str) {
    match form.call {
        AdminCall::CreateUser { .. } => {
            (AdminFailure::UserExists, "settings-admin-error-user-exists")
        }
        _ => (AdminFailure::ServerError, "settings-admin-error-server"),
    }
}

/// `pw1` is on its way, `pw2` typed over it and Save pressed.
fn sent_and_typed_over(form: &Form) -> SettingsWindow {
    let mut w = users_window();
    (form.type_in)(&mut w, "pw1");
    w.send(Ev::FooterPressed);
    assert_eq!(calls(&w.drain_commands()), [(form.action)("pw1")]);
    (form.type_in)(&mut w, "pw2");
    w.send(Ev::CloseRequested);
    answer(&mut w, CloseAnswer::Save);
    assert_eq!(calls(&w.drain_commands()), [], "one call at a time");
    w
}

#[test]
fn a_text_typed_over_a_sent_one_follows_it_and_its_refusal_is_not_lost() {
    for form in user_forms() {
        let mut w = sent_and_typed_over(&form);
        respond(&mut w, form.call.clone(), Ok(AdminOutcome::Done));
        let commands = w.drain_commands();
        assert!(calls(&commands).contains(&(form.action)("pw2")));
        assert!(!commands.contains(&Cmd::CloseWindow));
        let (failure, reason) = second_refusal(&form);
        respond(&mut w, form.call.clone(), Err(failure));
        assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
        assert_eq!((form.error)(&w), Some(reason));
        assert_eq!(server(&w).error, None);
        assert_eq!(button(&w), FooterButton::Save);
    }
}

#[test]
fn the_newer_text_is_sent_after_a_refusal_and_the_save_waits_for_it() {
    for form in user_forms() {
        let mut w = sent_and_typed_over(&form);
        respond(&mut w, form.call.clone(), Err(AdminFailure::Unreachable));
        let commands = w.drain_commands();
        assert_eq!(calls(&commands), [(form.action)("pw2")]);
        assert!(!commands.contains(&Cmd::CloseWindow));
        assert_eq!(server(&w).error, None);
        respond(&mut w, form.call.clone(), Ok(AdminOutcome::Done));
        assert!(w.drain_commands().contains(&Cmd::CloseWindow));
    }
}

#[test]
fn the_forms_button_asks_for_the_newer_text_too() {
    for form in user_forms() {
        let mut w = users_window();
        (form.type_in)(&mut w, "pw1");
        (form.button)(&mut w, "pw1");
        (form.type_in)(&mut w, "pw2");
        (form.button)(&mut w, "pw2");
        assert_eq!(calls(&w.drain_commands()), [(form.action)("pw1")]);
        respond(&mut w, form.call.clone(), Err(AdminFailure::Unreachable));
        assert_eq!(calls(&w.drain_commands()), [(form.action)("pw2")]);
    }
}

#[test]
fn a_newer_text_nothing_asked_for_is_not_sent() {
    for form in user_forms() {
        // typed over, not submitted
        let mut w = users_window();
        (form.type_in)(&mut w, "pw1");
        (form.button)(&mut w, "pw1");
        (form.type_in)(&mut w, "pw2");
        w.drain_commands();
        respond(&mut w, form.call.clone(), Ok(AdminOutcome::Done));
        assert!(!calls(&w.drain_commands()).contains(&(form.action)("pw2")));
        assert_eq!(button(&w), FooterButton::Save);
        // submitted, then typed over again: that is not what was asked for
        let mut w = sent_and_typed_over(&form);
        (form.type_in)(&mut w, "pw3");
        respond(&mut w, form.call.clone(), Ok(AdminOutcome::Done));
        let sent = calls(&w.drain_commands());
        assert!(!sent.iter().any(|a| a.call() == form.call), "{sent:?}");
        // submitted, then discarded
        let mut w = sent_and_typed_over(&form);
        w.send(Ev::CloseRequested);
        answer(&mut w, CloseAnswer::Discard);
        w.drain_commands();
        respond(&mut w, form.call.clone(), Ok(AdminOutcome::Done));
        let sent = calls(&w.drain_commands());
        assert!(!sent.iter().any(|a| a.call() == form.call), "{sent:?}");
    }
}

#[test]
fn typed_again_while_the_call_is_open_after_a_discard_waits_its_turn() {
    for form in user_forms() {
        let mut w = users_window();
        (form.type_in)(&mut w, "pw1");
        (form.button)(&mut w, "pw1");
        w.send(Ev::CloseRequested);
        answer(&mut w, CloseAnswer::Discard);
        w.drain_commands();
        (form.type_in)(&mut w, "pw2");
        w.send(Ev::FooterPressed);
        assert_eq!(calls(&w.drain_commands()), []);
        respond(&mut w, form.call.clone(), Ok(AdminOutcome::Done));
        assert!(calls(&w.drain_commands()).contains(&(form.action)("pw2")));
    }
}

#[test]
fn a_changed_certificate_between_the_two_sends_keeps_the_newer_text() {
    for form in user_forms() {
        let pin = Fingerprint::parse(&"aa".repeat(32)).unwrap();
        let toml = format!("tls_fingerprint = \"{pin}\"\n");
        let mut w = admin_window_with(&toml);
        list_users(&mut w, &["root", "ann", "bo"]);
        (form.type_in)(&mut w, "pw1");
        (form.button)(&mut w, "pw1");
        (form.type_in)(&mut w, "pw2");
        w.send(Ev::FooterPressed);
        w.drain_commands();
        certificate_changes(&mut w);
        assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
        assert_eq!(button(&w), FooterButton::Save);
        w.send(Ev::FooterPressed);
        assert_eq!(calls(&w.drain_commands()), [(form.action)("pw2")]);
        respond(&mut w, form.call.clone(), Ok(AdminOutcome::Done));
        assert!(w.drain_commands().contains(&Cmd::CloseWindow));
    }
}

#[test]
fn a_form_that_takes_the_reason_clears_the_sections() {
    let mut w = users_window();
    w.send(Ev::AdminUserCreateRequested {
        server: SRV.into(),
        name: String::new(),
        password: Secret::new(""),
    });
    assert!(server(&w).error.is_some());
    new_user(&mut w, "carol", "");
    w.send(Ev::FooterPressed);
    assert_eq!(server(&w).error, None);
    assert!(new_user_view(&w).unwrap().1.is_some());
}

fn certificate_changes(w: &mut SettingsWindow) {
    let pin = |byte: &str| Fingerprint::parse(&byte.repeat(32)).unwrap();
    w.send(Ev::CertificateChanged {
        url: SRV.into(),
        pinned: pin("aa"),
        presented: pin("bb"),
    });
}

/// A choice made while the file cannot be read is not written: the error is
/// shown, the close question lists the change, and Discard gives it up.
#[test]
fn a_theme_that_could_not_be_written_to_an_unreadable_file_is_listed_and_discarded() {
    let mut w = window();
    w.send(Ev::ThemeChosen(Theme::Dark));
    let write = w.drain_commands().into_iter().find_map(|c| match c {
        Cmd::WriteConfig { id, .. } => Some(id),
        _ => None,
    });
    w.send(Ev::ConfigWriteRefused {
        id: write.unwrap(),
        current: "[not toml\n".into(),
    });
    assert!(w.view().config_write_error.is_some());
    w.send(Ev::CloseRequested);
    let listed: Vec<&str> = w
        .view()
        .close_question
        .unwrap()
        .pending
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(listed, ["settings-pending-unwritten"]);
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    assert_eq!(w.view().appearance.theme, Theme::System);
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

// ---- choices without any text ----

#[test]
fn a_choice_in_a_new_server_database_form_is_pending() {
    let mut w = admin_window();
    let report = |w: &mut SettingsWindow, change: fn(&mut ServerDatabaseSpec)| {
        let mut spec = spec("");
        change(&mut spec);
        w.send(Ev::ServerDatabaseFormEdited {
            server: SRV.into(),
            form: Some(ServerDatabaseForm {
                replaces: false,
                spec,
            }),
        });
        button(w)
    };
    assert_eq!(report(&mut w, |_| ()), FooterButton::Close);
    let choices: [fn(&mut ServerDatabaseSpec); 3] = [
        |s| s.transform = Some("accent-folding".into()),
        |s| s.one_filesystem = false,
        |s| s.roots[0].global_exclude = false,
    ];
    for change in choices {
        assert_eq!(report(&mut w, change), FooterButton::Save);
    }
    assert_eq!(report(&mut w, |_| ()), FooterButton::Close);
}

/// A rule for a whole Database needs no Subtree: its choices are all there is.
#[test]
fn a_choice_in_a_new_access_rule_is_pending() {
    let mut w = admin_window();
    respond(
        &mut w,
        AdminCall::Access(AccessAction::ListDatabases),
        Ok(AdminOutcome::Databases(vec![
            "notes".into(),
            "films".into(),
        ])),
    );
    let report = |w: &mut SettingsWindow, change: fn(&mut AccessRuleForm)| {
        let mut form = AccessRuleForm {
            id: None,
            database: "notes".into(),
            path: String::new(),
            effect: AccessEffect::Allow,
            permission: AccessPermission::Metadata,
        };
        change(&mut form);
        w.send(Ev::AccessRuleFormEdited {
            server: SRV.into(),
            form: Some(form),
        });
        button(w)
    };
    assert_eq!(report(&mut w, |_| ()), FooterButton::Close);
    let choices: [fn(&mut AccessRuleForm); 3] = [
        |f| f.effect = AccessEffect::Deny,
        |f| f.permission = AccessPermission::Content,
        |f| f.database = "films".into(),
    ];
    for change in choices {
        assert_eq!(report(&mut w, change), FooterButton::Save);
    }
    // the Database the filter shows is the form's own default
    w.send(Ev::AccessDatabaseSelected {
        server: SRV.into(),
        database: Some("films".into()),
    });
    assert_eq!(button(&w), FooterButton::Close);
}

#[test]
fn a_choice_on_a_new_database_is_not_dropped_unasked() {
    for transform in [true, false] {
        let mut w = window();
        w.send(Ev::AddDatabase);
        assert_eq!(button(&w), FooterButton::Close);
        let database = w.view().databases[1].id;
        w.send(if transform {
            Ev::TransformChosen {
                database,
                choice: TransformPreset::AccentFolding,
            }
        } else {
            Ev::OneFilesystemSet {
                database,
                value: false,
            }
        });
        w.drain_commands();
        assert_eq!(button(&w), FooterButton::Save);
        // Save cannot write it without a folder: it says so and stays open
        w.send(Ev::FooterPressed);
        assert!(w.drain_commands().is_empty());
        assert!(w.view().databases[1].error.is_some());
        w.send(Ev::CloseRequested);
        assert!(w.view().close_question.is_some());
        answer(&mut w, CloseAnswer::Discard);
        assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
    }
}

/// Every choice on a Database the file has is written at once or (a custom
/// Transform without its ID) pending: never neither.
#[test]
fn no_choice_on_a_database_is_lost_silently() {
    type Choice = fn(DatabaseRowId, RootRowId) -> Ev;
    let choices: [Choice; 4] = [
        |database, _| Ev::TransformChosen {
            database,
            choice: TransformPreset::AccentFolding,
        },
        |database, _| Ev::TransformChosen {
            database,
            choice: TransformPreset::Custom,
        },
        |database, _| Ev::OneFilesystemSet {
            database,
            value: false,
        },
        |_, root| Ev::RootGlobalExcludeSet { root, value: false },
    ];
    for choice in choices {
        let mut w = window();
        let d = w.view().databases.remove(0);
        let event = choice(d.id, d.roots[0].id);
        w.send(event.clone());
        let written = w
            .drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { .. }));
        assert!(written || button(&w) == FooterButton::Save, "{event:?}");
    }
}
