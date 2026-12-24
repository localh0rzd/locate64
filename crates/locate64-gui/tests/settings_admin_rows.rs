//! The Admin → Databases part of the Settings window as flat lines, and the
//! model events (or form edits) their controls stand for.

use locate64_core::TransformPreset;
use locate64_core::settings_window::{
    AdminAction, AdminCall, AdminFailure, AdminOutcome, ManagedBy, Platform, PublicUrlAction,
    ServerDatabase, ServerDatabaseAction as Action, ServerDatabaseSpec, ServerDatabaseStatus,
    ServerFieldProblem, ServerGlobalExclusions, ServerRootSpec, ServerUpdateState, SettingsWindow,
    SettingsWindowEvent as Ev, TRANSFORM_CHOICES,
};
use locate64_gui::settings_admin_rows::{Act, AdminKind, AdminRef, AdminRow, AdminUi};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn spec(name: &str) -> ServerDatabaseSpec {
    ServerDatabaseSpec {
        name: name.into(),
        transform: None,
        one_filesystem: true,
        schedule: None,
        roots: vec![ServerRootSpec {
            scan_path: format!("/scan/{name}"),
            published_path: format!("/pub/{name}"),
            exclude: vec!["*.tmp".into()],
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

fn respond(w: &mut SettingsWindow, action: Action, result: Result<AdminOutcome, AdminFailure>) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(action),
        result,
    });
}

/// `main` (seed-managed) and `notes` listed, `notes` idle, two global patterns.
fn window() -> SettingsWindow {
    let mut w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    w.drain_commands();
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![
            listed("main", Some(ManagedBy::Seed)),
            listed("notes", None),
        ])),
    );
    respond(
        &mut w,
        Action::GetExclude,
        Ok(AdminOutcome::ServerExclusions(ServerGlobalExclusions {
            patterns: vec!["node_modules/".into(), ".git/".into()],
            managed_by: None,
        })),
    );
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![
            ServerDatabaseStatus {
                name: "notes".into(),
                state: ServerUpdateState::Idle,
                last_updated: Some(1_700_000_000),
                entries: 1234,
                progress: None,
            },
        ])),
    );
    w.drain_commands();
    w
}

fn find(
    lines: &[(AdminRef, locate64_gui::settings_admin_rows::AdminLine)],
    row: AdminRow,
) -> usize {
    lines
        .iter()
        .position(|(r, _)| r.row == row)
        .unwrap_or_else(|| panic!("no line for {row:?}"))
}

fn target(row: AdminRow) -> AdminRef {
    AdminRef {
        server: SRV.into(),
        row,
    }
}

#[test]
fn there_are_no_lines_without_an_administered_server() {
    let w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    let mut ui = AdminUi::default();
    assert!(ui.lines(&w.view()).is_empty());
}

#[test]
fn a_server_is_flattened_into_lines_in_display_order() {
    let w = window();
    let mut ui = AdminUi::default();
    let lines = ui.lines(&w.view());
    let kinds: Vec<AdminKind> = lines.iter().map(|(_, l)| l.kind).collect();
    assert_eq!(
        kinds,
        [
            AdminKind::Server,
            AdminKind::PublicUrl,
            AdminKind::GlobalHeader,
            AdminKind::GlobalPattern,
            AdminKind::GlobalPattern,
            AdminKind::GlobalTools,
            AdminKind::Database,
            AdminKind::Root,
            AdminKind::Update,
            AdminKind::History,
            AdminKind::Database,
            AdminKind::Root,
            AdminKind::Update,
            AdminKind::History,
            AdminKind::NewDatabase,
        ]
    );
    assert_eq!(lines[0].1.text, SRV);
    assert_eq!(lines[3].1.text, "node_modules/");
    let notes = &lines[find(&lines, AdminRow::Database("notes".into()))].1;
    assert_eq!(notes.text, "notes");
    assert!(notes.note.starts_with("Idle"), "{}", notes.note);
    assert!(notes.note.contains("1,234"), "{}", notes.note);
    assert!(notes.enabled);
}

#[test]
fn a_managed_database_is_read_only_with_its_reason() {
    let w = window();
    let lines = AdminUi::default().lines(&w.view());
    let main = &lines[find(&lines, AdminRow::Database("main".into()))].1;
    assert!(!main.enabled);
    assert_eq!(
        main.reason,
        "Set by the seed file; changes here would be overwritten."
    );
    // its definition is read-only, but its schedule is free: the form opens
    let mut ui = AdminUi::default();
    let v = w.view();
    assert!(main.enabled_extra);
    assert_eq!(
        ui.act(&target(AdminRow::Database("main".into())), Act::Edit, &v),
        None
    );
    assert!(ui.draft().is_some());
}

#[test]
fn a_managed_global_list_is_read_only_with_its_reason() {
    let mut w = window();
    respond(
        &mut w,
        Action::GetExclude,
        Ok(AdminOutcome::ServerExclusions(ServerGlobalExclusions {
            patterns: vec!["a/".into()],
            managed_by: Some(ManagedBy::Env),
        })),
    );
    let lines = AdminUi::default().lines(&w.view());
    let header = &lines[find(&lines, AdminRow::GlobalHeader)].1;
    assert_eq!(
        header.reason,
        "Set by an environment variable; changes here would be overwritten."
    );
    assert!(!lines[find(&lines, AdminRow::GlobalPattern(0))].1.enabled);
    assert!(!lines[find(&lines, AdminRow::GlobalTools)].1.enabled);
}

