//! Server administration of the settings model, Access rules part: the
//! per-Database rule editor, the subtree picker, the effective Rule-set
//! preview and the "deny wins" annotations, driven by scripted Server
//! responses.

use locate64_core::settings_window::{
    AccessAction, AccessEffect, AccessPermission, AccessPrincipal, AccessView, AdminAction,
    AdminCall, AdminFailure, AdminOutcome, DatabasePreview, ListedRule, MessageArg, Platform,
    PreviewAccess, PreviewAllow, PreviewNodeKind, RuleSpec, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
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

fn access(w: &SettingsWindow) -> AccessView {
    w.view()
        .admin
        .unwrap()
        .servers
        .into_iter()
        .next()
        .unwrap()
        .access
}

fn requests(cmds: &[Cmd]) -> Vec<AdminAction> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::AdminRequest { action, .. } => Some(action.clone()),
            _ => None,
        })
        .collect()
}

fn access_requests(cmds: &[Cmd]) -> Vec<AccessAction> {
    requests(cmds)
        .into_iter()
        .filter_map(|a| match a {
            AdminAction::Access(a) => Some(a),
            _ => None,
        })
        .collect()
}

fn respond(
    w: &mut SettingsWindow,
    action: AccessAction,
    result: Result<AdminOutcome, AdminFailure>,
) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Access(action),
        result,
    });
}

fn spec(database: &str, path: Option<&str>, effect: AccessEffect) -> RuleSpec {
    RuleSpec {
        database: database.into(),
        path: path.map(String::from),
        effect,
        permission: AccessPermission::Metadata,
    }
}

fn rule(id: i64, database: &str, path: Option<&str>, effect: AccessEffect) -> ListedRule {
    ListedRule {
        id,
        rule: spec(database, path, effect),
    }
}

/// A window with ann selected and her rules loaded; commands drained.
fn with_rules(rules: Vec<ListedRule>) -> SettingsWindow {
    let mut w = window();
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    w.drain_commands();
    respond(
        &mut w,
        AccessAction::ListDatabases,
        Ok(AdminOutcome::Databases(vec!["main".into(), "other".into()])),
    );
    respond(
        &mut w,
        AccessAction::ListRules {
            who: AccessPrincipal::User("ann".into()),
        },
        Ok(AdminOutcome::Rules(rules)),
    );
    w.drain_commands();
    w
}

#[test]
fn selecting_a_user_lists_the_databases_and_the_users_rules() {
    let mut w = window();
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    let cmds = w.drain_commands();
    let wanted = access_requests(&cmds);
    assert!(wanted.contains(&AccessAction::ListDatabases));
    assert!(wanted.contains(&AccessAction::ListRules {
        who: AccessPrincipal::User("ann".into())
    }));
    assert_eq!(access(&w).user.as_deref(), Some("ann"));
}

#[test]
fn the_rules_of_the_selected_database_are_listed() {
    let mut w = with_rules(vec![
        rule(1, "main", Some("/r/pub"), AccessEffect::Allow),
        rule(2, "other", None, AccessEffect::Allow),
    ]);
    let v = access(&w);
    assert_eq!(v.databases, vec!["main".to_string(), "other".to_string()]);
    // all databases until one is chosen
    assert_eq!(v.rules.len(), 2);
    w.send(Ev::AccessDatabaseSelected {
        server: SRV.into(),
        database: Some("main".into()),
    });
    let v = access(&w);
    assert_eq!(v.rules.len(), 1);
    assert_eq!(v.rules[0].id, 1);
    assert_eq!(v.rules[0].path.as_deref(), Some("/r/pub"));
}

#[test]
fn the_admin_has_no_rules_to_edit() {
    let mut w = window();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    w.drain_commands();
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::ListUsers,
        result: Ok(AdminOutcome::Users(vec![
            locate64_core::settings_window::ListedUser {
                name: "admin".into(),
                is_admin: true,
                disabled: false,
                managed: Default::default(),
            },
        ])),
    });
    w.drain_commands();
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "admin".into(),
    });
    assert!(access_requests(&w.drain_commands()).is_empty());
    assert_eq!(
        access(&w).error.unwrap().id,
        "settings-admin-error-admin-protected"
    );
}

