//! Remap rules of the settings model: the ordered list per Server, "test a
//! path", Windows separators, import of suggested rules, target warnings and
//! web storage.

use locate64_core::search_window::PathState;
use locate64_core::settings_window::{
    Platform, RemapRuleText, RemapServerView, ServerListFailure, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};
use locate64_core::{Config, ConfigError, TokenStorage};

const SRV: &str = "http://srv.test";

const DOC: &str = "# my config\n[servers.\"http://srv.test\"]\nusername = \"ann\"\n# keep me\nunknown_key = 1\n\n[[servers.\"http://srv.test\".remap]]\nfrom = \"/mnt/tank/media\"\nto = \"/media\"\n\n[[servers.\"http://srv.test\".remap]]\nfrom = \"/mnt/tank\"\nto = \"M:\\\\tank\"\n";

fn native() -> SettingsWindow {
    SettingsWindow::new(DOC, Platform::default()).unwrap()
}

fn web() -> SettingsWindow {
    SettingsWindow::new(
        "",
        Platform {
            remap_in_web_storage: true,
            ..Platform::default()
        },
    )
    .unwrap()
}

fn server(w: &SettingsWindow) -> RemapServerView {
    w.view().remap.servers.into_iter().next().unwrap()
}

fn pairs(w: &SettingsWindow) -> Vec<(String, String)> {
    server(w)
        .rules
        .into_iter()
        .map(|r| (r.from, r.to))
        .collect()
}

fn pair(from: &str, to: &str) -> (String, String) {
    (from.into(), to.into())
}

fn add(from: &str, to: &str) -> Ev {
    Ev::RemapRuleAdded {
        server: SRV.into(),
        from: from.into(),
        to: to.into(),
    }
}

fn test_path(path: &str) -> Ev {
    Ev::RemapTestPathEdited {
        server: SRV.into(),
        path: path.into(),
    }
}

fn written(cmds: Vec<Cmd>) -> String {
    cmds.into_iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text),
            _ => None,
        })
        .expect("a WriteConfig command")
}

#[test]
fn the_config_rules_are_listed_in_order() {
    let w = native();
    assert_eq!(
        pairs(&w),
        vec![
            pair("/mnt/tank/media", "/media"),
            pair("/mnt/tank", "M:\\tank")
        ]
    );
    assert_eq!(
        w.view().remap.first_match_wins.id,
        "settings-remap-first-match-wins"
    );
}

#[test]
fn adding_a_rule_appends_it_and_writes_the_config_keeping_the_rest() {
    let mut w = native();
    w.drain_commands();
    w.send(add("/srv/photos", "/home/me/photos"));
    let text = written(w.drain_commands());
    assert!(text.starts_with("# my config\n"));
    assert!(text.contains("# keep me\nunknown_key = 1"));
    let mut again = SettingsWindow::new(&text, Platform::default()).unwrap();
    assert_eq!(
        pairs(&again).last(),
        Some(&pair("/srv/photos", "/home/me/photos"))
    );
    assert_eq!(pairs(&again).len(), 3);
    again.send(Ev::RemapRuleRemoved {
        server: SRV.into(),
        index: 2,
    });
    assert_eq!(pairs(&again).len(), 2);
    // the view follows without waiting for the host
    assert_eq!(pairs(&w).len(), 3);
}

#[test]
fn a_malformed_rule_is_refused_with_a_message_and_writes_nothing() {
    let mut w = native();
    w.drain_commands();
    for (from, to, id) in [
        ("", "/x", "settings-remap-error-from-empty"),
        ("srv", "/x", "settings-remap-error-from-not-absolute"),
        ("/srv", "  ", "settings-remap-error-to-empty"),
        ("/srv", "relative/dir", "settings-remap-error-to-malformed"),
        ("/srv", "C:foo", "settings-remap-error-to-malformed"),
        ("/srv", "\\\\host", "settings-remap-error-to-malformed"),
    ] {
        w.send(add(from, to));
        assert_eq!(server(&w).error.map(|m| m.id), Some(id), "{from} -> {to}");
    }
    assert_eq!(pairs(&w).len(), 2);
    assert!(w.drain_commands().is_empty());
    w.send(add("/srv", "/ok"));
    assert_eq!(server(&w).error, None);
}