#[test]
fn a_patterns_problem_shows_on_its_row() {
    let mut w = window();
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "bad".into(),
    });
    respond(
        &mut w,
        Action::SetExclude(vec!["node_modules/".into(), ".git/".into(), "bad".into()]),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "patterns[1]".into(),
            problem: "unclosed".into(),
        }])),
    );
    let lines = AdminUi::default().lines(&w.view());
    assert_eq!(
        lines[find(&lines, AdminRow::GlobalPattern(1))].1.error,
        "unclosed"
    );
    assert_eq!(lines[find(&lines, AdminRow::GlobalPattern(0))].1.error, "");
}

#[test]
fn the_global_block_controls_send_the_servers_events() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    let act = |ui: &mut AdminUi, row, a| ui.act(&target(row), a, &v);
    assert_eq!(
        act(&mut ui, AdminRow::GlobalPattern(1), Act::Remove),
        Some(Ev::ServerGlobalExcludeRemoved {
            server: SRV.into(),
            index: 1
        })
    );
    assert_eq!(
        act(&mut ui, AdminRow::GlobalTools, Act::Add("x/".into())),
        Some(Ev::ServerGlobalExcludeAdded {
            server: SRV.into(),
            pattern: "x/".into()
        })
    );
    assert_eq!(
        act(&mut ui, AdminRow::GlobalTools, Act::Edited("y".into())),
        Some(Ev::ServerGlobalExcludeTextEdited {
            server: SRV.into(),
            text: "y".into()
        })
    );
    assert_eq!(
        act(&mut ui, AdminRow::GlobalTools, Act::Preset),
        Some(Ev::ServerGlobalExcludePresetAdded { server: SRV.into() })
    );
    assert_eq!(
        act(&mut ui, AdminRow::GlobalTools, Act::UpdateAll),
        Some(Ev::ServerGlobalExcludeUpdateAllRequested { server: SRV.into() })
    );
    assert_eq!(
        act(&mut ui, AdminRow::Server, Act::Refresh),
        Some(Ev::ServerDatabasesRequested { server: SRV.into() })
    );
    assert_eq!(
        act(&mut ui, AdminRow::Update("notes".into()), Act::UpdateNow),
        Some(Ev::ServerUpdateTriggered {
            server: SRV.into(),
            database: "notes".into()
        })
    );
    // a control that does not belong to its line does nothing
    assert_eq!(act(&mut ui, AdminRow::Server, Act::Remove), None);
}

#[test]
fn deleting_asks_first_and_the_answer_is_sent() {
    let mut w = window();
    let mut ui = AdminUi::default();
    let ev = ui
        .act(
            &target(AdminRow::Database("notes".into())),
            Act::Delete,
            &w.view(),
        )
        .unwrap();
    assert_eq!(
        ev,
        Ev::ServerDatabaseDeleteRequested {
            server: SRV.into(),
            name: "notes".into()
        }
    );
    w.send(ev);
    let v = w.view();
    let lines = ui.lines(&v);
    let confirm = &lines[find(&lines, AdminRow::DeleteConfirm("notes".into()))].1;
    assert_eq!(confirm.kind, AdminKind::DeleteConfirm);
    assert_eq!(
        ui.act(
            &target(AdminRow::DeleteConfirm("notes".into())),
            Act::Confirm,
            &v
        ),
        Some(Ev::ServerDatabaseDeleteConfirmed { server: SRV.into() })
    );
    assert_eq!(
        ui.act(
            &target(AdminRow::DeleteConfirm("notes".into())),
            Act::Keep,
            &v
        ),
        Some(Ev::ServerDatabaseDeleteCancelled { server: SRV.into() })
    );
}

#[test]
fn the_new_database_form_round_trips_a_root_and_its_global_switch() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    assert_eq!(ui.act(&target(AdminRow::NewDatabase), Act::New, &v), None);
    let lines = ui.lines(&v);
    let kinds: Vec<AdminKind> = lines
        .iter()
        .skip_while(|(_, l)| l.kind != AdminKind::NewDatabase)
        .map(|(_, l)| l.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            AdminKind::NewDatabase,
            AdminKind::FormHeader,
            AdminKind::FormName,
            AdminKind::FormSchedule,
            AdminKind::FormTransform,
            AdminKind::FormOneFilesystem,
            AdminKind::FormScan,
            AdminKind::FormPublished,
            AdminKind::FormGlobal,
            AdminKind::FormRootTools,
            AdminKind::FormTools,
        ]
    );
    assert!(lines[find(&lines, AdminRow::FormGlobal(0))].1.checked);
    let edit = |ui: &mut AdminUi, row, a| ui.act(&target(row), a, &v);
    edit(&mut ui, AdminRow::FormName, Act::Edited(" fresh ".into()));
    edit(&mut ui, AdminRow::FormScan(0), Act::Edited("/data".into()));
    edit(&mut ui, AdminRow::FormGlobal(0), Act::Toggled(false));
    edit(
        &mut ui,
        AdminRow::FormRootTools(0),
        Act::Add("*.bak".into()),
    );
    edit(
        &mut ui,
        AdminRow::FormSchedule,
        Act::Edited("every 6h".into()),
    );
    let ev = edit(&mut ui, AdminRow::FormTools, Act::Save).unwrap();
    assert_eq!(
        ev,
        Ev::ServerDatabaseCreated {
            server: SRV.into(),
            spec: ServerDatabaseSpec {
                name: "fresh".into(),
                transform: None,
                one_filesystem: true,
                schedule: Some("every 6h".into()),
                roots: vec![ServerRootSpec {
                    scan_path: "/data".into(),
                    // left empty: it follows the Scan path
                    published_path: "/data".into(),
                    exclude: vec!["*.bak".into()],
                    global_exclude: false,
                }],
            },
        }
    );
}

