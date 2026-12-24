//! The Remap rules section as flat lines, and the model events their
//! controls stand for.

use locate64_core::RemapRuleText;
use locate64_core::search_window::PathState;
use locate64_core::settings_window::{
    Platform, ServerListFailure, SettingsCategory, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev,
};
use locate64_gui::settings_remap_rows::{
    RemapAct, RemapKind, RemapLabels, RemapLine, RemapRef, event, lines,
};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"ann\"\ntoken_id = 7\ntoken_storage = \"file\"\n\n[[servers.\"http://srv.test\".remap]]\nfrom = \"/mnt/tank/media\"\nto = \"/media\"\n\n[[servers.\"http://srv.test\".remap]]\nfrom = \"/mnt/tank\"\nto = \"M:\\\\tank\"\n";

fn window(doc: &str) -> SettingsWindow {
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    w.send(Ev::Opened);
    w.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
    w.drain_commands();
    w
}

fn shown(w: &SettingsWindow) -> Vec<(RemapRef, RemapLine)> {
    lines(&w.view())
}

fn kinds(w: &SettingsWindow) -> Vec<RemapKind> {
    shown(w).iter().map(|(_, l)| l.kind).collect()
}

fn of_kind(w: &SettingsWindow, kind: RemapKind, nth: usize) -> (RemapRef, RemapLine) {
    shown(w)
        .into_iter()
        .filter(|(_, l)| l.kind == kind)
        .nth(nth)
        .unwrap()
}

fn rule_texts(w: &SettingsWindow) -> Vec<(String, String)> {
    w.view().remap.servers[0]
        .rules
        .iter()
        .map(|r| (r.from.clone(), r.to.clone()))
        .collect()
}

#[test]
fn there_are_no_lines_without_a_server_or_on_another_page() {
    let w = window("");
    assert!(shown(&w).is_empty());
    let mut w = window(DOC);
    w.send(Ev::CategoryChosen(SettingsCategory::General));
    assert!(shown(&w).is_empty());
}

#[test]
fn a_server_with_rules_shows_the_text_the_server_and_its_rules_in_order() {
    let w = window(DOC);
    assert_eq!(
        kinds(&w),
        [
            RemapKind::Intro,
            RemapKind::Server,
            RemapKind::Row,
            RemapKind::Row,
            RemapKind::AddForm,
            RemapKind::TestPath,
            RemapKind::ImportTools,
        ]
    );
    assert_eq!(
        of_kind(&w, RemapKind::Intro, 0).1.text,
        "The first matching rule wins"
    );
    assert_eq!(of_kind(&w, RemapKind::Server, 0).1.text, SRV);
    let first = of_kind(&w, RemapKind::Row, 0);
    assert_eq!(first.0.index, Some(0));
    assert_eq!(
        (first.1.from.as_str(), first.1.to.as_str()),
        ("/mnt/tank/media", "/media")
    );
    assert!(!first.1.can_up && first.1.can_down);
    let second = of_kind(&w, RemapKind::Row, 1);
    assert!(second.1.can_up && !second.1.can_down);
}

#[test]
fn a_server_without_rules_still_has_the_add_form() {
    let w = window("[servers.\"http://srv.test\"]\nusername = \"ann\"\ntoken_storage = \"file\"\n");
    assert_eq!(
        kinds(&w),
        [
            RemapKind::Intro,
            RemapKind::Server,
            RemapKind::AddForm,
            RemapKind::TestPath,
            RemapKind::ImportTools,
        ]
    );
}