#[test]
fn editing_and_deleting_rules_change_the_list() {
    let mut w = native();
    w.send(Ev::RemapRuleEdited {
        server: SRV.into(),
        index: 0,
        from: "/mnt/tank/video".into(),
        to: "/video".into(),
    });
    assert_eq!(pairs(&w)[0], pair("/mnt/tank/video", "/video"));
    w.send(Ev::RemapRuleRemoved {
        server: SRV.into(),
        index: 0,
    });
    assert_eq!(pairs(&w), vec![pair("/mnt/tank", "M:\\tank")]);
    w.send(Ev::RemapRuleRemoved {
        server: SRV.into(),
        index: 0,
    });
    assert!(pairs_empty(&w));
}

fn pairs_empty(w: &SettingsWindow) -> bool {
    server(w).rules.is_empty()
}

#[test]
fn reordering_changes_which_rule_test_a_path_reports() {
    let mut w = native();
    w.send(test_path("/mnt/tank/media/film.mkv"));
    let t = server(&w).test.unwrap();
    assert_eq!(t.matched, Some(0));
    assert_eq!(t.result, "/media/film.mkv");

    w.send(Ev::RemapRuleMoved {
        server: SRV.into(),
        index: 1,
        to_index: 0,
    });
    let t = server(&w).test.unwrap();
    assert_eq!(t.matched, Some(0));
    assert_eq!(t.result, "M:\\tank\\media\\film.mkv");
    assert_eq!(pairs(&w)[1], pair("/mnt/tank/media", "/media"));
}

#[test]
fn test_a_path_converts_separators_for_windows_targets() {
    let mut w = native();
    w.send(add("/srv/nas", "\\\\nas\\share"));
    w.send(test_path("/srv/nas/a/b.txt"));
    assert_eq!(server(&w).test.unwrap().result, "\\\\nas\\share\\a\\b.txt");
    w.send(add("/srv/disk", "X:/"));
    w.send(test_path("/srv/disk/a/b.txt"));
    assert_eq!(server(&w).test.unwrap().result, "X:\\a\\b.txt");
}

#[test]
fn test_a_path_with_no_matching_rule_answers_the_path_unchanged() {
    let mut w = native();
    w.send(test_path("/elsewhere/x"));
    let t = server(&w).test.unwrap();
    assert_eq!((t.matched, t.result.as_str()), (None, "/elsewhere/x"));
    w.send(test_path(""));
    assert_eq!(server(&w).test, None);
}

#[test]
fn rules_of_a_server_not_in_the_config_are_ignored() {
    let mut w = native();
    w.drain_commands();
    w.send(Ev::RemapRuleAdded {
        server: "http://other".into(),
        from: "/a".into(),
        to: "/b".into(),
    });
    assert!(w.drain_commands().is_empty());
}

fn suggestions() -> Vec<RemapRuleText> {
    vec![
        RemapRuleText::new("/mnt/tank/media", "/somewhere"),
        RemapRuleText::new("/mnt/tank/docs", "/docs"),
        RemapRuleText::new("/mnt/tank/photos", "/photos"),
    ]
}

fn open_import(w: &mut SettingsWindow) {
    w.drain_commands();
    w.send(Ev::RemapImportRequested { server: SRV.into() });
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::FetchRemapSuggestions {
            server: SRV.into(),
            storage: Some(TokenStorage::Keychain),
            pin: None
        }]
    );
    assert!(server(w).import_fetching);
    w.send(Ev::RemapSuggestionsReported {
        server: SRV.into(),
        result: Ok(suggestions()),
    });
}