#[test]
fn editing_a_database_starts_from_its_definition_and_replaces_it() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::Database("notes".into())), Act::Edit, &v);
    let lines = ui.lines(&v);
    // the name is fixed while editing
    assert!(!lines[find(&lines, AdminRow::FormName)].1.enabled);
    assert_eq!(
        lines[find(&lines, AdminRow::FormScan(0))].1.text,
        "/scan/notes"
    );
    assert_eq!(
        lines[find(&lines, AdminRow::FormExclude(0, 0))].1.text,
        "*.tmp"
    );
    ui.act(&target(AdminRow::FormExclude(0, 0)), Act::Remove, &v);
    ui.act(&target(AdminRow::FormGlobal(0)), Act::Toggled(false), &v);
    let ev = ui.act(&target(AdminRow::FormTools), Act::Save, &v).unwrap();
    let mut expected = spec("notes");
    expected.roots[0].exclude.clear();
    expected.roots[0].global_exclude = false;
    assert_eq!(
        ev,
        Ev::ServerDatabaseReplaced {
            server: SRV.into(),
            spec: expected
        }
    );
}

#[test]
fn roots_are_added_and_removed_in_the_form() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::NewDatabase), Act::New, &v);
    ui.act(&target(AdminRow::FormTools), Act::AddRoot, &v);
    let lines = ui.lines(&v);
    find(&lines, AdminRow::FormScan(1));
    ui.act(&target(AdminRow::FormScan(0)), Act::Remove, &v);
    let lines = ui.lines(&v);
    assert!(lines.iter().all(|(r, _)| r.row != AdminRow::FormScan(1)));
    find(&lines, AdminRow::FormScan(0));
}

#[test]
fn the_servers_field_problems_show_under_their_fields() {
    let mut w = window();
    let mut ui = AdminUi::default();
    ui.act(
        &target(AdminRow::Database("notes".into())),
        Act::Edit,
        &w.view(),
    );
    let saved = ui
        .act(&target(AdminRow::FormTools), Act::Save, &w.view())
        .unwrap();
    w.send(saved);
    respond(
        &mut w,
        Action::Replace(spec("notes")),
        Ok(AdminOutcome::Rejected(vec![
            ServerFieldProblem {
                field: "roots[0].scan_path".into(),
                problem: "relative".into(),
            },
            ServerFieldProblem {
                field: "schedule".into(),
                problem: "bad".into(),
            },
            ServerFieldProblem {
                field: "roots".into(),
                problem: "none".into(),
            },
        ])),
    );
    let lines = ui.lines(&w.view());
    assert_eq!(
        lines[find(&lines, AdminRow::FormScan(0))].1.error,
        "relative"
    );
    assert_eq!(lines[find(&lines, AdminRow::FormSchedule)].1.error, "bad");
    // a problem with no field of its own is not lost
    assert!(
        lines[find(&lines, AdminRow::FormTools)]
            .1
            .error
            .contains("none")
    );
    // the form stays open for another try
    assert!(ui.draft().is_some());
    assert!(lines[find(&lines, AdminRow::FormTools)].1.enabled);
}

#[test]
fn the_form_closes_when_the_server_accepts_the_save_whatever_it_lists() {
    let mut w = window();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::NewDatabase), Act::New, &w.view());
    ui.act(
        &target(AdminRow::FormName),
        Act::Edited("fresh".into()),
        &w.view(),
    );
    ui.act(
        &target(AdminRow::FormScan(0)),
        Act::Edited("/f".into()),
        &w.view(),
    );
    let ev = ui
        .act(&target(AdminRow::FormTools), Act::Save, &w.view())
        .unwrap();
    let Ev::ServerDatabaseCreated { spec: saved, .. } = ev.clone() else {
        panic!()
    };
    w.send(ev);
    ui.lines(&w.view());
    assert!(ui.draft().is_some(), "the answer is not in yet");
    respond(&mut w, Action::Create(saved), Ok(AdminOutcome::Done));
    // the Server listed it normalised, not as sent
    let lines = ui.lines(&w.view());
    assert!(ui.draft().is_none());
    assert!(lines.iter().all(|(_, l)| l.kind != AdminKind::FormTools));
}

#[test]
fn an_unchanged_edit_stays_open_until_the_answer_so_a_refusal_has_its_form() {
    let mut w = window();
    let mut ui = AdminUi::default();
    ui.act(
        &target(AdminRow::Database("notes".into())),
        Act::Edit,
        &w.view(),
    );
    let ev = ui
        .act(&target(AdminRow::FormTools), Act::Save, &w.view())
        .unwrap();
    w.send(ev);
    ui.lines(&w.view());
    assert!(ui.draft().is_some());
    respond(
        &mut w,
        Action::Replace(spec("notes")),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "schedule".into(),
            problem: "bad".into(),
        }])),
    );
    let lines = ui.lines(&w.view());
    assert_eq!(lines[find(&lines, AdminRow::FormSchedule)].1.error, "bad");
}

