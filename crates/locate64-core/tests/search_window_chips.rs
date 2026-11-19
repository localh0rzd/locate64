use locate64_core::search_window::{
    Chip, ChipState, Platform, SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev,
    Source,
};

fn window() -> SearchWindow {
    SearchWindow::new(vec![Source::local("home")], Platform::default())
}

fn typed(text: &str) -> SearchWindow {
    let mut w = window();
    w.send(Ev::QueryChanged(text.into()));
    w
}

fn state(w: &SearchWindow, chip: Chip) -> Option<ChipState> {
    w.view()
        .chips
        .iter()
        .find(|c| c.chip == chip)
        .map(|c| c.state.clone())
}

fn set(value: &str) -> ChipState {
    ChipState::Set(value.into())
}

#[test]
fn type_size_modified_and_ext_chips_are_always_shown() {
    let w = window();
    let shown: Vec<Chip> = w.view().chips.iter().map(|c| c.chip).collect();
    assert_eq!(shown, [Chip::Type, Chip::Size, Chip::Modified, Chip::Ext]);
    assert!(w.view().chips.iter().all(|c| c.state == ChipState::Unset));
}

#[test]
fn a_typed_modifier_lights_its_chip_with_its_value() {
    let w = typed("report size:>1M ext:mkv,mp4 type:dir");
    assert_eq!(state(&w, Chip::Size), Some(set(">1M")));
    assert_eq!(state(&w, Chip::Ext), Some(set("mkv,mp4")));
    assert_eq!(state(&w, Chip::Type), Some(set("dir")));
    assert_eq!(state(&w, Chip::Modified), Some(ChipState::Unset));
}

#[test]
fn a_quoted_value_is_shown_without_its_quotes() {
    let w = typed(r#"path:"my docs""#);
    assert_eq!(state(&w, Chip::Path), Some(set("my docs")));
}

#[test]
fn a_typed_modifier_of_a_plus_filter_chip_shows_that_chip() {
    let w = typed("created:2024 case: fold:off regex:^a.*z$");
    let v = w.view();
    let shown: Vec<Chip> = v.chips.iter().map(|c| c.chip).collect();
    assert_eq!(
        shown,
        [
            Chip::Type,
            Chip::Size,
            Chip::Modified,
            Chip::Ext,
            Chip::Created,
            Chip::Regex,
            Chip::Case,
            Chip::Fold
        ]
    );
    assert_eq!(state(&w, Chip::Created), Some(set("2024")));
    assert_eq!(state(&w, Chip::Case), Some(set("")));
    assert_eq!(state(&w, Chip::Fold), Some(set("off")));
    assert_eq!(v.filter_menu, [Chip::Path]);
}

#[test]
fn plus_filter_offers_created_path_regex_case_and_fold() {
    let mut w = window();
    assert_eq!(
        w.view().filter_menu,
        [
            Chip::Created,
            Chip::Path,
            Chip::Regex,
            Chip::Case,
            Chip::Fold
        ]
    );
    w.send(Ev::FilterChipAdded(Chip::Path));
    let v = w.view();
    assert_eq!(v.chips.last().map(|c| c.chip), Some(Chip::Path));
    assert_eq!(state(&w, Chip::Path), Some(ChipState::Unset));
    assert_eq!(
        v.filter_menu,
        [Chip::Created, Chip::Regex, Chip::Case, Chip::Fold]
    );
}

#[test]
fn modifiers_under_or_negation_groups_or_repeated_show_the_chip_as_custom() {
    for query in [
        "a OR size:>1M",
        "-size:>1M",
        "(a OR b) (size:>1M)",
        "size:>1M size:<5M",
    ] {
        let w = typed(query);
        assert_eq!(state(&w, Chip::Size), Some(ChipState::Custom), "{query}");
    }
    // A modifier at the top level next to a custom one of another name stays set.
    let w = typed("a OR size:>1M ext:txt");
    assert_eq!(state(&w, Chip::Ext), Some(ChipState::Custom));
    let w = typed("ext:txt -size:>1M");
    assert_eq!(state(&w, Chip::Ext), Some(set("txt")));
    assert_eq!(state(&w, Chip::Size), Some(ChipState::Custom));
}

#[test]
fn a_per_term_case_modifier_is_custom_for_the_case_chip() {
    let w = typed("case:Report");
    assert_eq!(state(&w, Chip::Case), Some(ChipState::Custom));
}

#[test]
fn chips_keep_the_last_good_query_while_the_text_is_malformed() {
    let mut w = typed("size:>1M");
    w.send(Ev::QueryChanged("size:>1M (".into()));
    assert_eq!(state(&w, Chip::Size), Some(set(">1M")));
}

// ---- edits ----

fn edit(w: &mut SearchWindow, event: Ev) -> (String, usize) {
    w.send(event);
    let v = w.view();
    (v.query, v.cursor)
}

#[test]
fn setting_a_chip_appends_its_modifier_to_the_query() {
    let mut w = typed("report");
    let (text, _) = edit(
        &mut w,
        Ev::ChipSet {
            chip: Chip::Size,
            value: ">1M".into(),
        },
    );
    assert_eq!(text, "report size:>1M");
    assert_eq!(state(&w, Chip::Size), Some(set(">1M")));
}

#[test]
fn setting_a_chip_on_an_empty_query_leaves_the_start_panel_and_searches() {
    let mut w = window();
    w.send(Ev::ChipSet {
        chip: Chip::Type,
        value: "dir".into(),
    });
    assert_eq!(w.view().query, "type:dir");
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::ScheduleDebounce { .. }]
    ));
}