#[test]
fn import_lets_the_user_pick_a_subset_and_appends_it() {
    let mut w = native();
    open_import(&mut w);
    let offered = server(&w).import.unwrap();
    assert_eq!(offered.len(), 3);
    // already in the list: not selectable, not imported again
    assert!(offered[0].already_present && !offered[0].selected);
    assert!(offered[1].selected && offered[2].selected);

    w.send(Ev::RemapSuggestionToggled {
        server: SRV.into(),
        index: 1,
    });
    w.send(Ev::RemapSuggestionToggled {
        server: SRV.into(),
        index: 0,
    });
    let offered = server(&w).import.unwrap();
    assert!(!offered[0].selected && !offered[1].selected && offered[2].selected);

    w.send(Ev::RemapImportConfirmed { server: SRV.into() });
    let text = written(w.drain_commands());
    assert!(text.contains("/mnt/tank/photos"));
    assert!(!text.contains("/mnt/tank/docs"));
    assert_eq!(pairs(&w).len(), 3);
    assert_eq!(pairs(&w)[2], pair("/mnt/tank/photos", "/photos"));
    assert_eq!(server(&w).import, None);
}

#[test]
fn cancelling_an_import_changes_nothing_and_a_failed_fetch_says_why() {
    let mut w = native();
    open_import(&mut w);
    w.send(Ev::RemapImportCancelled { server: SRV.into() });
    assert_eq!(server(&w).import, None);
    assert_eq!(pairs(&w).len(), 2);
    assert!(w.drain_commands().is_empty());

    w.send(Ev::RemapImportRequested { server: SRV.into() });
    w.send(Ev::RemapSuggestionsReported {
        server: SRV.into(),
        result: Err(ServerListFailure::Status(503)),
    });
    let v = server(&w);
    assert!(!v.import_fetching && v.import.is_none());
    assert_eq!(
        v.import_error.unwrap().id,
        "settings-remap-error-suggestions-status"
    );
}

#[test]
fn native_asks_the_host_whether_each_target_exists_and_warns_about_missing_ones() {
    let mut w = native();
    assert_eq!(
        w.drain_commands(),
        vec![
            Cmd::CheckPathExists {
                path: "/media".into()
            },
            Cmd::CheckPathExists {
                path: "M:\\tank".into()
            },
        ]
    );
    w.send(Ev::RemapTargetChecked {
        path: "/media".into(),
        state: PathState::Exists,
    });
    w.send(Ev::RemapTargetChecked {
        path: "M:\\tank".into(),
        state: PathState::Missing,
    });
    let rules = server(&w).rules;
    assert_eq!(rules[0].target_warning, None);
    assert_eq!(
        rules[1].target_warning.as_ref().map(|m| m.id),
        Some("settings-remap-warning-target-missing")
    );
    // an edit asks again, so a Missing answer does not stick
    w.drain_commands();
    w.send(add("/b", "/typo"));
    let cmds = w.drain_commands();
    let asked: Vec<Cmd> = cmds
        .iter()
        .filter(|c| matches!(c, Cmd::CheckPathExists { .. }))
        .cloned()
        .collect();
    assert_eq!(asked.len(), 3);
    for c in &cmds {
        if let Cmd::WriteConfig { id, .. } = c {
            w.send(Ev::ConfigWritten { id: *id });
        }
    }
    w.drain_commands();
    assert!(asked.contains(&Cmd::CheckPathExists {
        path: "/typo".into()
    }));
    // a reload from disk asks again too
    w.send(Ev::ConfigReloaded {
        text: DOC.replace("# my config", "# edited"),
    });
    assert_eq!(
        w.drain_commands()
            .into_iter()
            .filter(|c| matches!(c, Cmd::CheckPathExists { .. }))
            .count(),
        2
    );
}

#[test]
fn a_hand_written_windows_target_with_slashes_remaps_with_backslashes() {
    let doc = "[servers.\"http://srv.test\"]\nusername = \"ann\"\n[[servers.\"http://srv.test\".remap]]\nfrom = \"/mnt/tank\"\nto = \"X:/media\"\n";
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    w.send(test_path("/mnt/tank/a/b.mkv"));
    assert_eq!(server(&w).test.unwrap().result, "X:\\media\\a\\b.mkv");
}