#[test]
fn the_transform_is_chosen_from_the_presets_or_a_custom_id() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::NewDatabase), Act::New, &v);
    ui.act(&target(AdminRow::FormName), Act::Edited("t".into()), &v);
    ui.act(&target(AdminRow::FormScan(0)), Act::Edited("/t".into()), &v);
    let saved = |ui: &mut AdminUi| match ui.act(&target(AdminRow::FormTools), Act::Save, &v) {
        Some(Ev::ServerDatabaseCreated { spec, .. }) => spec.transform,
        other => panic!("{other:?}"),
    };
    let index = |p: TransformPreset| TRANSFORM_CHOICES.iter().position(|c| *c == p).unwrap();
    ui.act(
        &target(AdminRow::FormTransform),
        Act::Chosen(index(TransformPreset::AccentFolding)),
        &v,
    );
    let lines = ui.lines(&v);
    assert_eq!(
        lines[find(&lines, AdminRow::FormTransform)].1.choice,
        index(TransformPreset::AccentFolding)
    );
    assert_eq!(saved(&mut ui), Some("und-t-und-latn-d0-ascii".to_string()));
    ui.act(&target(AdminRow::FormTools), Act::Cancel, &v);
    // custom
    ui.act(&target(AdminRow::NewDatabase), Act::New, &v);
    ui.act(&target(AdminRow::FormName), Act::Edited("t".into()), &v);
    ui.act(&target(AdminRow::FormScan(0)), Act::Edited("/t".into()), &v);
    ui.act(
        &target(AdminRow::FormTransform),
        Act::Chosen(index(TransformPreset::Custom)),
        &v,
    );
    ui.act(
        &target(AdminRow::FormTransform),
        Act::Edited(" my-id ".into()),
        &v,
    );
    assert_eq!(saved(&mut ui), Some("my-id".to_string()));
}

#[test]
fn a_listed_transform_shows_as_its_preset_or_custom_id() {
    let mut w = window();
    let mut with = listed("notes", None);
    with.spec.transform = Some("odd-id".into());
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![with])),
    );
    let v = w.view();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::Database("notes".into())), Act::Edit, &v);
    let lines = ui.lines(&v);
    let t = &lines[find(&lines, AdminRow::FormTransform)].1;
    assert_eq!(TRANSFORM_CHOICES[t.choice], TransformPreset::Custom);
    assert_eq!(t.text, "odd-id");
    // saved as it was
    let Some(Ev::ServerDatabaseReplaced { spec, .. }) =
        ui.act(&target(AdminRow::FormTools), Act::Save, &v)
    else {
        panic!()
    };
    assert_eq!(spec.transform, Some("odd-id".to_string()));
}

#[test]
fn a_managed_database_edits_only_its_schedule() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::Database("main".into())), Act::Edit, &v);
    let lines = ui.lines(&v);
    let enabled = |row| lines[find(&lines, row)].1.enabled;
    assert!(enabled(AdminRow::FormSchedule));
    assert!(!enabled(AdminRow::FormScan(0)));
    assert!(!enabled(AdminRow::FormPublished(0)));
    assert!(!enabled(AdminRow::FormGlobal(0)));
    assert!(!enabled(AdminRow::FormExclude(0, 0)));
    assert!(!enabled(AdminRow::FormOneFilesystem));
    assert!(!enabled(AdminRow::FormTransform));
    assert!(!lines[find(&lines, AdminRow::FormTools)].1.enabled_extra);
    // the locked fields do not take edits; the schedule does
    ui.act(&target(AdminRow::FormScan(0)), Act::Edited("/x".into()), &v);
    ui.act(
        &target(AdminRow::FormSchedule),
        Act::Edited("every 6h".into()),
        &v,
    );
    let Some(Ev::ServerDatabaseReplaced { spec, .. }) =
        ui.act(&target(AdminRow::FormTools), Act::Save, &v)
    else {
        panic!()
    };
    let mut expected = self::spec("main");
    expected.schedule = Some("every 6h".into());
    assert_eq!(spec, expected);
}

#[test]
fn a_managed_schedule_is_read_only_with_its_reason() {
    let mut w = window();
    let mut both = listed("main", Some(ManagedBy::Seed));
    both.schedule_managed_by = Some(ManagedBy::Env);
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![both])),
    );
    let v = w.view();
    let mut ui = AdminUi::default();
    let lines = ui.lines(&v);
    // nothing of it can change: no form
    assert!(
        !lines[find(&lines, AdminRow::Database("main".into()))]
            .1
            .enabled_extra
    );
    assert_eq!(
        ui.act(&target(AdminRow::Database("main".into())), Act::Edit, &v),
        None
    );
    assert!(ui.draft().is_none());
    // a Database with a managed schedule only: the schedule is locked, with its reason
    let mut sched = listed("notes", None);
    sched.schedule_managed_by = Some(ManagedBy::Seed);
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![sched])),
    );
    let v = w.view();
    ui.act(&target(AdminRow::Database("notes".into())), Act::Edit, &v);
    let lines = ui.lines(&v);
    let schedule = &lines[find(&lines, AdminRow::FormSchedule)].1;
    assert!(!schedule.enabled);
    assert!(
        schedule
            .reason
            .starts_with("The schedule is set by the seed file")
    );
    ui.act(
        &target(AdminRow::FormSchedule),
        Act::Edited("every 1h".into()),
        &v,
    );
    let lines = ui.lines(&v);
    assert_eq!(lines[find(&lines, AdminRow::FormSchedule)].1.text, "");
}

#[test]
fn edit_and_new_wait_while_a_form_is_open() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::Database("notes".into())), Act::Edit, &v);
    ui.act(
        &target(AdminRow::FormName),
        Act::Edited("ignored".into()),
        &v,
    );
    ui.act(
        &target(AdminRow::FormScan(0)),
        Act::Edited("/changed".into()),
        &v,
    );
    let lines = ui.lines(&v);
    assert!(
        !lines[find(&lines, AdminRow::Database("notes".into()))]
            .1
            .enabled_extra
    );
    assert!(!lines[find(&lines, AdminRow::NewDatabase)].1.enabled);
    // another Edit does not replace the draft
    ui.act(&target(AdminRow::Database("notes".into())), Act::Edit, &v);
    let lines = ui.lines(&v);
    assert_eq!(
        lines[find(&lines, AdminRow::FormScan(0))].1.text,
        "/changed"
    );
}