#[test]
fn adding_a_rule_calls_the_server_and_lists_the_rules_again() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "main".into(),
        path: Some("/r/pub".into()),
        effect: AccessEffect::Allow,
        permission: AccessPermission::Content,
    });
    let add = AccessAction::AddRule {
        who: AccessPrincipal::User("ann".into()),
        rule: RuleSpec {
            database: "main".into(),
            path: Some("/r/pub".into()),
            effect: AccessEffect::Allow,
            permission: AccessPermission::Content,
        },
    };
    assert_eq!(access_requests(&w.drain_commands()), vec![add.clone()]);
    respond(&mut w, add, Ok(AdminOutcome::Done));
    assert_eq!(
        access_requests(&w.drain_commands()),
        vec![AccessAction::ListRules {
            who: AccessPrincipal::User("ann".into())
        }]
    );
}

#[test]
fn a_whole_database_rule_has_no_path() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "other".into(),
        path: None,
        effect: AccessEffect::Allow,
        permission: AccessPermission::Metadata,
    });
    assert_eq!(
        access_requests(&w.drain_commands()),
        vec![AccessAction::AddRule {
            who: AccessPrincipal::User("ann".into()),
            rule: spec("other", None, AccessEffect::Allow),
        }]
    );
}

#[test]
fn a_relative_path_or_missing_database_is_refused_before_any_call() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "main".into(),
        path: Some("r/pub".into()),
        effect: AccessEffect::Allow,
        permission: AccessPermission::Metadata,
    });
    assert!(access_requests(&w.drain_commands()).is_empty());
    assert_eq!(access(&w).error.unwrap().id, "settings-access-error-path");
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "".into(),
        path: None,
        effect: AccessEffect::Allow,
        permission: AccessPermission::Metadata,
    });
    assert!(access_requests(&w.drain_commands()).is_empty());
    assert_eq!(
        access(&w).error.unwrap().id,
        "settings-access-error-database"
    );
}

#[test]
fn a_drive_path_is_refused_like_the_servers_rule_paths() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "main".into(),
        path: Some("C:/Users".into()),
        effect: AccessEffect::Deny,
        permission: AccessPermission::Metadata,
    });
    assert!(access_requests(&w.drain_commands()).is_empty());
    assert_eq!(access(&w).error.unwrap().id, "settings-access-error-path");
}

#[test]
fn replacing_and_removing_a_rule_call_the_server_by_id() {
    let mut w = with_rules(vec![rule(7, "main", Some("/r/pub"), AccessEffect::Allow)]);
    w.send(Ev::AccessRuleReplaced {
        server: SRV.into(),
        id: 7,
        database: "main".into(),
        path: Some("/r/team".into()),
        effect: AccessEffect::Deny,
        permission: AccessPermission::Metadata,
    });
    assert_eq!(
        access_requests(&w.drain_commands()),
        vec![AccessAction::ReplaceRule {
            who: AccessPrincipal::User("ann".into()),
            id: 7,
            rule: spec("main", Some("/r/team"), AccessEffect::Deny),
        }]
    );
    w.send(Ev::AccessRuleRemoved {
        server: SRV.into(),
        id: 7,
    });
    assert_eq!(
        access_requests(&w.drain_commands()),
        vec![AccessAction::DeleteRule {
            who: AccessPrincipal::User("ann".into()),
            id: 7
        }]
    );
}