#[test]
fn the_model_and_config_report_the_same_problem_for_a_malformed_rule() {
    for (to, id) in [
        ("relative", "settings-remap-error-to-malformed"),
        ("", "settings-remap-error-to-empty"),
    ] {
        let doc = format!(
            "[servers.\"{SRV}\"]\nusername = \"ann\"\n[[servers.\"{SRV}\".remap]]\nfrom = \"/a\"\nto = \"{to}\"\n"
        );
        // Config refuses the document...
        assert!(matches!(
            Config::parse(&doc),
            Err(ConfigError::InvalidRemap { index: 0, .. })
        ));
        // ...the model keeps the Server and shows the same message as when typed
        let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
        let v = server(&w);
        assert!(v.rules.is_empty());
        let (index, message) = v.config_error.unwrap();
        assert_eq!((index, message.id), (0, id));
        w.send(add("/a", to));
        assert_eq!(server(&w).error.map(|m| m.id), Some(id));
        // and the problem is reported on the form
        assert!(!w.view().form_errors.is_empty());
    }
}

#[test]
fn a_suggested_prefix_offered_by_two_databases_is_offered_once_first_wins() {
    let mut w = native();
    w.drain_commands();
    w.send(Ev::RemapImportRequested { server: SRV.into() });
    w.send(Ev::RemapSuggestionsReported {
        server: SRV.into(),
        result: Ok(vec![
            RemapRuleText::new("/new", "/first"),
            RemapRuleText::new("/new", "/second"),
        ]),
    });
    let offered = server(&w).import.unwrap();
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].to, "/first");
}

#[test]
fn the_web_model_asks_the_host_to_load_the_stored_rules() {
    let w = SettingsWindow::new(
        "",
        Platform {
            remap_in_web_storage: true,
            remap_servers: vec![SRV.into()],
            ..Platform::default()
        },
    );
    let mut w = w.unwrap();
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::LoadRemapRules { server: SRV.into() }]
    );
}

#[test]
fn web_rules_go_through_the_storage_command_and_never_the_config() {
    let mut w = web();
    assert!(w.view().remap.servers.is_empty());
    w.send(Ev::RemapRulesLoaded {
        server: SRV.into(),
        rules: vec![RemapRuleText::new("/mnt/tank", "/Volumes/tank")],
    });
    assert_eq!(pairs(&w), vec![pair("/mnt/tank", "/Volumes/tank")]);
    assert!(w.drain_commands().is_empty());

    w.send(add("/srv", "Z:\\srv"));
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::StoreRemapRules {
            server: SRV.into(),
            rules: vec![
                RemapRuleText::new("/mnt/tank", "/Volumes/tank"),
                RemapRuleText::new("/srv", "Z:\\srv"),
            ],
        }]
    );
    // no existence checks for a target on another computer
    w.send(Ev::RemapRuleRemoved {
        server: SRV.into(),
        index: 0,
    });
    assert!(
        w.drain_commands()
            .iter()
            .all(|c| matches!(c, Cmd::StoreRemapRules { .. }))
    );
}

fn new_row(w: &SettingsWindow) -> (String, String) {
    let s = server(w);
    (s.new_from, s.new_to)
}

fn typed(from: &str, to: &str) -> Ev {
    Ev::RemapNewRuleEdited {
        server: SRV.into(),
        from: from.into(),
        to: to.into(),
    }
}

#[test]
fn the_model_keeps_the_text_of_the_add_row_until_the_rule_is_accepted() {
    let mut w = web();
    w.send(Ev::RemapRulesLoaded {
        server: SRV.into(),
        rules: vec![],
    });
    assert_eq!(new_row(&w), (String::new(), String::new()));
    w.send(typed("media", "/mnt/media"));
    assert_eq!(new_row(&w), ("media".into(), "/mnt/media".into()));
    // refused: the text stays, with the reason
    w.send(add("media", "/mnt/media"));
    assert!(server(&w).error.is_some());
    assert_eq!(new_row(&w), ("media".into(), "/mnt/media".into()));
    // accepted: the row is empty again
    w.send(typed("/media", "/mnt/media"));
    w.send(add("/media", "/mnt/media"));
    assert_eq!(pairs(&w), vec![pair("/media", "/mnt/media")]);
    assert_eq!(new_row(&w), (String::new(), String::new()));
}