#[test]
fn editing_removing_and_reordering_a_rule_sends_the_model_events() {
    let mut w = window(DOC);
    let row = of_kind(&w, RemapKind::Row, 0);
    let commit = |from: &str, to: &str| RemapAct::Commit {
        from: from.into(),
        to: to.into(),
    };
    // nothing changed: nothing sent
    assert_eq!(event(&row, commit("/mnt/tank/media", "/media")), None);
    let edit = event(&row, commit("/mnt/tank/media", "Z:\\")).unwrap();
    assert_eq!(
        edit,
        Ev::RemapRuleEdited {
            server: SRV.into(),
            index: 0,
            from: "/mnt/tank/media".into(),
            to: "Z:\\".into(),
        }
    );
    w.send(edit);
    assert_eq!(rule_texts(&w)[0].1, "Z:\\");
    let row = of_kind(&w, RemapKind::Row, 0);
    w.send(event(&row, commit("/a", "Z:\\")).unwrap());
    assert_eq!(rule_texts(&w)[0], ("/a".into(), "Z:\\".into()));

    // the first rule cannot go up, the last cannot go down
    assert_eq!(
        event(&of_kind(&w, RemapKind::Row, 0), RemapAct::MoveUp),
        None
    );
    assert_eq!(
        event(&of_kind(&w, RemapKind::Row, 1), RemapAct::MoveDown),
        None
    );
    let down = event(&of_kind(&w, RemapKind::Row, 0), RemapAct::MoveDown).unwrap();
    assert_eq!(
        down,
        Ev::RemapRuleMoved {
            server: SRV.into(),
            index: 0,
            to_index: 1
        }
    );
    w.send(down);
    assert_eq!(rule_texts(&w)[1].0, "/a");
    let up = event(&of_kind(&w, RemapKind::Row, 1), RemapAct::MoveUp).unwrap();
    assert_eq!(
        up,
        Ev::RemapRuleMoved {
            server: SRV.into(),
            index: 1,
            to_index: 0
        }
    );
    w.send(up);
    assert_eq!(rule_texts(&w)[0].0, "/a");

    let remove = event(&of_kind(&w, RemapKind::Row, 0), RemapAct::Remove).unwrap();
    w.send(remove);
    assert_eq!(rule_texts(&w), [("/mnt/tank".into(), "M:\\tank".into())]);
}

#[test]
fn the_add_form_keeps_what_is_typed_adds_and_says_why_it_refused() {
    let mut w = window(DOC);
    let form = of_kind(&w, RemapKind::AddForm, 0);
    assert_eq!(
        event(
            &form,
            RemapAct::Add {
                from: String::new(),
                to: String::new()
            }
        ),
        None
    );
    let typed = event(
        &form,
        RemapAct::NewEdited {
            from: "/srv".into(),
            to: "Z:\\".into(),
        },
    )
    .unwrap();
    w.send(typed);
    let form = of_kind(&w, RemapKind::AddForm, 0);
    assert_eq!((form.1.from.as_str(), form.1.to.as_str()), ("/srv", "Z:\\"));
    // a refused rule leaves a message and the list alone
    w.send(
        event(
            &form,
            RemapAct::Add {
                from: "srv".into(),
                to: "Z:\\".into(),
            },
        )
        .unwrap(),
    );
    assert_eq!(rule_texts(&w).len(), 2);
    let error = of_kind(&w, RemapKind::Error, 0);
    assert_eq!(error.1.note, "The Published path must start with /");
    // an add's error stays after the form
    assert_eq!(error.0.index, None);
    assert_eq!(kinds(&w)[kinds(&w).len() - 4], RemapKind::AddForm);
    // an accepted one is appended and the form is empty again
    w.send(
        event(
            &form,
            RemapAct::Add {
                from: "/srv".into(),
                to: "Z:\\".into(),
            },
        )
        .unwrap(),
    );
    assert_eq!(rule_texts(&w)[2], ("/srv".into(), "Z:\\".into()));
    assert!(shown(&w).iter().all(|(_, l)| l.kind != RemapKind::Error));
    let form = of_kind(&w, RemapKind::AddForm, 0);
    assert_eq!((form.1.from.as_str(), form.1.to.as_str()), ("", ""));
}