#[test]
fn the_last_update_lists_its_path_errors_with_the_shared_wording() {
    use locate64_core::settings_window::{
        ServerPathProblem, ServerUpdateOutcome, ServerUpdateRecord, ServerUpdateTrigger,
    };
    let mut w = window();
    respond(
        &mut w,
        Action::History {
            name: "notes".into(),
        },
        Ok(AdminOutcome::ServerUpdateHistory {
            name: "notes".into(),
            records: vec![ServerUpdateRecord {
                started: 1_700_000_000,
                finished: 1_700_000_005,
                duration_ms: 5000,
                trigger: ServerUpdateTrigger::Manual,
                outcome: ServerUpdateOutcome::Succeeded {
                    entries: 10,
                    error_count: 7,
                    excluded_dirs: 312,
                    errors: (0..7)
                        .map(|i| ServerPathProblem {
                            path: format!("/p{i}"),
                            message: "denied".into(),
                        })
                        .collect(),
                },
                error_list: false,
            }],
        }),
    );
    let lines = AdminUi::default().lines(&w.view());
    let u = lines[find(&lines, AdminRow::Update("notes".into()))]
        .1
        .update
        .clone()
        .unwrap();
    assert!(u.last.contains("7 errors"), "{}", u.last);
    assert!(
        u.last.ends_with(", skipped 312 excluded directories"),
        "{}",
        u.last
    );
    let shown: Vec<&str> = u.last_errors.lines().collect();
    assert_eq!(shown.len(), 6);
    assert_eq!(shown[0], "/p0: denied");
    assert_eq!(shown[5], "\u{2026} and 2 more");
}

#[test]
fn a_status_call_waits_for_its_answer_before_the_next_poll() {
    let mut w = window();
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![
            ServerDatabaseStatus {
                name: "notes".into(),
                state: ServerUpdateState::Running,
                last_updated: None,
                entries: 0,
                progress: None,
            },
        ])),
    );
    let mut ui = AdminUi::default();
    assert_eq!(ui.progress_due(&w.view()), vec![SRV.to_string()]);
    assert!(ui.progress_due(&w.view()).is_empty());
    ui.observe(&Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(Action::Status),
        result: Ok(AdminOutcome::Done),
    });
    assert_eq!(ui.progress_due(&w.view()), vec![SRV.to_string()]);
}
#[test]
fn a_refused_save_keeps_the_form_and_cancel_closes_it() {
    let mut w = window();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::NewDatabase), Act::New, &w.view());
    let ev = ui
        .act(&target(AdminRow::FormTools), Act::Save, &w.view())
        .unwrap();
    w.send(ev); // no name: the model refuses with settings-databases-error-name
    let lines = ui.lines(&w.view());
    assert!(ui.draft().is_some());
    assert_eq!(
        lines[find(&lines, AdminRow::Server)].1.error,
        "Give the Database a name."
    );
    assert!(lines[find(&lines, AdminRow::FormTools)].1.enabled);
    ui.act(&target(AdminRow::FormTools), Act::Cancel, &w.view());
    assert!(ui.draft().is_none());
}

#[test]
fn each_administered_server_is_opened_once() {
    let w = window();
    let mut ui = AdminUi::default();
    assert_eq!(
        ui.sections_to_open(&w.view()),
        vec![
            Ev::ServerDatabasesRequested { server: SRV.into() },
            Ev::AdminPublicUrlRequested { server: SRV.into() },
        ]
    );
    assert!(ui.sections_to_open(&w.view()).is_empty());
}

fn public_url_answer(w: &mut SettingsWindow, outcome: Result<AdminOutcome, AdminFailure>) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::PublicUrl(PublicUrlAction::Get).call(),
        result: outcome,
    });
}

fn public_url_line(w: &SettingsWindow) -> locate64_gui::settings_admin_rows::AdminLine {
    let mut ui = AdminUi::default();
    let lines = ui.lines(&w.view());
    lines[find(&lines, AdminRow::PublicUrl)].1.clone()
}

#[test]
fn the_public_url_line_shows_the_servers_address_with_hint_and_warning() {
    let mut w = window();
    w.send(Ev::AdminPublicUrlRequested { server: SRV.into() });
    w.drain_commands();
    // not read yet: the field waits
    assert!(!public_url_line(&w).enabled);
    public_url_answer(
        &mut w,
        Ok(AdminOutcome::PublicUrl {
            url: Some("http://nas.lan:26464".into()),
            locked: false,
            warning_http: true,
        }),
    );
    let line = public_url_line(&w);
    assert_eq!(line.text, "http://nas.lan:26464");
    assert!(line.enabled);
    assert_eq!(
        line.note,
        "Used in links you copy. Leave empty to use the address in your browser."
    );
    assert!(line.reason.contains("http"), "{}", line.reason);
    assert_eq!(line.error, "");
}

#[test]
fn a_locked_public_url_is_read_only_with_its_reason_and_a_refusal_shows_under_it() {
    let mut w = window();
    w.send(Ev::AdminPublicUrlRequested { server: SRV.into() });
    w.drain_commands();
    public_url_answer(
        &mut w,
        Ok(AdminOutcome::PublicUrl {
            url: Some("https://example.com".into()),
            locked: true,
            warning_http: false,
        }),
    );
    let line = public_url_line(&w);
    assert!(!line.enabled);
    assert!(!line.reason.is_empty());
    // an Admin's edit that the Server refuses
    let mut w = window();
    w.send(Ev::AdminPublicUrlRequested { server: SRV.into() });
    w.drain_commands();
    public_url_answer(
        &mut w,
        Ok(AdminOutcome::PublicUrl {
            url: None,
            locked: false,
            warning_http: false,
        }),
    );
    w.send(Ev::AdminPublicUrlEdited {
        server: SRV.into(),
        url: "ftp://x".into(),
    });
    w.send(Ev::AdminPublicUrlSet {
        server: SRV.into(),
        url: "ftp://x".into(),
    });
    w.drain_commands();
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::PublicUrl(PublicUrlAction::Set {
            url: "ftp://x".into(),
        })
        .call(),
        result: Err(AdminFailure::PublicUrlScheme),
    });
    assert_eq!(
        public_url_line(&w).error,
        "The address must start with http:// or https://."
    );
}