#[test]
fn a_late_rules_loaded_does_not_wipe_what_was_typed() {
    let mut w = web();
    w.send(typed("/new", "/mnt/new"));
    w.send(Ev::RemapRulesLoaded {
        server: SRV.into(),
        rules: vec![RemapRuleText::new("/a", "/b")],
    });
    assert_eq!(new_row(&w), ("/new".into(), "/mnt/new".into()));
}

#[test]
fn the_web_model_imports_suggested_rules_for_its_own_server_only() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            remap_in_web_storage: true,
            remap_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.drain_commands();
    w.send(Ev::RemapRulesLoaded {
        server: SRV.into(),
        rules: Vec::new(),
    });
    w.send(Ev::RemapImportRequested { server: SRV.into() });
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::FetchRemapSuggestions {
            server: SRV.into(),
            storage: None,
            pin: None
        }]
    );
    assert!(server(&w).import_fetching);
    w.send(Ev::RemapSuggestionsReported {
        server: SRV.into(),
        result: Ok(suggestions()),
    });
    assert_eq!(server(&w).import.unwrap().len(), 3);

    // a Server the page does not keep rules for gets no call
    w.send(Ev::RemapImportRequested {
        server: "http://other".into(),
    });
    assert!(w.drain_commands().is_empty());
}

// ---- second review of ticket 17 ----

#[test]
fn a_rule_moved_behind_another_stays_moved_after_a_refused_write() {
    let mut w = native();
    w.send(Ev::RemapRuleMoved {
        server: SRV.into(),
        index: 1,
        to_index: 0,
    });
    let cmds = w.drain_commands();
    let Some(Cmd::WriteConfig { id, text, .. }) = cmds
        .iter()
        .find(|c| matches!(c, Cmd::WriteConfig { .. }))
        .cloned()
    else {
        panic!("{cmds:?}")
    };
    let moved = vec![
        pair("/mnt/tank", "M:\\tank"),
        pair("/mnt/tank/media", "/media"),
    ];
    assert_eq!(pairs(&w), moved);
    w.send(Ev::ConfigWriteRefused {
        id,
        current: format!("outside_key = 5\n{DOC}"),
    });
    let again = written(w.drain_commands());
    assert!(again.contains("outside_key = 5"), "{again}");
    assert_eq!(pairs(&w), moved);
    let reread = SettingsWindow::new(&again, Platform::default()).unwrap();
    assert_eq!(pairs(&reread), moved, "{again}");
    let _ = text;
}

#[test]
fn a_rule_moved_by_us_keeps_the_rules_the_file_added_in_place() {
    let mut w = native();
    w.send(Ev::RemapRuleMoved {
        server: SRV.into(),
        index: 1,
        to_index: 0,
    });
    let cmds = w.drain_commands();
    let Some(Cmd::WriteConfig { id, .. }) = cmds
        .iter()
        .find(|c| matches!(c, Cmd::WriteConfig { .. }))
        .cloned()
    else {
        panic!("{cmds:?}")
    };
    let theirs = format!(
        "{DOC}\n[[servers.\"http://srv.test\".remap]]\nfrom = \"/mnt/new\"\nto = \"/new\"\n"
    );
    w.send(Ev::ConfigWriteRefused {
        id,
        current: theirs,
    });
    let again = written(w.drain_commands());
    let reread = SettingsWindow::new(&again, Platform::default()).unwrap();
    let got = pairs(&reread);
    assert_eq!(got.len(), 3, "{again}");
    let at = |p: &str| got.iter().position(|(f, _)| f == p).unwrap();
    assert!(at("/mnt/tank") < at("/mnt/tank/media"), "{got:?}");
    assert!(got.contains(&pair("/mnt/new", "/new")));
}