#[test]
fn a_failed_change_shows_the_error_and_does_not_list_again() {
    let mut w = with_rules(vec![]);
    let add = AccessAction::AddRule {
        who: AccessPrincipal::User("ann".into()),
        rule: spec("main", None, AccessEffect::Allow),
    };
    respond(&mut w, add, Err(AdminFailure::NotFound));
    assert!(requests(&w.drain_commands()).is_empty());
    assert_eq!(
        access(&w).error.unwrap().id,
        "settings-admin-error-not-found"
    );
}

#[test]
fn a_non_admin_server_never_emits_access_requests() {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    assert!(requests(&w.drain_commands()).is_empty());
}

// ---- subtree picker

fn picker_query(cmds: &[Cmd]) -> (String, String) {
    match access_requests(cmds).as_slice() {
        [AccessAction::BrowseDirectories { database, query }] => (database.clone(), query.clone()),
        other => panic!("expected one directory search, got {other:?}"),
    }
}

fn directories(w: &mut SettingsWindow, paths: &[&str], database: &str, query: &str) {
    respond(
        w,
        AccessAction::BrowseDirectories {
            database: database.into(),
            query: query.into(),
        },
        Ok(AdminOutcome::Directories {
            paths: paths.iter().map(|p| p.to_string()).collect(),
            truncated: false,
        }),
    );
}

#[test]
fn the_picker_starts_at_the_top_with_a_directory_search() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    let (db, query) = picker_query(&w.drain_commands());
    assert_eq!(db, "main");
    assert_eq!(query, "type:dir");
    assert!(access(&w).picker.unwrap().loading);
    directories(
        &mut w,
        &["/r", "/r/pub", "/r/pub/secret", "/o"],
        "main",
        "type:dir",
    );
    let p = access(&w).picker.unwrap();
    assert!(!p.loading);
    assert_eq!(p.path, "/");
    assert_eq!(p.parent, None);
    // only the children of "/"
    let kids: Vec<_> = p.children.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(kids, vec!["/o", "/r"]);
    assert_eq!(p.children[0].name, "o");
}

#[test]
fn entering_a_folder_searches_its_subtree_and_lists_only_its_children() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.drain_commands();
    w.send(Ev::AccessPickerEntered {
        server: SRV.into(),
        path: "/r/pub/".into(),
    });
    let (_, query) = picker_query(&w.drain_commands());
    assert_eq!(query, "type:dir path:\"/r/pub\"");
    directories(
        &mut w,
        &[
            "/r/pub",
            "/r/pub/a",
            "/r/pub/a/deep",
            "/r/pub/secret",
            "/r/public",
        ],
        "main",
        "type:dir path:\"/r/pub\"",
    );
    let p = access(&w).picker.unwrap();
    assert_eq!(p.path, "/r/pub");
    assert_eq!(p.parent.as_deref(), Some("/r"));
    let kids: Vec<_> = p.children.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(kids, vec!["/r/pub/a", "/r/pub/secret"]);
}

#[test]
fn a_path_with_spaces_is_quoted_in_the_query() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.drain_commands();
    w.send(Ev::AccessPickerEntered {
        server: SRV.into(),
        path: "/r/my files".into(),
    });
    let (_, query) = picker_query(&w.drain_commands());
    assert_eq!(query, "type:dir path:\"/r/my files\"");
    w.send(Ev::AccessPickerEntered {
        server: SRV.into(),
        path: "/r/a\"b\\c".into(),
    });
    let (_, query) = picker_query(&w.drain_commands());
    assert_eq!(query, "type:dir path:\"/r/a\\\"b\\\\c\"");
}

#[test]
fn a_top_level_folder_has_the_root_as_its_parent() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.drain_commands();
    w.send(Ev::AccessPickerEntered {
        server: SRV.into(),
        path: "/r".into(),
    });
    w.drain_commands();
    assert_eq!(access(&w).picker.unwrap().parent.as_deref(), Some("/"));
}

