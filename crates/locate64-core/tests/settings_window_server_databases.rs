//! Server administration of the settings model, Databases part: the
//! Server's Databases with their Roots, Transform and schedule, fields that
//! the seed file or the environment manage (read-only, with the reason),
//! triggering an Update with its progress, the Update history with errors
//! and the suggested Remap rules, driven by scripted Server responses.

use crate::common::*;
use locate64_core::settings_window::{
    AdminAction, AdminCall, AdminFailure, AdminOutcome, ListedUser, ManagedBy, ManagedUser,
    Platform, SaveMark, SavedKey, ServerDatabase, ServerDatabaseAction as Action,
    ServerDatabaseSpec, ServerDatabaseStatus, ServerDatabaseView, ServerFieldProblem,
    ServerGlobalExclusions, ServerPathProblem, ServerRemapSuggestion, ServerRootSpec,
    ServerUpdateOutcome, ServerUpdateRecord, ServerUpdateState, ServerUpdateTrigger,
    SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn window() -> SettingsWindow {
    SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap()
}

fn view(w: &SettingsWindow) -> locate64_core::settings_window::ServerDatabasesView {
    w.view()
        .admin
        .unwrap()
        .servers
        .into_iter()
        .next()
        .unwrap()
        .databases
}

fn db_view(w: &SettingsWindow, name: &str) -> ServerDatabaseView {
    view(w)
        .databases
        .into_iter()
        .find(|d| d.spec.name == name)
        .unwrap()
}

fn requests(cmds: &[Cmd]) -> Vec<Action> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::AdminRequest {
                action: AdminAction::Databases(a),
                ..
            } => Some(a.clone()),
            _ => None,
        })
        .collect()
}

fn respond(w: &mut SettingsWindow, action: Action, result: Result<AdminOutcome, AdminFailure>) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(action),
        result,
    });
}

fn spec(name: &str) -> ServerDatabaseSpec {
    ServerDatabaseSpec {
        name: name.into(),
        transform: None,
        one_filesystem: true,
        schedule: None,
        roots: vec![ServerRootSpec {
            scan_path: format!("/scan/{name}"),
            published_path: format!("/pub/{name}"),
            exclude: vec![],
            global_exclude: true,
        }],
    }
}

fn listed(name: &str, managed_by: Option<ManagedBy>) -> ServerDatabase {
    ServerDatabase {
        spec: spec(name),
        managed_by,
        schedule_managed_by: None,
        remap_suggestions: vec![],
    }
}

/// A window with `main` (seed-managed), `docs` (env-managed) and `notes`
/// (unmanaged) listed; commands drained.
fn with_databases() -> SettingsWindow {
    let mut w = window();
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    w.drain_commands();
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![
            listed("main", Some(ManagedBy::Seed)),
            listed("docs", Some(ManagedBy::Env)),
            listed("notes", None),
        ])),
    );
    w.drain_commands();
    w
}

#[test]
fn opening_the_section_lists_the_databases_and_their_update_status() {
    let mut w = window();
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    let wanted = requests(&w.drain_commands());
    assert_eq!(
        wanted,
        vec![Action::List, Action::Status, Action::GetExclude]
    );
    assert!(view(&w).loading);
}

#[test]
fn the_listed_databases_render_with_their_roots_transform_and_schedule() {
    let mut w = window();
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    w.drain_commands();
    let mut shares = listed("shares", None);
    shares.spec.transform = Some("und-t-und-latn-d0-ascii".into());
    shares.spec.schedule = Some("every 6h".into());
    shares.spec.one_filesystem = false;
    shares.spec.roots[0].exclude = vec!["*.tmp".into()];
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![shares.clone()])),
    );
    let v = view(&w);
    assert!(!v.loading);
    assert_eq!(v.databases.len(), 1);
    assert_eq!(v.databases[0].spec, shares.spec);
    assert_eq!(v.databases[0].managed_by, None);
}

#[test]
fn managed_databases_are_read_only_with_the_reason() {
    let w = with_databases();
    let main = db_view(&w, "main");
    assert!(main.read_only);
    assert_eq!(main.managed_by, Some(ManagedBy::Seed));
    assert_eq!(
        main.managed_reason.unwrap().id,
        "settings-databases-managed-seed"
    );
    let docs = db_view(&w, "docs");
    assert!(docs.read_only);
    assert_eq!(
        docs.managed_reason.unwrap().id,
        "settings-databases-managed-env"
    );
    let notes = db_view(&w, "notes");
    assert!(!notes.read_only);
    assert_eq!(notes.managed_reason, None);
}

#[test]
fn a_change_to_a_managed_database_is_refused_with_the_reason_and_sends_nothing() {
    let mut w = with_databases();
    let mut changed = spec("main");
    changed.roots[0].scan_path = "/elsewhere".into();
    w.send(Ev::ServerDatabaseReplaced {
        server: SRV.into(),
        spec: changed,
    });
    assert!(requests(&w.drain_commands()).is_empty());
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-databases-managed-seed"
    );

    w.send(Ev::ServerDatabaseDeleteRequested {
        server: SRV.into(),
        name: "docs".into(),
    });
    w.send(Ev::ServerDatabaseDeleteConfirmed { server: SRV.into() });
    assert!(requests(&w.drain_commands()).is_empty());
    assert_eq!(view(&w).error.unwrap().id, "settings-databases-managed-env");
    assert_eq!(view(&w).pending_delete, None);
}

#[test]
fn replacing_a_database_sends_the_definition_and_lists_again() {
    let mut w = with_databases();
    let mut changed = spec("notes");
    changed.schedule = Some("every 6h".into());
    changed.roots[0].exclude = vec!["*.tmp".into()];
    w.send(Ev::ServerDatabaseReplaced {
        server: SRV.into(),
        spec: changed.clone(),
    });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![Action::Replace(changed.clone())]
    );
    respond(&mut w, Action::Replace(changed), Ok(AdminOutcome::Done));
    assert_eq!(
        requests(&w.drain_commands()),
        vec![Action::List, Action::Status]
    );
}

#[test]
fn creating_a_database_needs_a_name_and_calls_the_server() {
    let mut w = with_databases();
    w.send(Ev::ServerDatabaseCreated {
        server: SRV.into(),
        spec: spec("  "),
    });
    assert!(requests(&w.drain_commands()).is_empty());
    assert_eq!(view(&w).error.unwrap().id, "settings-databases-error-name");

    w.send(Ev::ServerDatabaseCreated {
        server: SRV.into(),
        spec: spec("fresh"),
    });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![Action::Create(spec("fresh"))]
    );
    assert_eq!(view(&w).error, None);
}

#[test]
fn the_servers_field_errors_are_shown_per_field() {
    let mut w = with_databases();
    let bad = spec("notes");
    let problems = vec![
        ServerFieldProblem {
            field: "roots[0].scan_path".into(),
            problem: "must be absolute".into(),
        },
        ServerFieldProblem {
            field: "schedule".into(),
            problem: "not a schedule".into(),
        },
    ];
    respond(
        &mut w,
        Action::Replace(bad),
        Ok(AdminOutcome::Rejected(problems.clone())),
    );
    assert_eq!(view(&w).field_errors, problems);
    assert!(requests(&w.drain_commands()).is_empty());
    // the next attempt starts clean
    w.send(Ev::ServerDatabaseReplaced {
        server: SRV.into(),
        spec: spec("notes"),
    });
    assert!(view(&w).field_errors.is_empty());
}