#[test]
fn a_target_that_is_not_there_is_warned_about_on_its_row() {
    let mut w = window(DOC);
    assert!(of_kind(&w, RemapKind::Row, 1).1.warning.is_empty());
    w.send(Ev::RemapTargetChecked {
        path: "M:\\tank".into(),
        state: PathState::Missing,
    });
    w.send(Ev::RemapTargetChecked {
        path: "/media".into(),
        state: PathState::Unreachable,
    });
    assert_eq!(
        of_kind(&w, RemapKind::Row, 1).1.warning,
        "This folder does not exist on this computer"
    );
    assert_eq!(
        of_kind(&w, RemapKind::Row, 0).1.warning,
        "This folder could not be checked"
    );
}

#[test]
fn a_rule_the_config_refuses_is_shown_with_why() {
    let doc =
        format!("{DOC}\n[[servers.\"http://srv.test\".remap]]\nfrom = \"nope\"\nto = \"/x\"\n");
    let w = window(&doc);
    let e = of_kind(&w, RemapKind::ConfigError, 0);
    assert!(e.1.note.contains("must start with /"), "{}", e.1.note);
}

#[test]
fn test_a_path_highlights_the_matching_rule_and_shows_the_result() {
    let mut w = window(DOC);
    let test = of_kind(&w, RemapKind::TestPath, 0);
    assert_eq!(event(&test, RemapAct::TestEdited(String::new())), None);
    w.send(event(&test, RemapAct::TestEdited("/mnt/tank/b/a.txt".into())).unwrap());
    let flags: Vec<bool> = shown(&w)
        .iter()
        .filter(|(_, l)| l.kind == RemapKind::Row)
        .map(|(_, l)| l.matched)
        .collect();
    assert_eq!(flags, [false, true]);
    let result = of_kind(&w, RemapKind::TestResult, 0);
    assert_eq!(result.1.text, "M:\\tank\\b\\a.txt");
    assert_eq!(
        of_kind(&w, RemapKind::TestPath, 0).1.text,
        "/mnt/tank/b/a.txt"
    );

    w.send(Ev::RemapTestPathEdited {
        server: SRV.into(),
        path: "/elsewhere/a.txt".into(),
    });
    let result = of_kind(&w, RemapKind::TestResult, 0);
    assert_eq!(result.1.text, "/elsewhere/a.txt");
    assert_eq!(result.1.note, "No rule matches");
    assert!(shown(&w).iter().all(|(_, l)| !l.matched));
}

fn suggest(w: &mut SettingsWindow, rules: &[(&str, &str)]) {
    let import = event(&of_kind(w, RemapKind::ImportTools, 0), RemapAct::Import).unwrap();
    w.send(import);
    w.send(Ev::RemapSuggestionsReported {
        server: SRV.into(),
        result: Ok(rules
            .iter()
            .map(|(f, t)| RemapRuleText::new(*f, *t))
            .collect()),
    });
}

#[test]
fn import_shows_progress_then_the_check_list_and_imports_the_selected() {
    let mut w = window(DOC);
    let import = event(&of_kind(&w, RemapKind::ImportTools, 0), RemapAct::Import).unwrap();
    assert_eq!(import, Ev::RemapImportRequested { server: SRV.into() });
    w.send(import);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::FetchRemapSuggestions { server, .. }] if server == SRV
    ));
    let tools = of_kind(&w, RemapKind::ImportTools, 0);
    assert!(tools.1.busy);
    assert!(!tools.1.enabled);

    w.send(Ev::RemapSuggestionsReported {
        server: SRV.into(),
        result: Ok(vec![
            RemapRuleText::new("/mnt/tank", "/other"),
            RemapRuleText::new("/new", "/new-target"),
        ]),
    });
    assert!(!of_kind(&w, RemapKind::ImportTools, 0).1.busy);
    let present = of_kind(&w, RemapKind::Suggestion, 0);
    assert!(!present.1.enabled && !present.1.selected);
    assert_eq!(present.1.note, "already a rule");
    let fresh = of_kind(&w, RemapKind::Suggestion, 1);
    assert!(fresh.1.enabled && fresh.1.selected);
    assert_eq!(
        (fresh.1.from.as_str(), fresh.1.to.as_str()),
        ("/new", "/new-target")
    );
    // unticking everything leaves nothing to import
    w.send(event(&fresh, RemapAct::Toggle).unwrap());
    assert!(!of_kind(&w, RemapKind::ImportActions, 0).1.enabled);
    w.send(event(&of_kind(&w, RemapKind::Suggestion, 1), RemapAct::Toggle).unwrap());
    let actions = of_kind(&w, RemapKind::ImportActions, 0);
    assert!(actions.1.enabled);
    w.send(event(&actions, RemapAct::ConfirmImport).unwrap());
    assert_eq!(rule_texts(&w)[2], ("/new".into(), "/new-target".into()));
    assert!(
        shown(&w)
            .iter()
            .all(|(_, l)| l.kind != RemapKind::Suggestion)
    );
}