#[test]
fn a_chip_edit_sends_the_new_query_text_to_local_and_server_searches() {
    let mut w = SearchWindow::new(
        vec![Source::local("home"), Source::server("m@s", "s", "m")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("a".into()));
    w.drain_commands();
    w.send(Ev::ChipSet {
        chip: Chip::Ext,
        value: "mkv".into(),
    });
    let cmds = w.drain_commands();
    let generation = match cmds[0] {
        Cmd::ScheduleDebounce { generation, .. } => generation,
        ref other => panic!("{other:?}"),
    };
    w.send(Ev::EnterPressed);
    let cmds = w.drain_commands();
    assert!(cmds.iter().any(|c| matches!(c,
        Cmd::RunLocalSearch { generation: g, query, .. } if *g == generation && query == "a ext:mkv")));
    assert!(cmds.iter().any(|c| matches!(c,
        Cmd::StartServerSearch { generation: g, query, .. } if *g == generation && query == "a ext:mkv")));
}

#[test]
fn setting_a_chip_replaces_only_its_value() {
    let mut w = typed("a size:>1M  b");
    let (text, _) = edit(
        &mut w,
        Ev::ChipSet {
            chip: Chip::Size,
            value: "<5K".into(),
        },
    );
    assert_eq!(text, "a size:<5K  b");
}

#[test]
fn a_value_with_spaces_is_quoted() {
    let mut w = typed("a");
    let (text, _) = edit(
        &mut w,
        Ev::ChipSet {
            chip: Chip::Path,
            value: r#"my "docs""#.into(),
        },
    );
    assert_eq!(text, r#"a path:"my \"docs\"""#);
    assert_eq!(state(&w, Chip::Path), Some(set(r#"my "docs""#)));
}

#[test]
fn case_and_fold_chips_write_their_bare_forms() {
    let mut w = typed("a");
    w.send(Ev::ChipSet {
        chip: Chip::Case,
        value: String::new(),
    });
    w.send(Ev::ChipSet {
        chip: Chip::Fold,
        value: "off".into(),
    });
    assert_eq!(w.view().query, "a case: fold:off");
    w.send(Ev::ChipCleared(Chip::Case));
    assert_eq!(w.view().query, "a fold:off");
}

#[test]
fn clearing_a_chip_removes_only_that_modifier_and_one_gap() {
    for (before, chip, after) in [
        ("a size:>1M b", Chip::Size, "a b"),
        ("a size:>1M", Chip::Size, "a"),
        ("size:>1M a", Chip::Size, "a"),
        ("size:>1M", Chip::Size, ""),
        (r#"a path:"x y" b"#, Chip::Path, "a b"),
        ("(a OR b) ext:txt", Chip::Ext, "(a OR b)"),
    ] {
        let mut w = typed(before);
        w.send(Ev::ChipCleared(chip));
        assert_eq!(w.view().query, after, "{before}");
    }
}

#[test]
fn clearing_to_an_empty_query_returns_to_the_start_panel() {
    let mut w = typed("size:>1M");
    w.send(Ev::ChipCleared(Chip::Size));
    assert_eq!(
        w.view().mode,
        locate64_core::search_window::Mode::StartPanel
    );
}

#[test]
fn setting_a_chip_with_an_empty_value_clears_it() {
    let mut w = typed("a size:>1M");
    w.send(Ev::ChipSet {
        chip: Chip::Size,
        value: "  ".into(),
    });
    assert_eq!(w.view().query, "a");
}

#[test]
fn appending_to_an_or_query_wraps_it_so_the_chip_applies_to_all() {
    let mut w = typed("a OR b");
    w.send(Ev::ChipSet {
        chip: Chip::Ext,
        value: "txt".into(),
    });
    assert_eq!(w.view().query, "(a OR b) ext:txt");
    assert_eq!(state(&w, Chip::Ext), Some(set("txt")));
}

#[test]
fn an_extra_chip_hides_again_when_cleared() {
    let mut w = window();
    w.send(Ev::FilterChipAdded(Chip::Path));
    w.send(Ev::ChipSet {
        chip: Chip::Path,
        value: "src".into(),
    });
    w.send(Ev::ChipCleared(Chip::Path));
    assert_eq!(state(&w, Chip::Path), None);
}

#[test]
fn an_invalid_chip_value_is_refused_with_a_notice() {
    for (chip, value) in [(Chip::Size, "lots"), (Chip::Type, "bogus")] {
        let mut w = typed("a");
        w.send(Ev::ChipSet {
            chip,
            value: value.into(),
        });
        let v = w.view();
        assert_eq!(v.query, "a");
        assert_eq!(v.query_error, None);
        let notice = v.chip_notice.expect("a notice");
        assert_eq!(notice.id, "chip-invalid-value");
        assert!(notice.args.iter().any(|(k, _)| *k == "value"));
    }
}

#[test]
fn a_replaced_value_is_separated_from_a_following_group() {
    let mut w = typed("path:x(foo)");
    w.send(Ev::ChipSet {
        chip: Chip::Path,
        value: "x y".into(),
    });
    let v = w.view();
    assert_eq!(v.query, r#"path:"x y" (foo)"#);
    assert_eq!(v.query_error, None);
}

#[test]
fn fold_off_is_shown_as_off_whatever_its_casing() {
    assert_eq!(state(&typed("fold:OFF"), Chip::Fold), Some(set("off")));
}

#[test]
fn ext_values_lose_whitespace_around_commas() {
    let mut w = typed("a");
    w.send(Ev::ChipSet {
        chip: Chip::Ext,
        value: "mkv, mp4".into(),
    });
    assert_eq!(w.view().query, "a ext:mkv,mp4");
}

#[test]
fn an_empty_set_hides_an_added_chip_like_clearing() {
    let mut w = window();
    w.send(Ev::FilterChipAdded(Chip::Path));
    w.send(Ev::ChipSet {
        chip: Chip::Path,
        value: "".into(),
    });
    assert_eq!(state(&w, Chip::Path), None);
}

#[test]
fn a_refused_clear_keeps_an_added_chip() {
    let mut w = typed("-path:x");
    w.send(Ev::FilterChipAdded(Chip::Path));
    w.send(Ev::ChipCleared(Chip::Path));
    assert_eq!(state(&w, Chip::Path), Some(ChipState::Custom));
    w.send(Ev::QueryChanged("a".into()));
    assert_eq!(state(&w, Chip::Path), Some(ChipState::Unset));
}

#[test]
fn the_chip_notice_goes_away_on_the_next_chip_event_or_cursor_move() {
    for event in [Ev::CursorMoved(0), Ev::FilterChipAdded(Chip::Path)] {
        let mut w = typed("-size:>1M");
        w.send(Ev::ChipCleared(Chip::Size));
        assert!(w.view().chip_notice.is_some());
        w.send(event);
        assert_eq!(w.view().chip_notice, None);
    }
}

// ---- cursor ----

#[test]
fn a_cursor_before_the_edit_stays_put() {
    let mut w = typed("a size:>1M b");
    w.send(Ev::CursorMoved(1));
    let (_, cursor) = edit(
        &mut w,
        Ev::ChipSet {
            chip: Chip::Size,
            value: "<5K".into(),
        },
    );
    assert_eq!(cursor, 1);
}

#[test]
fn a_cursor_after_the_edit_shifts_with_the_text() {
    let mut w = typed("a size:>1M b");
    w.send(Ev::CursorMoved(12)); // end
    let (text, cursor) = edit(
        &mut w,
        Ev::ChipSet {
            chip: Chip::Size,
            value: "<5".into(),
        },
    );
    assert_eq!(text, "a size:<5 b");
    assert_eq!(cursor, 11);
    w.send(Ev::ChipCleared(Chip::Size));
    assert_eq!(w.view().query, "a b");
    assert_eq!(w.view().cursor, 3);
}

#[test]
fn a_cursor_inside_a_removed_modifier_moves_to_where_it_was() {
    let mut w = typed("a size:>1M b");
    w.send(Ev::CursorMoved(5));
    let (text, cursor) = edit(&mut w, Ev::ChipCleared(Chip::Size));
    assert_eq!(text, "a b");
    assert_eq!(cursor, 2);
}

#[test]
fn a_cursor_at_the_end_follows_an_appended_modifier() {
    let mut w = typed("report");
    w.send(Ev::CursorMoved(6));
    let (_, cursor) = edit(
        &mut w,
        Ev::ChipSet {
            chip: Chip::Size,
            value: ">1M".into(),
        },
    );
    assert_eq!(cursor, "report size:>1M".len());
}

#[test]
fn a_cursor_in_the_middle_is_unmoved_by_an_appended_modifier_and_counts_characters() {
    let mut w = typed("äb c");
    w.send(Ev::CursorMoved(2));
    let (text, cursor) = edit(
        &mut w,
        Ev::ChipSet {
            chip: Chip::Type,
            value: "dir".into(),
        },
    );
    assert_eq!(text, "äb c type:dir");
    assert_eq!(cursor, 2);
}

#[test]
fn typing_clamps_the_cursor_to_the_text() {
    let mut w = typed("abcdef");
    w.send(Ev::CursorMoved(6));
    w.send(Ev::QueryChanged("ab".into()));
    assert_eq!(w.view().cursor, 2);
}

// ---- custom ----

#[test]
fn editing_a_custom_chip_changes_nothing_and_points_to_the_query() {
    let mut w = typed("a OR size:>1M");
    w.send(Ev::ChipSet {
        chip: Chip::Size,
        value: "<5K".into(),
    });
    let v = w.view();
    assert_eq!(v.query, "a OR size:>1M");
    let notice = v.chip_notice.expect("a notice");
    assert_eq!(notice.id, "chip-custom-edit-in-query");
    // The notice goes away with the next edit.
    w.send(Ev::QueryChanged("a OR size:>1M b".into()));
    assert_eq!(w.view().chip_notice, None);
}

#[test]
fn clearing_a_custom_chip_is_refused_too() {
    let mut w = typed("-size:>1M");
    w.send(Ev::ChipCleared(Chip::Size));
    assert_eq!(w.view().query, "-size:>1M");
    assert!(w.view().chip_notice.is_some());
}

#[test]
fn chip_edits_are_ignored_while_the_query_text_is_malformed() {
    let mut w = typed("a size:>1M");
    w.send(Ev::QueryChanged("a size:>1M (".into()));
    w.send(Ev::ChipCleared(Chip::Size));
    assert_eq!(w.view().query, "a size:>1M (");
}