#[test]
fn a_late_answer_for_an_abandoned_folder_is_ignored() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.send(Ev::AccessPickerEntered {
        server: SRV.into(),
        path: "/r".into(),
    });
    w.drain_commands();
    // the answer for the first search arrives after the second was issued
    directories(&mut w, &["/o"], "main", "type:dir");
    let p = access(&w).picker.unwrap();
    assert!(p.loading);
    assert!(p.children.is_empty());
}

#[test]
fn a_truncated_search_is_flagged_and_a_failure_shown() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.drain_commands();
    respond(
        &mut w,
        AccessAction::BrowseDirectories {
            database: "main".into(),
            query: "type:dir".into(),
        },
        Ok(AdminOutcome::Directories {
            paths: vec!["/r".into()],
            truncated: true,
        }),
    );
    assert!(access(&w).picker.unwrap().truncated);
    w.send(Ev::AccessPickerEntered {
        server: SRV.into(),
        path: "/r".into(),
    });
    w.drain_commands();
    respond(
        &mut w,
        AccessAction::BrowseDirectories {
            database: "main".into(),
            query: "type:dir path:\"/r\"".into(),
        },
        Err(AdminFailure::Unreachable),
    );
    let p = access(&w).picker.unwrap();
    assert!(!p.loading);
    assert_eq!(p.error.unwrap().id, "settings-admin-error-unreachable");
}

#[test]
fn closing_the_picker_drops_it() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.send(Ev::AccessPickerClosed { server: SRV.into() });
    assert!(access(&w).picker.is_none());
}

#[test]
fn closing_a_loaded_picker_drops_it_and_reopening_starts_at_the_root() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.drain_commands();
    directories(&mut w, &["/r/a", "/r/b"], "main", "type:dir");
    w.send(Ev::AccessPickerEntered {
        server: SRV.into(),
        path: "/r".into(),
    });
    w.drain_commands();
    w.send(Ev::AccessPickerClosed { server: SRV.into() });
    assert!(access(&w).picker.is_none());
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    let p = access(&w).picker.unwrap();
    assert_eq!(p.path, "/");
    assert!(p.children.is_empty());
}

// ---- effective Rule-set preview

fn preview_of(db: &str, access: PreviewAccess) -> DatabasePreview {
    DatabasePreview {
        database: db.into(),
        access,
        allow: vec![],
        deny: vec![],
        entries: Some(0),
    }
}

#[test]
fn the_preview_asks_for_the_selected_user_and_database() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPreviewRequested {
        server: SRV.into(),
        database: Some("main".into()),
    });
    assert_eq!(
        access_requests(&w.drain_commands()),
        vec![AccessAction::Preview {
            who: AccessPrincipal::User("ann".into()),
            database: Some("main".into())
        }]
    );
    assert!(access(&w).preview_loading);
}

#[test]
fn the_preview_renders_as_a_small_tree() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPreviewRequested {
        server: SRV.into(),
        database: None,
    });
    w.drain_commands();
    let main = DatabasePreview {
        database: "main".into(),
        access: PreviewAccess::Restricted,
        allow: vec![
            PreviewAllow {
                path: "/r/team/alice".into(),
                permission: AccessPermission::Metadata,
            },
            PreviewAllow {
                path: "/r/pub".into(),
                permission: AccessPermission::Content,
            },
        ],
        deny: vec!["/r/pub/secret".into()],
        entries: Some(5),
    };
    respond(
        &mut w,
        AccessAction::Preview {
            who: AccessPrincipal::User("ann".into()),
            database: None,
        },
        Ok(AdminOutcome::Preview(vec![
            main,
            preview_of("other", PreviewAccess::None),
        ])),
    );
    let v = access(&w);
    assert!(!v.preview_loading);
    let previews = v.preview.unwrap();
    assert_eq!(previews.len(), 2);
    let main = &previews[0];
    assert_eq!(main.database, "main");
    assert_eq!(main.access, PreviewAccess::Restricted);
    assert_eq!(main.entries, Some(5));
    let nodes: Vec<_> = main
        .tree
        .iter()
        .map(|n| (n.path.as_str(), n.depth, n.kind))
        .collect();
    assert_eq!(
        nodes,
        vec![
            (
                "/r/pub",
                0,
                PreviewNodeKind::Allowed(AccessPermission::Content)
            ),
            ("/r/pub/secret", 1, PreviewNodeKind::Denied),
            (
                "/r/team/alice",
                0,
                PreviewNodeKind::Allowed(AccessPermission::Metadata)
            ),
        ]
    );
    assert_eq!(previews[1].access, PreviewAccess::None);
    assert!(previews[1].tree.is_empty());
}