#[test]
fn cancelling_the_import_closes_the_list_and_a_failed_fetch_says_why() {
    let mut w = window(DOC);
    suggest(&mut w, &[("/new", "/t")]);
    let cancel = event(
        &of_kind(&w, RemapKind::ImportActions, 0),
        RemapAct::CancelImport,
    )
    .unwrap();
    assert_eq!(cancel, Ev::RemapImportCancelled { server: SRV.into() });
    w.send(cancel);
    assert!(
        shown(&w)
            .iter()
            .all(|(_, l)| l.kind != RemapKind::Suggestion)
    );
    assert_eq!(rule_texts(&w).len(), 2);

    let import = event(&of_kind(&w, RemapKind::ImportTools, 0), RemapAct::Import).unwrap();
    w.send(import);
    w.send(Ev::RemapSuggestionsReported {
        server: SRV.into(),
        result: Err(ServerListFailure::Unreachable),
    });
    let tools = of_kind(&w, RemapKind::ImportTools, 0);
    assert_eq!(tools.1.note, "The Server could not be reached.");
    assert!(tools.1.enabled && !tools.1.busy);
}

#[test]
fn a_server_that_suggests_nothing_says_so() {
    let mut w = window(DOC);
    suggest(&mut w, &[]);
    assert_eq!(
        of_kind(&w, RemapKind::ImportActions, 0).1.note,
        "The Server suggests no rules"
    );
}

/// A window a link has asked to add a rule for `/srv/share` to.
fn drafted() -> SettingsWindow {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::RemapRuleDraftRequested {
        server: SRV.into(),
        prefix: "/srv/share".into(),
    });
    w
}

#[test]
fn a_draft_shows_the_prefix_and_confirms_or_cancels() {
    let mut w = drafted();
    // the draft lands on its section
    let draft = of_kind(&w, RemapKind::Draft, 0);
    assert_eq!(draft.1.text, SRV);
    assert_eq!(
        (draft.1.from.as_str(), draft.1.to.as_str()),
        ("/srv/share", "")
    );
    let typed = event(&draft, RemapAct::DraftTargetEdited("Z:\\share".into())).unwrap();
    assert_eq!(
        typed,
        Ev::RemapRuleDraftTargetEdited {
            to: "Z:\\share".into()
        }
    );
    w.send(typed);
    assert_eq!(of_kind(&w, RemapKind::Draft, 0).1.to, "Z:\\share");
    let draft = of_kind(&w, RemapKind::Draft, 0);
    assert_eq!(
        event(&draft, RemapAct::DraftCancel),
        Some(Ev::RemapRuleDraftCancelled)
    );
    w.send(event(&draft, RemapAct::DraftConfirm).unwrap());
    assert!(rule_texts(&w).contains(&("/srv/share".into(), "Z:\\share".into())));
    assert!(shown(&w).iter().all(|(_, l)| l.kind != RemapKind::Draft));
}