#[test]
fn conflicts_and_failures_of_a_change_are_told_apart() {
    let mut w = with_databases();
    for (failure, id) in [
        (
            AdminFailure::DatabaseExists,
            "settings-admin-error-database-exists",
        ),
        (
            AdminFailure::UpdateRunning,
            "settings-admin-error-update-running",
        ),
        (
            AdminFailure::DatabaseBusy,
            "settings-admin-error-database-busy",
        ),
        (AdminFailure::NotFound, "settings-admin-error-not-found"),
    ] {
        respond(&mut w, Action::Create(spec("x")), Err(failure));
        assert_eq!(view(&w).error.unwrap().id, id);
    }
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn deleting_an_unmanaged_database_asks_for_confirmation() {
    let mut w = with_databases();
    w.send(Ev::ServerDatabaseDeleteRequested {
        server: SRV.into(),
        name: "notes".into(),
    });
    assert_eq!(view(&w).pending_delete.as_deref(), Some("notes"));
    assert!(requests(&w.drain_commands()).is_empty());
    w.send(Ev::ServerDatabaseDeleteCancelled { server: SRV.into() });
    assert_eq!(view(&w).pending_delete, None);

    w.send(Ev::ServerDatabaseDeleteRequested {
        server: SRV.into(),
        name: "notes".into(),
    });
    w.send(Ev::ServerDatabaseDeleteConfirmed { server: SRV.into() });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![Action::Delete {
            name: "notes".into()
        }]
    );
}

fn status(name: &str, state: ServerUpdateState) -> ServerDatabaseStatus {
    ServerDatabaseStatus {
        name: name.into(),
        state,
        last_updated: Some(1_800_000_000),
        entries: 42,
        progress: None,
    }
}

#[test]
fn the_status_shows_each_databases_update_state() {
    let mut w = with_databases();
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![
            status("main", ServerUpdateState::Idle),
            status("docs", ServerUpdateState::Running),
            status("notes", ServerUpdateState::NeverUpdated),
        ])),
    );
    let main = db_view(&w, "main");
    assert_eq!(main.state, Some(ServerUpdateState::Idle));
    assert_eq!(main.entries, Some(42));
    assert_eq!(main.last_updated, Some(1_800_000_000));
    assert!(main.update.line.is_none());
    assert!(db_view(&w, "docs").update.line.is_some());
    assert!(!db_view(&w, "notes").update.line.is_some());
    assert_eq!(
        db_view(&w, "notes").state,
        Some(ServerUpdateState::NeverUpdated)
    );
}

#[test]
fn triggering_an_update_calls_the_server_and_shows_it_as_running() {
    let mut w = with_databases();
    // a managed Database can still be updated: only its definition is managed
    assert!(db_view(&w, "main").read_only);
    assert!(db_view(&w, "main").update.can_start);
    w.send(Ev::ServerUpdateTriggered {
        server: SRV.into(),
        database: "main".into(),
    });
    let trigger = Action::TriggerUpdate {
        name: "main".into(),
    };
    assert_eq!(requests(&w.drain_commands()), vec![trigger.clone()]);
    respond(
        &mut w,
        trigger,
        Ok(AdminOutcome::UpdateStarted(ServerUpdateState::Queued)),
    );
    let main = db_view(&w, "main");
    assert_eq!(main.state, Some(ServerUpdateState::Queued));
    assert!(main.update.line.is_some());
    assert!(!main.update.can_start);
}

#[test]
fn an_update_during_one_is_reported_not_queued_twice() {
    let mut w = with_databases();
    respond(
        &mut w,
        Action::TriggerUpdate {
            name: "notes".into(),
        },
        Err(AdminFailure::UpdateRunning),
    );
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-admin-error-update-running"
    );
    // the status is read, so the row shows the Update that is running
    assert_eq!(requests(&w.drain_commands()), vec![Action::Status]);
    // and no second trigger is offered while one runs
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![status(
            "notes",
            ServerUpdateState::Running,
        )])),
    );
    assert!(!db_view(&w, "notes").update.can_start);
    w.drain_commands();
    w.send(Ev::ServerUpdateTriggered {
        server: SRV.into(),
        database: "notes".into(),
    });
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn progress_polling_asks_for_the_status_and_the_history_follows_a_finished_update() {
    let mut w = with_databases();
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![status(
            "notes",
            ServerUpdateState::Running,
        )])),
    );
    w.drain_commands();
    w.send(Ev::ServerUpdateProgressRequested {
        server: SRV.into(),
        now: at(1),
    });
    assert_eq!(requests(&w.drain_commands()), vec![Action::Status]);
    // still running: nothing more
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![status(
            "notes",
            ServerUpdateState::Running,
        )])),
    );
    assert!(requests(&w.drain_commands()).is_empty());
    // finished: the history of that Database is read
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![status(
            "notes",
            ServerUpdateState::Idle,
        )])),
    );
    assert_eq!(
        requests(&w.drain_commands()),
        vec![Action::History {
            name: "notes".into()
        }]
    );
}

fn record(
    started: u64,
    trigger: ServerUpdateTrigger,
    outcome: ServerUpdateOutcome,
) -> ServerUpdateRecord {
    ServerUpdateRecord {
        started,
        finished: started + 3,
        duration_ms: 3000,
        trigger,
        outcome,
        error_list: false,
    }
}

#[test]
fn the_history_says_which_update_has_the_stored_error_list() {
    let mut w = with_databases();
    w.send(Ev::ServerUpdateHistoryRequested {
        server: SRV.into(),
        database: "notes".into(),
    });
    w.drain_commands();
    let failed = || ServerUpdateOutcome::Failed { why: "gone".into() };
    respond(
        &mut w,
        Action::History {
            name: "notes".into(),
        },
        Ok(AdminOutcome::ServerUpdateHistory {
            name: "notes".into(),
            records: vec![
                record(300, ServerUpdateTrigger::Manual, failed()),
                ServerUpdateRecord {
                    error_list: true,
                    ..record(200, ServerUpdateTrigger::Manual, failed())
                },
            ],
        }),
    );
    let h = db_view(&w, "notes").history;
    assert_eq!([h[0].error_list, h[1].error_list], [false, true]);
}