#[test]
fn typing_in_the_public_url_field_tells_the_model() {
    let w = window();
    let mut ui = AdminUi::default();
    assert_eq!(
        ui.act(
            &target(AdminRow::PublicUrl),
            Act::Edited("https://e".into()),
            &w.view()
        ),
        Some(Ev::AdminPublicUrlEdited {
            server: SRV.into(),
            url: "https://e".into()
        })
    );
}

#[test]
fn the_public_url_line_says_saving_while_a_set_is_open() {
    let mut w = window();
    w.send(Ev::AdminPublicUrlRequested { server: SRV.into() });
    w.drain_commands();
    public_url_answer(
        &mut w,
        Ok(AdminOutcome::PublicUrl {
            url: Some("http://nas.lan".into()),
            locked: false,
            warning_http: true,
        }),
    );
    assert!(!public_url_line(&w).busy);
    w.send(Ev::AdminPublicUrlEdited {
        server: SRV.into(),
        url: "https://nas.lan".into(),
    });
    w.send(Ev::AdminPublicUrlSet {
        server: SRV.into(),
        url: "https://nas.lan".into(),
    });
    let line = public_url_line(&w);
    assert!(line.busy);
    assert_eq!(line.reason, "Saving\u{2026}");
}

#[test]
fn accepting_the_public_url_field_sends_the_address() {
    let w = window();
    let mut ui = AdminUi::default();
    assert_eq!(
        ui.act(
            &target(AdminRow::PublicUrl),
            Act::Add("https://example.com/files".into()),
            &w.view()
        ),
        Some(Ev::AdminPublicUrlSet {
            server: SRV.into(),
            url: "https://example.com/files".into()
        })
    );
}

#[test]
fn the_progress_timer_polls_only_servers_with_a_running_update() {
    use locate64_gui::settings_admin_rows::progress_servers;
    let mut w = window();
    assert!(progress_servers(&w.view()).is_empty());
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![
            ServerDatabaseStatus {
                name: "notes".into(),
                state: ServerUpdateState::Running,
                last_updated: None,
                entries: 0,
                progress: None,
            },
        ])),
    );
    assert_eq!(progress_servers(&w.view()), vec![SRV.to_string()]);
    let lines = AdminUi::default().lines(&w.view());
    let u = lines[find(&lines, AdminRow::Update("notes".into()))]
        .1
        .update
        .clone()
        .unwrap();
    assert!(!u.can_start);
    assert!(u.can_stop);
    assert!(!u.line.is_empty());
}

#[test]
fn stopping_an_update_sends_the_stop_event() {
    let mut w = window();
    respond(
        &mut w,
        Action::Status,
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![
            ServerDatabaseStatus {
                name: "notes".into(),
                state: ServerUpdateState::Running,
                last_updated: None,
                entries: 0,
                progress: None,
            },
        ])),
    );
    let mut ui = AdminUi::default();
    assert_eq!(
        ui.act(
            &target(AdminRow::Update("notes".into())),
            Act::Stop,
            &w.view()
        ),
        Some(Ev::ServerUpdateStopRequested {
            server: SRV.into(),
            database: "notes".into()
        })
    );
    // nothing runs on `main`
    assert_eq!(
        ui.act(
            &target(AdminRow::Update("main".into())),
            Act::Stop,
            &w.view()
        ),
        None
    );
}

#[test]
fn the_last_good_update_stays_beside_a_newer_failure() {
    use locate64_core::settings_window::{
        ServerUpdateOutcome, ServerUpdateRecord, ServerUpdateTrigger,
    };
    let record = |finished, outcome| ServerUpdateRecord {
        started: finished - 5,
        finished,
        duration_ms: 5000,
        trigger: ServerUpdateTrigger::Manual,
        outcome,
        error_list: false,
    };
    let mut w = window();
    respond(
        &mut w,
        Action::History {
            name: "notes".into(),
        },
        Ok(AdminOutcome::ServerUpdateHistory {
            name: "notes".into(),
            records: vec![
                record(
                    1_700_000_100,
                    ServerUpdateOutcome::Failed {
                        why: "disk full".into(),
                    },
                ),
                record(
                    1_700_000_000,
                    ServerUpdateOutcome::Succeeded {
                        entries: 10,
                        error_count: 0,
                        excluded_dirs: 0,
                        errors: vec![],
                    },
                ),
            ],
        }),
    );
    let lines = AdminUi::default().lines(&w.view());
    let u = lines[find(&lines, AdminRow::Update("notes".into()))]
        .1
        .update
        .clone()
        .unwrap();
    assert!(u.last.contains("10 entries"), "{}", u.last);
    assert!(u.failure.contains("disk full"), "{}", u.failure);
}