#[test]
fn a_refused_draft_stays_with_its_reason() {
    let mut w = drafted();
    let draft = of_kind(&w, RemapKind::Draft, 0);
    w.send(event(&draft, RemapAct::DraftConfirm).unwrap());
    let draft = of_kind(&w, RemapKind::Draft, 0);
    assert_eq!(draft.1.note, "The target is empty");
}

#[test]
fn labels_and_placeholders_have_texts_and_follow_the_platform() {
    let l = RemapLabels::new(true);
    assert_eq!(l.title, "Remap rules");
    assert_eq!(l.from, "Published path");
    assert_eq!(l.to, "Target on this machine");
    assert_eq!(l.add, "Add rule");
    assert_eq!(l.test, "Test a path");
    assert_eq!(l.remove, "Remove");
    assert_eq!(l.matched, "matched");
    assert!(l.placeholder_to.contains("Z:\\") && l.placeholder_to.contains("\\\\host\\share"));
    let p = RemapLabels::new(false);
    assert!(p.placeholder_to.starts_with('/'));
}

#[test]
fn a_refused_edit_says_why_under_its_own_row() {
    let mut w = window(DOC);
    let row = of_kind(&w, RemapKind::Row, 0);
    w.send(
        event(
            &row,
            RemapAct::Commit {
                from: "nope".into(),
                to: "/media".into(),
            },
        )
        .unwrap(),
    );
    // no line of its own: the row has the reason, so no row below moves
    assert_eq!(kinds(&w)[2..4], [RemapKind::Row, RemapKind::Row],);
    assert!(shown(&w).iter().all(|(_, l)| l.kind != RemapKind::Error));
    let row = of_kind(&w, RemapKind::Row, 0);
    assert_eq!(row.1.note, "The Published path must start with /");
    assert_eq!(of_kind(&w, RemapKind::Row, 1).1.note, "");
    // the list is as it was
    assert_eq!(rule_texts(&w)[0].0, "/mnt/tank/media");
}

#[test]
fn the_rule_that_was_moved_takes_the_keyboard_at_its_new_line() {
    let mut w = window(DOC);
    let serials = |w: &SettingsWindow| -> Vec<u64> {
        shown(w)
            .iter()
            .filter(|(_, l)| l.kind == RemapKind::Row)
            .map(|(_, l)| l.focus_serial)
            .collect()
    };
    assert_eq!(serials(&w), [0, 0]);
    w.send(event(&of_kind(&w, RemapKind::Row, 1), RemapAct::MoveUp).unwrap());
    let first = serials(&w);
    assert!(first[0] > 0 && first[1] == 0);
    // another rule moved to the same position is a new move
    w.send(event(&of_kind(&w, RemapKind::Row, 1), RemapAct::MoveUp).unwrap());
    assert!(serials(&w)[0] > first[0]);
    // a later change does not leave the number behind
    w.send(Ev::RemapRuleRemoved {
        server: SRV.into(),
        index: 1,
    });
    assert_eq!(serials(&w), [0]);
}

#[test]
fn the_suggestions_have_a_heading_above_the_check_list() {
    let mut w = window(DOC);
    suggest(&mut w, &[("/new", "/t")]);
    let k = kinds(&w);
    let h = k
        .iter()
        .position(|k| *k == RemapKind::SuggestionsHeading)
        .unwrap();
    assert_eq!(k[h + 1], RemapKind::Suggestion);
    assert_eq!(
        of_kind(&w, RemapKind::SuggestionsHeading, 0).1.text,
        "Suggested rules"
    );
}

/// The last config text the model asked to write.
fn written(w: &mut SettingsWindow) -> String {
    w.drain_commands()
        .into_iter()
        .rev()
        .find_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text),
            _ => None,
        })
        .expect("a WriteConfig")
}