#[test]
fn the_update_history_renders_results_and_errors() {
    let mut w = with_databases();
    w.send(Ev::ServerUpdateHistoryRequested {
        server: SRV.into(),
        database: "notes".into(),
    });
    let history = Action::History {
        name: "notes".into(),
    };
    assert_eq!(requests(&w.drain_commands()), vec![history.clone()]);
    respond(
        &mut w,
        history,
        Ok(AdminOutcome::ServerUpdateHistory {
            name: "notes".into(),
            records: vec![
                record(
                    300,
                    ServerUpdateTrigger::Manual,
                    ServerUpdateOutcome::Succeeded {
                        entries: 10,
                        error_count: 2,
                        excluded_dirs: 312,
                        errors: vec![ServerPathProblem {
                            path: "/scan/notes/private".into(),
                            message: "permission denied".into(),
                        }],
                    },
                ),
                record(
                    200,
                    ServerUpdateTrigger::Schedule,
                    ServerUpdateOutcome::Failed {
                        why: "root /scan/notes is missing".into(),
                    },
                ),
            ],
        }),
    );
    let h = db_view(&w, "notes").history;
    assert_eq!(h.len(), 2);
    assert!(h[0].succeeded);
    assert_eq!(h[0].entries, Some(10));
    assert_eq!(h[0].error_count, 2);
    assert_eq!(h[0].excluded_dirs, 312);
    assert_eq!(h[0].errors[0].path, "/scan/notes/private");
    assert_eq!(h[0].errors[0].message, "permission denied");
    assert_eq!(h[0].trigger, ServerUpdateTrigger::Manual);
    assert_eq!(h[0].duration_ms, 3000);
    assert!(!h[1].succeeded);
    assert_eq!(h[1].failure.as_deref(), Some("root /scan/notes is missing"));
    assert_eq!(h[1].entries, None);
    assert_eq!(h[1].excluded_dirs, 0);
}

#[test]
fn suggested_remap_rules_are_listed_and_replaced_as_a_set() {
    let mut w = window();
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    w.drain_commands();
    let mut notes = listed("notes", None);
    notes.remap_suggestions = vec![ServerRemapSuggestion {
        from: "/pub/notes".into(),
        to: "/mnt/notes".into(),
    }];
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![notes])),
    );
    assert_eq!(db_view(&w, "notes").remap_suggestions.len(), 1);
    assert_eq!(db_view(&w, "notes").remap_suggestions[0].to, "/mnt/notes");

    let rules = vec![
        ServerRemapSuggestion {
            from: "/pub/notes".into(),
            to: "/mnt/notes".into(),
        },
        ServerRemapSuggestion {
            from: "/pub/notes/a".into(),
            to: "/mnt/a".into(),
        },
    ];
    w.send(Ev::ServerRemapSuggestionsSet {
        server: SRV.into(),
        database: "notes".into(),
        rules: rules.clone(),
    });
    let set = Action::SetRemapSuggestions {
        name: "notes".into(),
        rules,
    };
    assert_eq!(requests(&w.drain_commands()), vec![set.clone()]);
    respond(&mut w, set, Ok(AdminOutcome::Done));
    assert_eq!(
        requests(&w.drain_commands()),
        vec![Action::List, Action::Status]
    );
}

#[test]
fn suggested_remap_rules_can_be_set_on_a_managed_database() {
    // the seed does not define them
    let mut w = with_databases();
    w.send(Ev::ServerRemapSuggestionsSet {
        server: SRV.into(),
        database: "main".into(),
        rules: vec![ServerRemapSuggestion {
            from: "/pub/main".into(),
            to: "/mnt/main".into(),
        }],
    });
    assert_eq!(requests(&w.drain_commands()).len(), 1);
}

#[test]
fn an_empty_remap_target_or_prefix_is_refused_before_any_call() {
    let mut w = with_databases();
    w.send(Ev::ServerRemapSuggestionsSet {
        server: SRV.into(),
        database: "notes".into(),
        rules: vec![ServerRemapSuggestion {
            from: "/pub/notes".into(),
            to: " ".into(),
        }],
    });
    assert!(requests(&w.drain_commands()).is_empty());
    let notes = db_view(&w, "notes");
    assert_eq!(
        notes.remap_error.unwrap().id,
        "settings-databases-error-remap"
    );
}

#[test]
fn a_server_that_is_not_administered_ignores_database_events() {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    w.send(Ev::ServerUpdateTriggered {
        server: SRV.into(),
        database: "main".into(),
    });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().admin.is_none());
}

#[test]
fn a_rejected_token_drops_the_admin_section() {
    let mut w = with_databases();
    respond(&mut w, Action::List, Err(AdminFailure::NotSignedIn));
    assert!(w.view().admin.is_none());
}

fn users_window(users: Vec<ListedUser>) -> SettingsWindow {
    let mut w = window();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    w.drain_commands();
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::ListUsers,
        result: Ok(AdminOutcome::Users(users)),
    });
    w
}

fn user(name: &str, managed: ManagedUser) -> ListedUser {
    ListedUser {
        name: name.into(),
        is_admin: name == "admin",
        disabled: false,
        managed,
    }
}

fn user_view(w: &SettingsWindow, name: &str) -> locate64_core::settings_window::AdminUserView {
    w.view().admin.unwrap().servers[0]
        .users
        .iter()
        .find(|u| u.name == name)
        .unwrap()
        .clone()
}

#[test]
fn each_managed_user_setting_is_read_only_on_its_own() {
    let only_password = ManagedUser {
        password: Some(ManagedBy::Seed),
        ..ManagedUser::default()
    };
    let only_disabled = ManagedUser {
        disabled: Some(ManagedBy::Env),
        ..ManagedUser::default()
    };
    let mut w = users_window(vec![
        user(
            "admin",
            ManagedUser {
                password: Some(ManagedBy::Env),
                ..Default::default()
            },
        ),
        user("pw", only_password),
        user("dis", only_disabled),
        user("ann", ManagedUser::default()),
    ]);
    let pw = user_view(&w, "pw");
    assert_eq!(
        pw.password_managed_reason.unwrap().id,
        "settings-users-managed-seed"
    );
    assert!(!pw.can_reset_password);
    assert!(pw.can_disable);
    assert_eq!(pw.disabled_managed_reason, None);
    let dis = user_view(&w, "dis");
    assert_eq!(
        dis.disabled_managed_reason.unwrap().id,
        "settings-users-managed-env"
    );
    assert!(!dis.can_disable);
    assert!(dis.can_reset_password);
    let ann = user_view(&w, "ann");
    assert!(ann.can_disable && ann.can_reset_password);
    assert!(!user_view(&w, "admin").can_reset_password);

    // the password is managed, the flag is not
    w.send(Ev::AdminPasswordResetRequested {
        server: SRV.into(),
        name: "pw".into(),
        password: locate64_core::settings_window::Secret::new("x"),
    });
    assert!(w.drain_commands().is_empty());
    assert_eq!(
        w.view().admin.unwrap().servers[0].error.clone().unwrap().id,
        "settings-users-managed-seed"
    );
    w.send(Ev::AdminUserDisabledSet {
        server: SRV.into(),
        name: "pw".into(),
        disabled: true,
    });
    assert_eq!(w.drain_commands().len(), 1);
    // the flag is managed, the password is not
    w.send(Ev::AdminUserDisabledSet {
        server: SRV.into(),
        name: "dis".into(),
        disabled: true,
    });
    assert!(w.drain_commands().is_empty());
    assert_eq!(
        w.view().admin.unwrap().servers[0].error.clone().unwrap().id,
        "settings-users-managed-env"
    );
    w.send(Ev::AdminPasswordResetRequested {
        server: SRV.into(),
        name: "dis".into(),
        password: locate64_core::settings_window::Secret::new("x"),
    });
    assert_eq!(w.drain_commands().len(), 1);
}