#[test]
fn a_change_refreshes_a_preview_that_is_showing() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPreviewRequested {
        server: SRV.into(),
        database: Some("main".into()),
    });
    w.drain_commands();
    respond(
        &mut w,
        AccessAction::Preview {
            who: AccessPrincipal::User("ann".into()),
            database: Some("main".into()),
        },
        Ok(AdminOutcome::Preview(vec![preview_of(
            "main",
            PreviewAccess::Full,
        )])),
    );
    let del = AccessAction::DeleteRule {
        who: AccessPrincipal::User("ann".into()),
        id: 1,
    };
    respond(&mut w, del, Ok(AdminOutcome::Done));
    let wanted = access_requests(&w.drain_commands());
    assert!(wanted.contains(&AccessAction::ListRules {
        who: AccessPrincipal::User("ann".into())
    }));
    assert!(wanted.contains(&AccessAction::Preview {
        who: AccessPrincipal::User("ann".into()),
        database: Some("main".into())
    }));
}

// ---- overlapping rules

#[test]
fn a_deny_inside_an_allow_is_annotated() {
    let w = with_rules(vec![
        rule(1, "main", Some("/r/pub"), AccessEffect::Allow),
        rule(2, "main", Some("/r/pub/secret"), AccessEffect::Deny),
        rule(3, "main", Some("/r/team"), AccessEffect::Allow),
    ]);
    let v = access(&w);
    assert!(v.overlap);
    let note = |id: i64| v.rules.iter().find(|r| r.id == id).unwrap().note.clone();
    let deny_note = note(2).unwrap();
    assert_eq!(deny_note.id, "settings-access-deny-inside-allow");
    assert_eq!(
        deny_note.args,
        vec![("allow", MessageArg::Text("/r/pub".into()))]
    );
    // the allow that is cut into says so too
    let allow_note = note(1).unwrap();
    assert_eq!(allow_note.id, "settings-access-allow-has-deny");
    assert_eq!(note(3), None);
}

#[test]
fn a_deny_inside_a_whole_database_allow_is_annotated() {
    let w = with_rules(vec![
        rule(1, "main", None, AccessEffect::Allow),
        rule(2, "main", Some("/r/x"), AccessEffect::Deny),
    ]);
    let v = access(&w);
    let n = v.rules[1].note.clone().unwrap();
    assert_eq!(n.id, "settings-access-deny-inside-database-allow");
    assert!(n.args.is_empty());
    assert_eq!(
        v.rules[0].note.clone().unwrap().id,
        "settings-access-allow-has-deny"
    );
}

#[test]
fn an_allow_inside_a_deny_is_noted_as_overridden() {
    let w = with_rules(vec![
        rule(1, "main", Some("/r/pub"), AccessEffect::Deny),
        rule(2, "main", Some("/r/pub/a"), AccessEffect::Allow),
    ]);
    let v = access(&w);
    let n = v.rules[1].note.clone().unwrap();
    assert_eq!(n.id, "settings-access-allow-overridden");
    assert_eq!(n.args, vec![("deny", MessageArg::Text("/r/pub".into()))]);
}

#[test]
fn rules_of_other_databases_and_siblings_do_not_overlap() {
    let w = with_rules(vec![
        rule(1, "main", Some("/r/pub"), AccessEffect::Allow),
        rule(2, "other", Some("/r/pub/secret"), AccessEffect::Deny),
        rule(3, "main", Some("/r/public"), AccessEffect::Deny),
    ]);
    let v = access(&w);
    assert!(!v.overlap);
    assert!(v.rules.iter().all(|r| r.note.is_none()));
}