#[test]
fn the_transform_line_carries_its_labels_and_shows_the_id_field_for_custom_only() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::NewDatabase), Act::New, &v);
    let lines = ui.lines(&v);
    let t = &lines[find(&lines, AdminRow::FormTransform)].1;
    assert_eq!(t.choices, ["None", "Accent folding", "Custom ID"]);
    assert!(!t.custom_id_shown);
    let custom = TRANSFORM_CHOICES
        .iter()
        .position(|c| *c == TransformPreset::Custom)
        .unwrap();
    ui.act(&target(AdminRow::FormTransform), Act::Chosen(custom), &v);
    let lines = ui.lines(&v);
    assert!(
        lines[find(&lines, AdminRow::FormTransform)]
            .1
            .custom_id_shown
    );
}

#[test]
fn each_roots_exclusion_field_keeps_its_own_text_until_added() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    ui.act(&target(AdminRow::NewDatabase), Act::New, &v);
    ui.act(&target(AdminRow::FormTools), Act::AddRoot, &v);
    ui.act(
        &target(AdminRow::FormRootTools(1)),
        Act::Edited("build/".into()),
        &v,
    );
    let lines = ui.lines(&v);
    assert_eq!(lines[find(&lines, AdminRow::FormRootTools(0))].1.text, "");
    assert_eq!(
        lines[find(&lines, AdminRow::FormRootTools(1))].1.text,
        "build/"
    );
    // adding takes the text and empties the field; a blank add keeps nothing to lose
    ui.act(
        &target(AdminRow::FormRootTools(1)),
        Act::Add("build/".into()),
        &v,
    );
    let lines = ui.lines(&v);
    assert_eq!(
        lines[find(&lines, AdminRow::FormExclude(1, 0))].1.text,
        "build/"
    );
    assert_eq!(lines[find(&lines, AdminRow::FormRootTools(1))].1.text, "");
}

#[test]
fn the_delete_question_comes_from_the_text_module() {
    let mut w = window();
    let mut ui = AdminUi::default();
    let ev = ui
        .act(
            &target(AdminRow::Database("notes".into())),
            Act::Delete,
            &w.view(),
        )
        .unwrap();
    w.send(ev);
    let lines = ui.lines(&w.view());
    let confirm = &lines[find(&lines, AdminRow::DeleteConfirm("notes".into()))].1;
    assert_eq!(
        confirm.prompt,
        locate64_gui::format::server_database_delete_prompt("notes")
    );
    assert!(confirm.prompt.contains("notes"));
}

fn history_record(
    finished: u64,
    outcome: locate64_core::settings_window::ServerUpdateOutcome,
) -> locate64_core::settings_window::ServerUpdateRecord {
    locate64_core::settings_window::ServerUpdateRecord {
        started: finished - 5,
        finished,
        duration_ms: 5000,
        trigger: locate64_core::settings_window::ServerUpdateTrigger::Schedule,
        outcome,
        error_list: false,
    }
}

#[test]
fn opening_the_update_history_asks_the_server_and_closing_does_not() {
    let w = window();
    let v = w.view();
    let mut ui = AdminUi::default();
    let row = target(AdminRow::History("notes".into()));
    assert_eq!(
        ui.act(&row, Act::ToggleHistory, &v),
        Some(Ev::ServerUpdateHistoryRequested {
            server: SRV.into(),
            database: "notes".into()
        })
    );
    assert!(
        ui.lines(&v)[find(&ui.lines(&v), AdminRow::History("notes".into()))]
            .1
            .checked
    );
    assert_eq!(ui.act(&row, Act::ToggleHistory, &v), None);
    let lines = ui.lines(&v);
    assert!(
        !lines[find(&lines, AdminRow::History("notes".into()))]
            .1
            .checked
    );
}

#[test]
fn an_open_update_history_lists_results_and_failures_and_says_when_empty() {
    use locate64_core::settings_window::{ServerPathProblem, ServerUpdateOutcome};
    let mut w = window();
    let mut ui = AdminUi::default();
    let row = target(AdminRow::History("notes".into()));
    ui.act(&row, Act::ToggleHistory, &w.view());
    let lines = ui.lines(&w.view());
    let h = &lines[find(&lines, AdminRow::History("notes".into()))].1;
    assert_eq!(h.kind, AdminKind::History);
    assert!(h.history.is_empty());
    assert_eq!(h.note, "Loading\u{2026}");
    assert_eq!(h.text, "Update history of notes");

    // the first answer is empty: now it is known
    answer_history(&mut ui, &mut w, vec![]);
    let lines = ui.lines(&w.view());
    let h = &lines[find(&lines, AdminRow::History("notes".into()))].1;
    assert_eq!(h.note, "No Updates recorded");
    assert_eq!(h.text, "Update history of notes (0 Updates)");

    respond(
        &mut w,
        Action::History {
            name: "notes".into(),
        },
        Ok(AdminOutcome::ServerUpdateHistory {
            name: "notes".into(),
            records: vec![
                history_record(
                    1_700_000_100,
                    ServerUpdateOutcome::Failed {
                        why: "disk full".into(),
                    },
                ),
                history_record(
                    1_700_000_000,
                    ServerUpdateOutcome::Succeeded {
                        entries: 1234,
                        error_count: 3,
                        excluded_dirs: 2,
                        errors: vec![ServerPathProblem {
                            path: "/scan/x".into(),
                            message: "permission denied".into(),
                        }],
                    },
                ),
            ],
        }),
    );
    let lines = ui.lines(&w.view());
    let h = &lines[find(&lines, AdminRow::History("notes".into()))].1;
    assert_eq!(h.text, "Update history of notes (2 Updates)");
    assert_eq!(h.note, "");
    assert_eq!(h.history.len(), 2);
    assert!(h.history[0].failed);
    assert!(
        h.history[0].head.contains("scheduled"),
        "{}",
        h.history[0].head
    );
    assert!(
        h.history[0].head.contains("disk full"),
        "{}",
        h.history[0].head
    );
    assert!(!h.history[1].failed);
    assert!(
        h.history[1].head.contains("1,234 entries in 5.0 s"),
        "{}",
        h.history[1].head
    );
    assert!(
        h.history[1]
            .detail
            .contains("skipped 2 excluded directories"),
        "{}",
        h.history[1].detail
    );
    assert!(
        h.history[1].detail.contains("3 errors"),
        "{}",
        h.history[1].detail
    );
    assert!(
        h.history[1].detail.contains("/scan/x: permission denied"),
        "{}",
        h.history[1].detail
    );
    assert!(
        h.history[1].detail.contains("and 2 more"),
        "{}",
        h.history[1].detail
    );

    // closed: the records are not shown
    ui.act(&row, Act::ToggleHistory, &w.view());
    let lines = ui.lines(&w.view());
    let h = &lines[find(&lines, AdminRow::History("notes".into()))].1;
    assert!(h.history.is_empty());
    assert_eq!(h.note, "");
    assert_eq!(h.text, "Update history of notes (2 Updates)");
}