#[test]
fn seeded_access_rules_cannot_be_changed_and_say_why() {
    let mut w = users_window(vec![
        user(
            "kid",
            ManagedUser {
                rules: Some(ManagedBy::Seed),
                ..Default::default()
            },
        ),
        user("ann", ManagedUser::default()),
    ]);
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "kid".into(),
    });
    w.drain_commands();
    let access = |w: &SettingsWindow| w.view().admin.unwrap().servers[0].access.clone();
    assert_eq!(
        access(&w).managed_reason.unwrap().id,
        "settings-access-managed-seed"
    );
    use locate64_core::settings_window::{AccessEffect, AccessPermission};
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "main".into(),
        path: None,
        effect: AccessEffect::Allow,
        permission: AccessPermission::Metadata,
    });
    w.send(Ev::AccessRuleReplaced {
        server: SRV.into(),
        id: 1,
        database: "main".into(),
        path: None,
        effect: AccessEffect::Allow,
        permission: AccessPermission::Metadata,
    });
    w.send(Ev::AccessRuleRemoved {
        server: SRV.into(),
        id: 1,
    });
    assert!(w.drain_commands().is_empty());
    assert_eq!(access(&w).error.unwrap().id, "settings-access-managed-seed");
    // another User's rules are free
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    w.drain_commands();
    assert_eq!(access(&w).managed_reason, None);
    w.send(Ev::AccessRuleRemoved {
        server: SRV.into(),
        id: 1,
    });
    assert_eq!(w.drain_commands().len(), 1);
}

#[test]
fn a_schedule_the_seed_does_not_state_can_change_on_a_managed_database() {
    let mut w = window();
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    w.drain_commands();
    let mut stated = listed("stated", Some(ManagedBy::Seed));
    stated.schedule_managed_by = Some(ManagedBy::Env);
    stated.spec.schedule = Some("every 6h".into());
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![
            listed("open", Some(ManagedBy::Seed)),
            stated,
        ])),
    );
    assert!(!db_view(&w, "open").schedule_read_only);
    assert!(db_view(&w, "open").read_only);
    assert!(db_view(&w, "stated").schedule_read_only);
    assert_eq!(
        db_view(&w, "stated").schedule_managed_reason.unwrap().id,
        "settings-databases-schedule-managed-env"
    );

    // schedule only, schedule not managed: sent
    let mut only = spec("open");
    only.schedule = Some("every 2h".into());
    w.send(Ev::ServerDatabaseReplaced {
        server: SRV.into(),
        spec: only.clone(),
    });
    assert_eq!(requests(&w.drain_commands()), vec![Action::Replace(only)]);
    // schedule and a Root: the definition is managed
    let mut more = spec("open");
    more.schedule = Some("every 2h".into());
    more.roots[0].scan_path = "/elsewhere".into();
    w.send(Ev::ServerDatabaseReplaced {
        server: SRV.into(),
        spec: more,
    });
    assert!(requests(&w.drain_commands()).is_empty());
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-databases-managed-seed"
    );
    // the managed schedule stays
    let mut changed = spec("stated");
    changed.schedule = Some("every 1h".into());
    w.send(Ev::ServerDatabaseReplaced {
        server: SRV.into(),
        spec: changed,
    });
    assert!(requests(&w.drain_commands()).is_empty());
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-databases-schedule-managed-env"
    );
}

#[test]
fn remap_errors_are_kept_apart_from_definition_errors() {
    let mut w = with_databases();
    let problem = |f: &str| ServerFieldProblem {
        field: f.into(),
        problem: "bad".into(),
    };
    respond(
        &mut w,
        Action::Replace(spec("notes")),
        Ok(AdminOutcome::Rejected(vec![problem("schedule")])),
    );
    w.send(Ev::ServerRemapSuggestionsSet {
        server: SRV.into(),
        database: "notes".into(),
        rules: vec![],
    });
    respond(
        &mut w,
        Action::SetRemapSuggestions {
            name: "notes".into(),
            rules: vec![],
        },
        Ok(AdminOutcome::Rejected(vec![problem("rules[0].from")])),
    );
    assert_eq!(view(&w).field_errors, vec![problem("schedule")]);
    assert_eq!(
        db_view(&w, "notes").remap_problems,
        vec![problem("rules[0].from")]
    );
    // a new remap attempt clears only its own
    w.send(Ev::ServerRemapSuggestionsSet {
        server: SRV.into(),
        database: "notes".into(),
        rules: vec![],
    });
    assert!(db_view(&w, "notes").remap_problems.is_empty());
    assert_eq!(view(&w).field_errors, vec![problem("schedule")]);
}

#[test]
fn a_seeded_user_cannot_be_deleted_and_says_why() {
    let mut w = users_window(vec![
        user(
            "kid",
            ManagedUser {
                exists: Some(ManagedBy::Seed),
                ..Default::default()
            },
        ),
        user("ann", ManagedUser::default()),
    ]);
    let kid = user_view(&w, "kid");
    assert!(!kid.can_delete);
    assert_eq!(
        kid.delete_managed_reason.unwrap().id,
        "settings-users-exists-managed-seed"
    );
    assert!(user_view(&w, "ann").can_delete);
    assert_eq!(user_view(&w, "ann").delete_managed_reason, None);
    w.send(Ev::AdminUserDeleteRequested {
        server: SRV.into(),
        name: "kid".into(),
    });
    w.send(Ev::AdminUserDeleteConfirmed { server: SRV.into() });
    assert!(w.drain_commands().is_empty());
    assert_eq!(
        w.view().admin.unwrap().servers[0].error.clone().unwrap().id,
        "settings-users-exists-managed-seed"
    );
    assert_eq!(w.view().admin.unwrap().servers[0].pending_delete, None);
}

#[test]
fn rules_selected_before_the_users_are_listed_become_read_only_when_they_arrive() {
    let mut w = window();
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "kid".into(),
    });
    w.drain_commands();
    let access = |w: &SettingsWindow| w.view().admin.unwrap().servers[0].access.clone();
    assert_eq!(access(&w).managed_reason, None);
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::ListUsers,
        result: Ok(AdminOutcome::Users(vec![user(
            "kid",
            ManagedUser {
                rules: Some(ManagedBy::Env),
                ..Default::default()
            },
        )])),
    });
    assert_eq!(
        access(&w).managed_reason.unwrap().id,
        "settings-access-managed-env"
    );
    use locate64_core::settings_window::{AccessEffect, AccessPermission};
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "main".into(),
        path: None,
        effect: AccessEffect::Allow,
        permission: AccessPermission::Metadata,
    });
    assert!(w.drain_commands().is_empty());
}

fn detail(name: &str, files: u64, now: u64) -> Ev {
    Ev::ServerUpdateDetailReceived {
        server: SRV.into(),
        database: name.into(),
        report: scan_report(files, Some(1000), now),
    }
}

fn running_notes(w: &mut SettingsWindow) {
    respond(
        w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![status(
            "notes",
            ServerUpdateState::Running,
        )])),
    );
    w.drain_commands();
}

#[test]
fn a_running_server_update_has_stop_for_the_admin_and_the_detail_fills_in() {
    let mut w = with_databases();
    assert!(db_view(&w, "notes").update.can_start);
    running_notes(&mut w);
    let row = db_view(&w, "notes").update;
    assert!(row.line.is_some() && row.can_stop && !row.can_start);
    w.send(detail("notes", 250, 10));
    let v = db_view(&w, "notes");
    assert_eq!(v.update.line.unwrap().id, "update-compact-estimate");
    assert!(
        v.update_details
            .iter()
            .any(|f| f.label.id == "update-field-time-left")
    );
}