#[test]
fn a_root_below_the_top_shows_its_first_segment_as_the_top_folder() {
    // the Index has no Entry for `/srv`, only for the Root `/srv/files`
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.drain_commands();
    directories(
        &mut w,
        &["/srv/files", "/srv/files/a", "/srv/files/a/b", "/mnt/x"],
        "main",
        "type:dir",
    );
    let kids: Vec<_> = access(&w)
        .picker
        .unwrap()
        .children
        .into_iter()
        .map(|c| (c.name, c.path))
        .collect();
    assert_eq!(
        kids,
        vec![
            ("mnt".to_string(), "/mnt".to_string()),
            ("srv".to_string(), "/srv".to_string())
        ]
    );
    // and one level down
    w.send(Ev::AccessPickerEntered {
        server: SRV.into(),
        path: "/srv".into(),
    });
    w.drain_commands();
    directories(
        &mut w,
        &["/srv/files", "/srv/files/a"],
        "main",
        "type:dir path:\"/srv\"",
    );
    let kids = access(&w).picker.unwrap().children;
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].path, "/srv/files");
}

#[test]
fn a_unc_root_shows_its_host_at_the_top_and_can_be_browsed_into() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.drain_commands();
    directories(
        &mut w,
        &[
            "//host/share",
            "//host/share/x",
            "//host/share/x/y",
            "/srv/a",
        ],
        "main",
        "type:dir",
    );
    let kids: Vec<_> = access(&w)
        .picker
        .unwrap()
        .children
        .into_iter()
        .map(|c| c.path)
        .collect();
    assert_eq!(kids, vec!["//host", "/srv"]);
    for (enter, answer, expected, parent) in [
        (
            "//host",
            vec!["//host/share", "//host/share/x"],
            "//host/share",
            "/",
        ),
        (
            "//host/share",
            vec!["//host/share/x", "//host/share/x/y"],
            "//host/share/x",
            "//host",
        ),
    ] {
        w.send(Ev::AccessPickerEntered {
            server: SRV.into(),
            path: enter.into(),
        });
        let (_, query) = picker_query(&w.drain_commands());
        directories(&mut w, &answer, "main", &query);
        let p = access(&w).picker.unwrap();
        assert_eq!(p.parent.as_deref(), Some(parent), "{enter}");
        let kids: Vec<_> = p.children.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(kids, vec![expected], "{enter}");
    }
}

#[test]
fn a_relative_folder_is_not_entered() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPickerOpened {
        server: SRV.into(),
        database: "main".into(),
    });
    w.drain_commands();
    w.send(Ev::AccessPickerEntered {
        server: SRV.into(),
        path: "r/pub".into(),
    });
    assert!(access_requests(&w.drain_commands()).is_empty());
    assert_eq!(access(&w).picker.unwrap().path, "/");
}

#[test]
fn answers_for_a_previous_user_are_dropped() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPreviewRequested {
        server: SRV.into(),
        database: None,
    });
    w.drain_commands();
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "bob".into(),
    });
    w.drain_commands();
    respond(
        &mut w,
        AccessAction::Preview {
            who: AccessPrincipal::User("ann".into()),
            database: None,
        },
        Ok(AdminOutcome::Preview(vec![preview_of(
            "main",
            PreviewAccess::Full,
        )])),
    );
    assert!(access(&w).preview.is_none());
    // a change made for ann neither lists nor previews for bob
    respond(
        &mut w,
        AccessAction::DeleteRule {
            who: AccessPrincipal::User("ann".into()),
            id: 1,
        },
        Ok(AdminOutcome::Done),
    );
    assert!(access_requests(&w.drain_commands()).is_empty());
    respond(
        &mut w,
        AccessAction::AddRule {
            who: AccessPrincipal::User("ann".into()),
            rule: spec("main", None, AccessEffect::Allow),
        },
        Err(AdminFailure::Invalid),
    );
    assert!(access(&w).error.is_none());
}