#[test]
fn a_refused_edit_names_its_row_and_a_refused_add_names_none() {
    let mut w = native();
    w.send(Ev::RemapRuleEdited {
        server: SRV.into(),
        index: 1,
        from: "nope".into(),
        to: "/x".into(),
    });
    let s = server(&w);
    assert!(s.error.is_some());
    assert_eq!(s.error_row, Some(1));
    w.send(add("nope", "/x"));
    assert_eq!(server(&w).error_row, None);
    assert!(server(&w).error.is_some());
    w.send(add("/ok", "/x"));
    assert_eq!(server(&w).error, None);
    assert_eq!(server(&w).error_row, None);
}

#[test]
fn a_move_names_the_position_the_rule_went_to_until_the_next_change() {
    let mut w = native();
    assert_eq!(server(&w).moved_row, None);
    w.send(Ev::RemapRuleMoved {
        server: SRV.into(),
        index: 1,
        to_index: 0,
    });
    assert_eq!(server(&w).moved_row, Some(0));
    w.send(add("/b", "/b"));
    assert_eq!(server(&w).moved_row, None);
}

#[test]
fn every_move_counts_so_the_same_position_twice_is_a_new_move() {
    let mut w = native();
    let before = server(&w).move_serial;
    w.send(Ev::RemapRuleMoved {
        server: SRV.into(),
        index: 1,
        to_index: 0,
    });
    let first = server(&w).move_serial;
    w.send(Ev::RemapRuleMoved {
        server: SRV.into(),
        index: 1,
        to_index: 0,
    });
    assert!(first > before && server(&w).move_serial > first);
    assert_eq!(server(&w).moved_row, Some(0));
}

// ---- an order set outside stays unless the User changed it (settings-save/08) ----

/// A config with these rules, `from` named and mapped to itself in caps.
fn rules_doc(froms: &[&str]) -> String {
    let mut doc = "[servers.\"http://srv.test\"]\nusername = \"ann\"\n".to_string();
    for f in froms {
        doc += &format!(
            "\n[[servers.\"http://srv.test\".remap]]\nfrom = \"/{f}\"\nto = \"/{}\"\n",
            f.to_uppercase()
        );
    }
    doc
}

/// Makes `edit` on [a, b, c], then the watcher reports [c, b, a] before the
/// write is answered. Returns the `from`s of the write planned again.
fn reordered_outside(edit: Ev) -> Vec<String> {
    let mut w = SettingsWindow::new(&rules_doc(&["a", "b", "c"]), Platform::default()).unwrap();
    w.send(edit);
    w.drain_commands();
    w.send(Ev::ConfigReloaded {
        text: rules_doc(&["c", "b", "a"]),
    });
    let text = written(w.drain_commands());
    let again = SettingsWindow::new(&text, Platform::default()).unwrap();
    pairs(&again).into_iter().map(|(from, _)| from).collect()
}

#[test]
fn an_added_rule_on_its_way_keeps_an_order_set_outside() {
    assert_eq!(reordered_outside(add("/d", "/D")), ["/c", "/b", "/a", "/d"]);
}

#[test]
fn a_removed_rule_on_its_way_keeps_an_order_set_outside() {
    let remove = Ev::RemapRuleRemoved {
        server: SRV.into(),
        index: 1,
    };
    assert_eq!(reordered_outside(remove), ["/c", "/a"]);
}

#[test]
fn an_edited_rule_keeps_its_place_in_an_order_set_outside() {
    let edit = Ev::RemapRuleEdited {
        server: SRV.into(),
        index: 0,
        from: "/a2".into(),
        to: "/A".into(),
    };
    assert_eq!(reordered_outside(edit), ["/c", "/b", "/a2"]);
}

#[test]
fn a_move_by_the_user_wins_over_an_order_set_outside() {
    let to_front = Ev::RemapRuleMoved {
        server: SRV.into(),
        index: 1,
        to_index: 0,
    };
    assert_eq!(reordered_outside(to_front), ["/b", "/a", "/c"]);
}