#[test]
fn stop_sends_the_stop_request_and_the_row_says_stopping() {
    let mut w = with_databases();
    running_notes(&mut w);
    w.send(Ev::ServerUpdateStopRequested {
        server: SRV.into(),
        database: "notes".into(),
    });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![Action::StopUpdate {
            name: "notes".into()
        }]
    );
    assert_eq!(
        db_view(&w, "notes").update.line.unwrap().id,
        "update-stopping"
    );
    // nothing to stop on an idle row
    w.send(Ev::ServerUpdateStopRequested {
        server: SRV.into(),
        database: "docs".into(),
    });
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_status_without_an_update_clears_the_progress() {
    let mut w = with_databases();
    running_notes(&mut w);
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![status(
            "notes",
            ServerUpdateState::Idle,
        )])),
    );
    let row = db_view(&w, "notes").update;
    assert!(row.line.is_none() && row.can_start);
}

#[test]
fn a_server_update_finishing_notifies_a_failure_and_a_long_hand_started_run() {
    let mut w = with_databases();
    w.send(Ev::ServerUpdateTriggered {
        server: SRV.into(),
        database: "notes".into(),
    });
    w.drain_commands();
    w.send(detail("notes", 5, 1));
    w.send(Ev::ServerUpdateFinished {
        server: SRV.into(),
        database: "notes".into(),
        outcome: locate64_core::UpdateOutcome::Succeeded,
        now: at(40),
    });
    assert_eq!(
        notices(w.drain_commands()),
        [Cmd::NotifyUpdate {
            server: Some(SRV.into()),
            database: "notes".into(),
            outcome: locate64_core::UpdateOutcome::Succeeded
        }]
    );
    // started by the schedule: only a failure notifies
    w.send(detail("notes", 5, 1));
    w.send(Ev::ServerUpdateFinished {
        server: SRV.into(),
        database: "notes".into(),
        outcome: locate64_core::UpdateOutcome::Succeeded,
        now: at(400),
    });
    assert_eq!(notices(w.drain_commands()), []);
}

fn notices(cmds: Vec<Cmd>) -> Vec<Cmd> {
    cmds.into_iter()
        .filter(|c| matches!(c, Cmd::NotifyUpdate { .. }))
        .collect()
}

fn poll(w: &mut SettingsWindow, state: ServerUpdateState, now: u64) {
    w.send(Ev::ServerUpdateProgressRequested {
        server: SRV.into(),
        now: at(now),
    });
    w.drain_commands();
    respond(
        w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![status(
            "notes", state,
        )])),
    );
    w.drain_commands();
}

#[test]
fn a_status_poll_keeps_the_detail_of_a_running_update() {
    let mut w = with_databases();
    poll(&mut w, ServerUpdateState::Running, 1);
    w.send(detail("notes", 250, 2));
    poll(&mut w, ServerUpdateState::Running, 3);
    assert_eq!(
        db_view(&w, "notes").update.line.unwrap().id,
        "update-compact-estimate"
    );
}

/// Settings opened during an Update: the status brings the newest snapshot,
/// so the counts show before the next `update_detail`.
#[test]
fn a_status_with_a_snapshot_shows_the_counts_at_once() {
    let mut w = with_databases();
    w.send(Ev::ServerUpdateProgressRequested {
        server: SRV.into(),
        now: at(10),
    });
    w.drain_commands();
    let mut s = status("notes", ServerUpdateState::Running);
    s.progress = Some(scan_report(250, Some(1000), 10));
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![s])),
    );
    let v = db_view(&w, "notes");
    assert_eq!(v.update.line.unwrap().id, "update-compact-estimate");
    assert!(
        v.update_details
            .iter()
            .any(|f| f.label.id == "update-field-files"),
        "{:?}",
        v.update_details
    );
}

#[test]
fn a_polled_snapshot_never_replaces_a_newer_detail() {
    let mut w = with_databases();
    poll(&mut w, ServerUpdateState::Running, 1);
    w.send(detail("notes", 900, 5));
    let mut s = status("notes", ServerUpdateState::Running);
    s.progress = Some(scan_report(250, Some(1000), 4));
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![s])),
    );
    let files = db_view(&w, "notes")
        .update_details
        .into_iter()
        .find(|f| f.label.id == "update-field-files")
        .unwrap();
    assert!(format!("{:?}", files.value).contains("900"), "{files:?}");
}

#[test]
fn a_polled_running_update_asks_for_confirmation_after_a_minute() {
    let mut w = with_databases();
    poll(&mut w, ServerUpdateState::Running, 100);
    assert_eq!(
        db_view(&w, "notes").update.line.unwrap().id,
        "update-running"
    );
    poll(&mut w, ServerUpdateState::Running, 160);
    assert!(!db_view(&w, "notes").update.stop_needs_confirmation);
    poll(&mut w, ServerUpdateState::Running, 161);
    assert!(db_view(&w, "notes").update.stop_needs_confirmation);
}

#[test]
fn a_poll_that_sees_the_update_over_does_not_lose_the_notice() {
    let mut w = with_databases();
    w.send(Ev::ServerUpdateTriggered {
        server: SRV.into(),
        database: "notes".into(),
    });
    w.drain_commands();
    poll(&mut w, ServerUpdateState::Running, 1);
    poll(&mut w, ServerUpdateState::Idle, 45);
    assert!(db_view(&w, "notes").update.line.is_none());
    w.send(Ev::ServerUpdateFinished {
        server: SRV.into(),
        database: "notes".into(),
        outcome: locate64_core::UpdateOutcome::Succeeded,
        now: at(46),
    });
    assert_eq!(notices(w.drain_commands()).len(), 1);
}

#[test]
fn a_refused_update_request_undoes_the_queued_row() {
    let mut w = with_databases();
    w.send(Ev::ServerUpdateTriggered {
        server: SRV.into(),
        database: "notes".into(),
    });
    w.drain_commands();
    assert!(db_view(&w, "notes").update.line.is_some());
    respond(
        &mut w,
        Action::TriggerUpdate {
            name: "notes".into(),
        },
        Err(AdminFailure::NotAllowed),
    );
    assert!(db_view(&w, "notes").update.line.is_none());
    assert!(db_view(&w, "notes").update.can_start);
    // a second trigger while the first is in flight sends nothing
    w.send(Ev::ServerUpdateTriggered {
        server: SRV.into(),
        database: "notes".into(),
    });
    w.drain_commands();
    w.send(Ev::ServerUpdateTriggered {
        server: SRV.into(),
        database: "notes".into(),
    });
    assert!(requests(&w.drain_commands()).is_empty());
}

fn exclusions(patterns: &[&str], managed_by: Option<ManagedBy>) -> AdminOutcome {
    AdminOutcome::ServerExclusions(ServerGlobalExclusions {
        patterns: patterns.iter().map(|p| p.to_string()).collect(),
        managed_by,
    })
}