#[test]
fn an_add_edit_remove_and_reorder_write_the_remap_tables_and_the_search_window_follows() {
    use locate64_core::search_window::{RemapRule, SearchWindowEvent};
    use locate64_gui::live_config::LiveConfig;
    let table = format!("[[servers.\"{SRV}\".remap]]");
    let mut w = window(DOC);
    let (mut live, _) = LiveConfig::start(DOC, None);
    let mut step = |w: &mut SettingsWindow, ev: Ev, expect: &[(&str, &str)]| {
        w.send(ev);
        let text = written(w);
        assert_eq!(text.matches(&table).count(), expect.len(), "{text}");
        let changes = live.changed(&text, None);
        let rules: Vec<RemapRule> = expect.iter().map(|(f, t)| RemapRule::new(*f, *t)).collect();
        assert_eq!(
            changes.events,
            vec![SearchWindowEvent::RemapRulesChanged {
                server: SRV.into(),
                rules
            }],
            "{text}"
        );
    };
    let form = of_kind(&w, RemapKind::AddForm, 0);
    let add = event(
        &form,
        RemapAct::Add {
            from: "/srv".into(),
            to: "Z:\\".into(),
        },
    )
    .unwrap();
    step(
        &mut w,
        add,
        &[
            ("/mnt/tank/media", "/media"),
            ("/mnt/tank", "M:\\tank"),
            ("/srv", "Z:\\"),
        ],
    );
    let row = of_kind(&w, RemapKind::Row, 0);
    let edit = event(
        &row,
        RemapAct::Commit {
            from: "/mnt/tank/media".into(),
            to: "\\\\nas\\media".into(),
        },
    )
    .unwrap();
    step(
        &mut w,
        edit,
        &[
            ("/mnt/tank/media", "\\\\nas\\media"),
            ("/mnt/tank", "M:\\tank"),
            ("/srv", "Z:\\"),
        ],
    );
    let up = event(&of_kind(&w, RemapKind::Row, 2), RemapAct::MoveUp).unwrap();
    step(
        &mut w,
        up,
        &[
            ("/mnt/tank/media", "\\\\nas\\media"),
            ("/srv", "Z:\\"),
            ("/mnt/tank", "M:\\tank"),
        ],
    );
    let remove = event(&of_kind(&w, RemapKind::Row, 0), RemapAct::Remove).unwrap();
    step(
        &mut w,
        remove,
        &[("/srv", "Z:\\"), ("/mnt/tank", "M:\\tank")],
    );
}

#[test]
fn typing_into_a_rule_tells_the_model_and_the_line_keeps_the_text() {
    let mut w = window(DOC);
    let both = |from: &str, to: &str| (from.to_string(), to.to_string());
    let typed = |(from, to): (String, String)| RemapAct::Typed { from, to };
    let commit = |(from, to): (String, String)| RemapAct::Commit { from, to };
    let row = of_kind(&w, RemapKind::Row, 0);
    assert_eq!(event(&row, typed(both("/mnt/tank/media", "/media"))), None);
    let text = both("/mnt/tank/media", "/me");
    let ev = event(&row, typed(text.clone())).unwrap();
    assert_eq!(
        ev,
        Ev::RemapRuleTyped {
            server: SRV.into(),
            index: 0,
            from: text.0.clone(),
            to: text.1.clone(),
        }
    );
    w.send(ev);
    let row = of_kind(&w, RemapKind::Row, 0);
    assert_eq!(row.1.to, "/me");
    assert_eq!(rule_texts(&w)[0].1, "/media", "nothing is written");
    // the field is done: the typed text differs from the rule, so it is sent
    assert!(matches!(
        event(&row, commit(text)),
        Some(Ev::RemapRuleEdited { .. })
    ));
    // typed back to what the rule is: nothing left to commit
    w.send(event(&row, typed(both("/mnt/tank/media", "/media"))).unwrap());
    let row = of_kind(&w, RemapKind::Row, 0);
    assert_eq!(event(&row, commit(both("/mnt/tank/media", "/media"))), None);
}