#[test]
fn a_preview_answer_for_another_database_is_dropped() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPreviewRequested {
        server: SRV.into(),
        database: Some("main".into()),
    });
    w.send(Ev::AccessPreviewRequested {
        server: SRV.into(),
        database: Some("other".into()),
    });
    w.drain_commands();
    respond(
        &mut w,
        AccessAction::Preview {
            who: AccessPrincipal::User("ann".into()),
            database: Some("main".into()),
        },
        Ok(AdminOutcome::Preview(vec![preview_of(
            "main",
            PreviewAccess::Full,
        )])),
    );
    let v = access(&w);
    assert!(v.preview.is_none());
    assert!(v.preview_loading);
}

#[test]
fn a_change_while_a_preview_is_loading_asks_for_it_again() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessPreviewRequested {
        server: SRV.into(),
        database: None,
    });
    w.drain_commands();
    respond(
        &mut w,
        AccessAction::DeleteRule {
            who: AccessPrincipal::User("ann".into()),
            id: 1,
        },
        Ok(AdminOutcome::Done),
    );
    assert!(
        access_requests(&w.drain_commands()).contains(&AccessAction::Preview {
            who: AccessPrincipal::User("ann".into()),
            database: None
        })
    );
}

#[test]
fn a_rule_is_sent_with_its_normalised_path() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "main".into(),
        path: Some("/r/pub/".into()),
        effect: AccessEffect::Allow,
        permission: AccessPermission::Metadata,
    });
    assert_eq!(
        access_requests(&w.drain_commands()),
        vec![AccessAction::AddRule {
            who: AccessPrincipal::User("ann".into()),
            rule: spec("main", Some("/r/pub"), AccessEffect::Allow),
        }]
    );
}

#[test]
fn a_unc_rule_path_is_sent_to_the_server() {
    let mut w = with_rules(vec![]);
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "main".into(),
        path: Some("//host/share/sub".into()),
        effect: AccessEffect::Allow,
        permission: AccessPermission::Content,
    });
    assert_eq!(
        access_requests(&w.drain_commands()),
        vec![AccessAction::AddRule {
            who: AccessPrincipal::User("ann".into()),
            rule: RuleSpec {
                database: "main".into(),
                path: Some("//host/share/sub".into()),
                effect: AccessEffect::Allow,
                permission: AccessPermission::Content,
            },
        }]
    );
}

/// A Database created after the rule form listed none (the first folder of a
/// fresh Server) is offered by the form as soon as the Admin's Database list
/// has it, whether or not the Server's `config_changed` event arrives.
#[test]
fn a_database_added_after_an_empty_listing_is_offered_by_the_rule_form() {
    use locate64_core::settings_window::{
        ServerDatabase, ServerDatabaseAction, ServerDatabaseSpec,
    };
    let mut w = window();
    w.send(Ev::AccessGuestSelected { server: SRV.into() });
    w.drain_commands();
    respond(
        &mut w,
        AccessAction::ListDatabases,
        Ok(AdminOutcome::Databases(vec![])),
    );
    assert!(access(&w).databases.is_empty());
    let listed = |name: &str| ServerDatabase {
        spec: ServerDatabaseSpec {
            name: name.into(),
            transform: None,
            one_filesystem: true,
            schedule: None,
            roots: vec![],
        },
        managed_by: None,
        schedule_managed_by: None,
        remap_suggestions: vec![],
    };
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(ServerDatabaseAction::List),
        result: Ok(AdminOutcome::ServerDatabases(vec![
            listed("music"),
            listed("array"),
        ])),
    });
    assert_eq!(
        access(&w).databases,
        vec!["music".to_string(), "array".to_string()]
    );
}