/// `with_databases` plus the Server's Global exclusions as `patterns`.
fn with_exclusions(patterns: &[&str], managed_by: Option<ManagedBy>) -> SettingsWindow {
    let mut w = with_databases();
    respond(
        &mut w,
        Action::GetExclude,
        Ok(exclusions(patterns, managed_by)),
    );
    w.drain_commands();
    w
}

fn patterns(s: &[&str]) -> Vec<String> {
    s.iter().map(|p| p.to_string()).collect()
}

#[test]
fn the_global_exclusions_block_lists_the_servers_patterns() {
    let w = with_exclusions(&["node_modules/", "*.tmp"], None);
    let g = view(&w).global_exclusions;
    assert_eq!(g.block.patterns, patterns(&["node_modules/", "*.tmp"]));
    assert_eq!(g.pattern_errors, vec![None, None]);
    assert!(g.loaded && !g.read_only && !exclusions_saving(&w));
    assert_eq!(g.managed_reason, None);
    assert_eq!(g.block.hint.id, "settings-global-exclusions-hint");
    assert!(g.block.update_all_enabled);
}

#[test]
fn adding_a_pattern_sends_the_whole_list_and_shows_the_servers_answer() {
    let mut w = with_exclusions(&["a/"], None);
    w.send(Ev::ServerGlobalExcludeTextEdited {
        server: SRV.into(),
        text: " b/ ".into(),
    });
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: " b/ ".into(),
    });
    let sent = requests(&w.drain_commands());
    assert_eq!(sent, vec![Action::SetExclude(patterns(&["a/", "b/"]))]);
    respond(&mut w, sent[0].clone(), Ok(exclusions(&["a/", "b/"], None)));
    let g = view(&w).global_exclusions;
    assert_eq!(g.block.patterns, patterns(&["a/", "b/"]));
    assert_eq!(g.block.add_text, "");
    assert!(!exclusions_saving(&w));
}

#[test]
fn the_block_is_inert_until_the_server_has_told_the_list() {
    let mut w = with_databases();
    let g = view(&w).global_exclusions;
    assert!(!g.loaded && g.read_only);
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "b/".into(),
    });
    w.send(Ev::ServerGlobalExcludePresetAdded { server: SRV.into() });
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_second_edit_before_the_answer_sends_nothing() {
    let mut w = with_exclusions(&["a/"], None);
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "b/".into(),
    });
    assert_eq!(requests(&w.drain_commands()).len(), 1);
    assert!(exclusions_saving(&w));
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "c/".into(),
    });
    w.send(Ev::ServerGlobalExcludeRemoved {
        server: SRV.into(),
        index: 0,
    });
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn removing_or_the_preset_does_not_wipe_typed_text() {
    let mut w = with_exclusions(&["a/"], None);
    w.send(Ev::ServerGlobalExcludeTextEdited {
        server: SRV.into(),
        text: "typed/".into(),
    });
    w.send(Ev::ServerGlobalExcludeRemoved {
        server: SRV.into(),
        index: 0,
    });
    let sent = requests(&w.drain_commands());
    respond(&mut w, sent[0].clone(), Ok(exclusions(&[], None)));
    assert_eq!(view(&w).global_exclusions.block.add_text, "typed/");
}

#[test]
fn a_pattern_the_core_check_refuses_stays_in_the_field_and_sends_nothing() {
    let mut w = with_exclusions(&["a/"], None);
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "[".into(),
    });
    assert!(requests(&w.drain_commands()).is_empty());
    let g = view(&w).global_exclusions;
    assert_eq!(
        g.block.error.unwrap().id,
        "settings-error-global-exclusion-invalid"
    );
    assert_eq!(g.block.add_text, "[");
    assert!(!exclusions_saving(&w));
}

#[test]
fn a_blank_or_repeated_pattern_sends_nothing() {
    let mut w = with_exclusions(&["a/"], None);
    for pattern in ["  ", "a/"] {
        w.send(Ev::ServerGlobalExcludeAdded {
            server: SRV.into(),
            pattern: pattern.into(),
        });
    }
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn the_servers_400_at_the_added_pattern_is_the_add_fields_error() {
    let mut w = with_exclusions(&["a/"], None);
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "b/".into(),
    });
    let sent = requests(&w.drain_commands());
    respond(
        &mut w,
        sent[0].clone(),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "patterns[1]".into(),
            problem: "server dislikes it".into(),
        }])),
    );
    let g = view(&w).global_exclusions;
    let error = g.block.error.unwrap();
    assert_eq!(error.id, "settings-error-global-exclusion-invalid");
    assert!(
        error
            .args
            .iter()
            .any(|(k, v)| *k == "pattern" && format!("{v:?}").contains("b/"))
    );
    assert_eq!(g.block.add_text, "b/");
    assert_eq!(g.block.patterns, patterns(&["a/"]));
    assert_eq!(g.pattern_errors, vec![None]);
    assert!(!exclusions_saving(&w));
    assert!(view(&w).field_errors.is_empty());
}

#[test]
fn the_servers_400_at_a_listed_pattern_marks_its_row() {
    let mut w = with_exclusions(&["a/", "c/"], None);
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "b/".into(),
    });
    let sent = requests(&w.drain_commands());
    respond(
        &mut w,
        sent[0].clone(),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "patterns[1]".into(),
            problem: "bad".into(),
        }])),
    );
    let g = view(&w).global_exclusions;
    assert_eq!(g.pattern_errors, vec![None, Some("bad".into())]);
    assert!(g.block.error.is_none());
    // the next change clears the problems
    w.send(Ev::ServerGlobalExcludeRemoved {
        server: SRV.into(),
        index: 0,
    });
    assert_eq!(view(&w).global_exclusions.pattern_errors, vec![None, None]);
}

#[test]
fn removing_a_pattern_and_the_preset_send_the_changed_list() {
    let mut w = with_exclusions(&["a/", "node_modules/"], None);
    w.send(Ev::ServerGlobalExcludeRemoved {
        server: SRV.into(),
        index: 0,
    });
    w.send(Ev::ServerGlobalExcludeRemoved {
        server: SRV.into(),
        index: 9,
    });
    let sent = requests(&w.drain_commands());
    assert_eq!(sent, vec![Action::SetExclude(patterns(&["node_modules/"]))]);
    respond(
        &mut w,
        sent[0].clone(),
        Ok(exclusions(&["node_modules/"], None)),
    );
    w.send(Ev::ServerGlobalExcludePresetAdded { server: SRV.into() });
    let sent = requests(&w.drain_commands());
    let Action::SetExclude(list) = &sent[0] else {
        panic!("expected a PUT, got {sent:?}");
    };
    // the preset in its order, after what was there, without a repeat
    assert_eq!(list[0], "node_modules/");
    assert_eq!(list[1], ".git/");
    assert_eq!(list.len(), 13);
}

#[test]
fn a_managed_list_is_read_only_with_the_reason_and_sends_nothing() {
    for (by, reason) in [
        (ManagedBy::Seed, "settings-global-exclusions-managed-seed"),
        (ManagedBy::Env, "settings-global-exclusions-managed-env"),
    ] {
        let mut w = with_exclusions(&["a/"], Some(by));
        let g = view(&w).global_exclusions;
        assert!(g.read_only);
        assert_eq!(g.managed_by, Some(by));
        assert_eq!(g.managed_reason.unwrap().id, reason);
        w.send(Ev::ServerGlobalExcludeAdded {
            server: SRV.into(),
            pattern: "b/".into(),
        });
        w.send(Ev::ServerGlobalExcludeRemoved {
            server: SRV.into(),
            index: 0,
        });
        w.send(Ev::ServerGlobalExcludePresetAdded { server: SRV.into() });
        assert!(requests(&w.drain_commands()).is_empty());
        assert_eq!(view(&w).global_exclusions.block.error.unwrap().id, reason);
    }
}