/// Answers the history call of `notes` the way the window does: the Admin UI
/// sees the event on its way to the model.
fn answer_history(
    ui: &mut AdminUi,
    w: &mut SettingsWindow,
    records: Vec<locate64_core::settings_window::ServerUpdateRecord>,
) {
    let event = Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(Action::History {
            name: "notes".into(),
        }),
        result: Ok(AdminOutcome::ServerUpdateHistory {
            name: "notes".into(),
            records,
        }),
    };
    ui.observe(&event);
    w.send(event);
}

#[test]
fn a_recreated_database_does_not_come_back_with_its_history_panel_open() {
    let mut w = window();
    let mut ui = AdminUi::default();
    let row = target(AdminRow::History("notes".into()));
    ui.act(&row, Act::ToggleHistory, &w.view());
    answer_history(&mut ui, &mut w, vec![]);
    // the Database is deleted ...
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![listed(
            "main",
            Some(ManagedBy::Seed),
        )])),
    );
    ui.lines(&w.view());
    // ... and created again
    respond(
        &mut w,
        Action::List,
        Ok(AdminOutcome::ServerDatabases(vec![
            listed("main", Some(ManagedBy::Seed)),
            listed("notes", None),
        ])),
    );
    let lines = ui.lines(&w.view());
    let h = &lines[find(&lines, AdminRow::History("notes".into()))].1;
    assert!(!h.checked);
    assert_eq!(h.note, "");
}

#[test]
fn add_a_folder_opens_the_wizard_of_the_server() {
    let w = window();
    let mut ui = AdminUi::default();
    let lines = ui.lines(&w.view());
    assert!(lines[0].1.enabled);
    assert_eq!(
        ui.act(&target(AdminRow::Server), Act::AddFolder, &w.view()),
        Some(Ev::FolderWizardOpened {
            server: SRV.into(),
            edit: None
        })
    );
}

#[test]
fn each_root_lists_its_scan_path_with_an_edit_into_the_wizard() {
    use locate64_core::settings_window::FolderWizardTarget;
    let w = window();
    let mut ui = AdminUi::default();
    let lines = ui.lines(&w.view());
    let at = find(&lines, AdminRow::Root("notes".into(), 0));
    assert_eq!(lines[at].1.kind, AdminKind::Root);
    assert_eq!(lines[at].1.text, "/scan/notes");
    assert!(lines[at].1.enabled);
    assert_eq!(
        ui.act(
            &target(AdminRow::Root("notes".into(), 0)),
            Act::EditFolder,
            &w.view()
        ),
        Some(Ev::FolderWizardOpened {
            server: SRV.into(),
            edit: Some(FolderWizardTarget {
                database: "notes".into(),
                root: 0
            })
        })
    );
}

#[test]
fn show_all_is_offered_on_the_record_the_server_marked_with_its_error_list() {
    use locate64_core::settings_window::{
        ServerPathProblem, ServerUpdateOutcome, ServerUpdateRecord,
    };
    let succeeded = |finished, error_list| ServerUpdateRecord {
        error_list,
        ..history_record(
            finished,
            ServerUpdateOutcome::Succeeded {
                entries: 1,
                error_count: 1,
                excluded_dirs: 0,
                errors: vec![ServerPathProblem {
                    path: "/p".into(),
                    message: "denied".into(),
                }],
            },
        )
    };
    // the block shows the last succeeded Update, the history each record
    let shown = |records: Vec<ServerUpdateRecord>| {
        let mut w = window();
        let mut ui = AdminUi::default();
        ui.act(
            &target(AdminRow::History("notes".into())),
            Act::ToggleHistory,
            &w.view(),
        );
        respond(
            &mut w,
            Action::History {
                name: "notes".into(),
            },
            Ok(AdminOutcome::ServerUpdateHistory {
                name: "notes".into(),
                records,
            }),
        );
        let lines = ui.lines(&w.view());
        let block = lines[find(&lines, AdminRow::Update("notes".into()))]
            .1
            .update
            .clone()
            .unwrap();
        let history = &lines[find(&lines, AdminRow::History("notes".into()))]
            .1
            .history;
        (
            block.show_errors,
            history.iter().map(|h| h.show_errors).collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        shown(vec![succeeded(200, true), succeeded(100, false)]),
        (true, vec![true, false])
    );
    assert_eq!(
        shown(vec![succeeded(200, false), succeeded(100, false)]),
        (false, vec![false, false])
    );
    // a failed Update after it leaves the list and the block's lines alone
    let failed = history_record(300, ServerUpdateOutcome::Failed { why: "x".into() });
    assert_eq!(
        shown(vec![failed, succeeded(200, true)]),
        (true, vec![false, true])
    );
}