#[test]
fn a_failed_exclusion_call_says_why() {
    let mut w = with_exclusions(&["a/"], None);
    w.send(Ev::ServerGlobalExcludeRemoved {
        server: SRV.into(),
        index: 0,
    });
    let sent = requests(&w.drain_commands());
    respond(&mut w, sent[0].clone(), Err(AdminFailure::NotAllowed));
    assert_eq!(
        view(&w).global_exclusions.block.error.unwrap().id,
        "settings-admin-error-not-allowed"
    );
    // the list is read again, so that a changed `managed_by` shows
    let follow = requests(&w.drain_commands());
    assert_eq!(follow, vec![Action::GetExclude]);
    assert!(!exclusions_saving(&w));
    // the re-read keeps the reason the change failed
    respond(&mut w, Action::GetExclude, Ok(exclusions(&["a/"], None)));
    assert_eq!(
        view(&w).global_exclusions.block.error.unwrap().id,
        "settings-admin-error-not-allowed"
    );
}

#[test]
fn update_all_now_triggers_an_update_of_every_database() {
    let mut w = with_exclusions(&["a/"], None);
    w.send(Ev::ServerGlobalExcludeUpdateAllRequested { server: SRV.into() });
    let mut sent = requests(&w.drain_commands());
    sent.sort_by_key(|a| format!("{a:?}"));
    assert_eq!(
        sent,
        vec![
            Action::TriggerUpdate {
                name: "docs".into()
            },
            Action::TriggerUpdate {
                name: "main".into()
            },
            Action::TriggerUpdate {
                name: "notes".into()
            },
        ]
    );
    // all are queued now: nothing more can start
    assert!(!view(&w).global_exclusions.block.update_all_enabled);
    w.send(Ev::ServerGlobalExcludeUpdateAllRequested { server: SRV.into() });
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_roots_use_global_exclusions_switch_round_trips_in_the_definition() {
    let mut w = with_databases();
    let mut changed = spec("notes");
    assert!(db_view(&w, "notes").spec.roots[0].global_exclude);
    changed.roots[0].global_exclude = false;
    w.send(Ev::ServerDatabaseReplaced {
        server: SRV.into(),
        spec: changed.clone(),
    });
    assert_eq!(
        requests(&w.drain_commands())[0],
        Action::Replace(changed.clone())
    );
    let mut listed_notes = listed("notes", None);
    listed_notes.spec = changed.clone();
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![listed_notes])),
    );
    assert!(!db_view(&w, "notes").spec.roots[0].global_exclude);
}

#[test]
fn a_read_of_the_list_does_not_end_a_change_in_flight() {
    let mut w = with_exclusions(&["a/"], None);
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "b/".into(),
    });
    assert_eq!(requests(&w.drain_commands()).len(), 1);
    respond(&mut w, Action::GetExclude, Ok(exclusions(&["a/"], None)));
    assert!(exclusions_saving(&w));
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "c/".into(),
    });
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_problem_that_names_no_pattern_is_shown_without_one() {
    let mut w = with_exclusions(&["a/"], None);
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "b/".into(),
    });
    let sent = requests(&w.drain_commands());
    respond(
        &mut w,
        sent[0].clone(),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "patterns".into(),
            problem: "odd".into(),
        }])),
    );
    assert_eq!(
        view(&w).global_exclusions.block.error.unwrap().id,
        "settings-admin-error-invalid"
    );
}

#[test]
fn a_saved_definition_is_counted_so_the_form_knows_its_answer_came() {
    let mut w = with_databases();
    assert_eq!(view(&w).saved, 0);
    respond(
        &mut w,
        Action::Replace(spec("notes")),
        Ok(AdminOutcome::Done),
    );
    assert_eq!(view(&w).saved, 1);
    respond(
        &mut w,
        Action::Create(spec("fresh")),
        Ok(AdminOutcome::Done),
    );
    assert_eq!(view(&w).saved, 2);
    // a refusal and other changes are not saves
    respond(
        &mut w,
        Action::Replace(spec("notes")),
        Ok(AdminOutcome::Rejected(vec![])),
    );
    respond(
        &mut w,
        Action::Delete {
            name: "notes".into(),
        },
        Ok(AdminOutcome::Done),
    );
    assert_eq!(view(&w).saved, 2);
}

fn exclusions_error_id(w: &SettingsWindow) -> Option<&'static str> {
    view(w).global_exclusions.block.error.map(|e| e.id)
}

#[test]
fn editing_the_add_field_clears_an_error_about_it() {
    let mut w = with_databases();
    respond(
        &mut w,
        Action::GetExclude,
        Ok(AdminOutcome::ServerExclusions(ServerGlobalExclusions {
            patterns: vec![],
            managed_by: None,
        })),
    );
    // refused by the core check
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "[".into(),
    });
    assert!(exclusions_error_id(&w).is_some());
    w.send(Ev::ServerGlobalExcludeTextEdited {
        server: SRV.into(),
        text: String::new(),
    });
    assert_eq!(exclusions_error_id(&w), None);

    // refused by the Server's 400 on the added pattern
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "bad".into(),
    });
    respond(
        &mut w,
        Action::SetExclude(vec!["bad".into()]),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "patterns[0]".into(),
            problem: "no".into(),
        }])),
    );
    assert!(exclusions_error_id(&w).is_some());
    w.send(Ev::ServerGlobalExcludeTextEdited {
        server: SRV.into(),
        text: "ba".into(),
    });
    assert_eq!(exclusions_error_id(&w), None);
}

#[test]
fn editing_the_add_field_keeps_an_error_about_the_list_or_a_call() {
    let mut w = with_databases();
    respond(
        &mut w,
        Action::GetExclude,
        Ok(AdminOutcome::ServerExclusions(ServerGlobalExclusions {
            patterns: vec!["a/".into()],
            managed_by: Some(ManagedBy::Seed),
        })),
    );
    // removing from a managed list shows the reason
    w.send(Ev::ServerGlobalExcludeRemoved {
        server: SRV.into(),
        index: 0,
    });
    let reason = exclusions_error_id(&w);
    assert_eq!(reason, Some("settings-global-exclusions-managed-seed"));
    w.send(Ev::ServerGlobalExcludeTextEdited {
        server: SRV.into(),
        text: "x".into(),
    });
    assert_eq!(exclusions_error_id(&w), reason);

    // a failed call
    respond(&mut w, Action::GetExclude, Err(AdminFailure::Unreachable));
    let failed = exclusions_error_id(&w);
    assert_eq!(failed, Some("settings-admin-error-unreachable"));
    w.send(Ev::ServerGlobalExcludeTextEdited {
        server: SRV.into(),
        text: "y".into(),
    });
    assert_eq!(exclusions_error_id(&w), failed);
}

fn finish_notes(w: &mut SettingsWindow, at_s: u64) {
    w.send(Ev::ServerUpdateFinished {
        server: SRV.into(),
        database: "notes".into(),
        outcome: locate64_core::UpdateOutcome::Succeeded,
        now: at(at_s),
    });
}

fn trigger_notes(w: &mut SettingsWindow) -> Action {
    w.send(Ev::ServerUpdateTriggered {
        server: SRV.into(),
        database: "notes".into(),
    });
    let trigger = Action::TriggerUpdate {
        name: "notes".into(),
    };
    assert_eq!(requests(&w.drain_commands()), vec![trigger.clone()]);
    trigger
}

fn idle_status(w: &mut SettingsWindow) {
    respond(
        w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![status(
            "notes",
            ServerUpdateState::Idle,
        )])),
    );
}

fn notes_history() -> Action {
    Action::History {
        name: "notes".into(),
    }
}

#[test]
fn an_update_that_ends_before_the_reply_does_not_leave_the_row_queued() {
    let mut w = with_databases();
    let trigger = trigger_notes(&mut w);
    finish_notes(&mut w, 1);
    assert_eq!(
        requests(&w.drain_commands()),
        vec![notes_history(), Action::Status]
    );
    respond(
        &mut w,
        trigger,
        Ok(AdminOutcome::UpdateStarted(ServerUpdateState::Queued)),
    );
    assert_eq!(requests(&w.drain_commands()), vec![Action::Status]);
    assert_eq!(db_view(&w, "notes").state, Some(ServerUpdateState::Idle));
    assert!(db_view(&w, "notes").update.line.is_none());
    // the status that follows settles the row without a second history call
    idle_status(&mut w);
    assert_eq!(requests(&w.drain_commands()), vec![]);
    assert_eq!(db_view(&w, "notes").state, Some(ServerUpdateState::Idle));
}

#[test]
fn an_update_that_ends_after_the_reply_asks_for_status_and_history() {
    let mut w = with_databases();
    let trigger = trigger_notes(&mut w);
    respond(
        &mut w,
        trigger,
        Ok(AdminOutcome::UpdateStarted(ServerUpdateState::Queued)),
    );
    assert_eq!(requests(&w.drain_commands()), vec![]);
    finish_notes(&mut w, 1);
    assert_eq!(
        requests(&w.drain_commands()),
        vec![notes_history(), Action::Status]
    );
    assert_eq!(db_view(&w, "notes").state, Some(ServerUpdateState::Idle));
    idle_status(&mut w);
    assert_eq!(requests(&w.drain_commands()), vec![]);
    assert_eq!(db_view(&w, "notes").state, Some(ServerUpdateState::Idle));
}

#[test]
fn a_poll_that_saw_the_end_first_leaves_the_finish_without_a_second_history_call() {
    let mut w = with_databases();
    trigger_notes(&mut w);
    poll(&mut w, ServerUpdateState::Running, 1);
    w.send(Ev::ServerUpdateProgressRequested {
        server: SRV.into(),
        now: at(2),
    });
    w.drain_commands();
    idle_status(&mut w);
    // the poll's reply asked for the history
    assert_eq!(requests(&w.drain_commands()), vec![notes_history()]);
    finish_notes(&mut w, 3);
    assert_eq!(requests(&w.drain_commands()), vec![Action::Status]);
}

#[test]
fn a_status_that_settled_the_row_before_the_reply_does_not_hide_the_running_update() {
    let mut w = with_databases();
    let trigger = trigger_notes(&mut w);
    // race (a): a status read answered before the Server queued the Update
    idle_status(&mut w);
    w.drain_commands();
    respond(
        &mut w,
        trigger,
        Ok(AdminOutcome::UpdateStarted(ServerUpdateState::Queued)),
    );
    assert_eq!(requests(&w.drain_commands()), vec![Action::Status]);
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![status(
            "notes",
            ServerUpdateState::Running,
        )])),
    );
    assert_eq!(db_view(&w, "notes").state, Some(ServerUpdateState::Running));
    assert!(db_view(&w, "notes").update.line.is_some());
}

#[test]
fn a_scheduled_update_that_ends_with_the_row_idle_asks_for_status_and_history() {
    let mut w = with_databases();
    finish_notes(&mut w, 1);
    assert_eq!(
        requests(&w.drain_commands()),
        vec![notes_history(), Action::Status]
    );
}

// ---- The Server's state changed under the window (web-ui-polish/04) ----

use locate64_core::settings_window::{
    AccessAction, AccessPrincipal, GuestAccessAction, ServerConfigPart,
};

/// Whether the Global exclusions are marked "Saving…".
fn exclusions_saving(w: &SettingsWindow) -> bool {
    let key = SavedKey::ServerExclusions { server: SRV.into() };
    w.view().mark(&key) == Some(SaveMark::Saving)
}

fn admin_requests(cmds: &[Cmd]) -> Vec<AdminAction> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::AdminRequest { action, .. } => Some(action.clone()),
            _ => None,
        })
        .collect()
}

fn changed(w: &mut SettingsWindow, part: ServerConfigPart) -> Vec<Cmd> {
    w.send(Ev::ServerConfigChanged {
        server: SRV.into(),
        part,
        database: None,
    });
    w.drain_commands()
}

#[test]
fn a_change_of_the_databases_lists_them_again_once_they_were_listed() {
    let mut w = with_databases();
    let cmds = changed(&mut w, ServerConfigPart::Databases);
    assert_eq!(
        requests(&cmds),
        vec![Action::List, Action::Status, Action::GetExclude]
    );
    // the Admin never opened the section: it lists them when it opens
    let mut fresh = window();
    assert_eq!(
        admin_requests(&changed(&mut fresh, ServerConfigPart::Databases)),
        vec![]
    );
}

#[test]
fn a_change_of_the_users_lists_them_again() {
    let mut w = window();
    assert_eq!(
        admin_requests(&changed(&mut w, ServerConfigPart::Users)),
        vec![AdminAction::ListUsers]
    );
}

#[test]
fn a_change_of_the_settings_reads_the_guest_access_switch_again() {
    let mut w = window();
    assert_eq!(
        admin_requests(&changed(&mut w, ServerConfigPart::Settings)),
        vec![AdminAction::GuestAccess(GuestAccessAction::Get)]
    );
}

#[test]
fn a_change_of_the_access_rules_lists_the_selected_principals_rules_again() {
    let mut w = window();
    assert_eq!(
        admin_requests(&changed(&mut w, ServerConfigPart::Access)),
        vec![]
    );
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    w.drain_commands();
    let wanted = admin_requests(&changed(&mut w, ServerConfigPart::Access));
    assert_eq!(
        wanted,
        vec![AdminAction::Access(AccessAction::ListRules {
            who: AccessPrincipal::User("ann".into())
        })]
    );
}

#[test]
fn a_change_of_the_databases_lists_the_access_pickers_databases_again() {
    let mut w = window();
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    w.drain_commands();
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Access(AccessAction::ListDatabases),
        result: Ok(AdminOutcome::Databases(vec!["main".into()])),
    });
    w.drain_commands();
    let wanted = admin_requests(&changed(&mut w, ServerConfigPart::Databases));
    assert!(wanted.contains(&AdminAction::Access(AccessAction::ListDatabases)));
}
