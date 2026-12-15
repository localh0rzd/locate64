use locate64_gui::render::{HighlightRun, byte_to_char, char_to_byte, highlight_segments};

fn seg(text: &str, highlighted: bool) -> HighlightRun {
    HighlightRun {
        text: text.into(),
        highlighted,
    }
}

#[test]
fn highlight_splits_text_at_range_edges() {
    assert_eq!(
        highlight_segments("report.txt", &[0..3, 7..10]),
        vec![seg("rep", true), seg("ort.", false), seg("txt", true)]
    );
}

#[test]
fn highlight_without_ranges_is_one_plain_segment() {
    assert_eq!(highlight_segments("a", &[]), vec![seg("a", false)]);
    assert_eq!(highlight_segments("", &[]), Vec::<HighlightRun>::new());
}

#[test]
fn highlight_merges_overlaps_and_ignores_unsliceable_ranges() {
    // "é" is two bytes: 1..2 is not a char boundary; 9..12 is out of bounds.
    assert_eq!(
        highlight_segments("é-ab", &[2..4, 3..5, 1..2, 9..12]),
        vec![seg("é", false), seg("-ab", true)]
    );
}

#[test]
fn cursor_converts_between_bytes_and_characters() {
    let text = "aé中z";
    assert_eq!(byte_to_char(text, 0), 0);
    assert_eq!(byte_to_char(text, 3), 2);
    assert_eq!(byte_to_char(text, 6), 3);
    assert_eq!(char_to_byte(text, 2), 3);
    assert_eq!(char_to_byte(text, 4), text.len());
    // Past the end clamps.
    assert_eq!(char_to_byte(text, 99), text.len());
    assert_eq!(byte_to_char(text, 99), 4);
}

mod headers {
    use locate64_core::search_window::Column;
    use locate64_core::{Direction, Order, SortKey};
    use locate64_gui::render::{SortMark, addable_columns, header_cells};

    #[test]
    fn default_headers_are_sortable_and_not_removable() {
        let cols = [Column::Name, Column::Path, Column::Size, Column::Modified];
        let cells = header_cells(&cols, Order::Ranked);
        let labels: Vec<_> = cells.iter().map(|c| c.label).collect();
        assert_eq!(labels, ["Name", "Path", "Size", "Modified"]);
        assert!(cells.iter().all(|c| c.sortable && !c.removable));
        assert!(cells.iter().all(|c| c.mark == SortMark::None));
    }

    #[test]
    fn the_sorted_header_carries_the_direction() {
        let cols = [Column::Name, Column::Size];
        let up = header_cells(&cols, Order::By(SortKey::Size, Direction::Ascending));
        assert_eq!(up[1].mark, SortMark::Ascending);
        assert_eq!(up[0].mark, SortMark::None);
        let down = header_cells(&cols, Order::By(SortKey::Size, Direction::Descending));
        assert_eq!(down[1].mark, SortMark::Descending);
    }

    #[test]
    fn optional_columns_without_a_sort_key_are_not_clickable_but_removable() {
        let cols = [Column::Name, Column::Ext, Column::Created];
        let cells = header_cells(&cols, Order::Ranked);
        assert!(!cells[1].sortable && cells[1].removable);
        assert!(cells[2].sortable && cells[2].removable);
    }

    #[test]
    fn the_column_picker_offers_the_optional_columns_not_yet_shown() {
        let cols = [Column::Name, Column::Ext];
        assert_eq!(
            addable_columns(&cols),
            vec![Column::Created, Column::Type, Column::Flags]
        );
    }
}

mod chips {
    use locate64_core::search_window::{Chip, ChipState, ChipView};
    use locate64_gui::render::{ChipKind, chip_by_name, chip_cells, chip_label};

    fn view(chip: Chip, state: ChipState) -> ChipView {
        ChipView { chip, state }
    }

    #[test]
    fn chips_show_their_modifier_and_value() {
        let cells = chip_cells(&[
            view(Chip::Type, ChipState::Unset),
            view(Chip::Size, ChipState::Set(">1mb".into())),
            view(Chip::Ext, ChipState::Custom),
            view(Chip::Case, ChipState::Set(String::new())),
            view(Chip::Fold, ChipState::Set("off".into())),
        ]);
        let texts: Vec<_> = cells.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            ["type", "size: >1mb", "ext: custom", "case", "fold: off"]
        );
        let kinds: Vec<_> = cells.iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            [
                ChipKind::Unset,
                ChipKind::Set,
                ChipKind::Custom,
                ChipKind::Set,
                ChipKind::Set
            ]
        );
    }

    #[test]
    fn chips_are_labelled_with_a_capital() {
        let cells = chip_cells(&[
            view(Chip::Type, ChipState::Unset),
            view(Chip::Size, ChipState::Set(">1mb".into())),
            view(Chip::Fold, ChipState::Set("off".into())),
        ]);
        let labels: Vec<_> = cells.iter().map(|c| chip_label(&c.text)).collect();
        assert_eq!(labels, ["Type", "Size: >1mb", "Fold: off"]);
        assert_eq!(chip_label(""), "");
    }

    #[test]
    fn only_case_and_fold_are_toggles_and_the_value_is_kept_for_editing() {
        let cells = chip_cells(&[
            view(Chip::Size, ChipState::Set(">1mb".into())),
            view(Chip::Case, ChipState::Set(String::new())),
            view(Chip::Fold, ChipState::Unset),
        ]);
        assert!(!cells[0].toggle && cells[0].value == ">1mb");
        assert!(cells[1].toggle && cells[2].toggle);
    }

    #[test]
    fn chips_are_found_by_their_modifier_name() {
        assert_eq!(chip_by_name("created"), Some(Chip::Created));
        assert_eq!(chip_by_name("fold"), Some(Chip::Fold));
        assert_eq!(chip_by_name("nope"), None);
    }
}

mod window {
    use locate64_core::WireHit;
    use locate64_core::search_window::{
        Action, ClickModifier, Column, Platform, RemapRule, SearchWindow, SearchWindowEvent as Ev,
        Source, SourceId, ViewState,
    };
    use locate64_gui::render::{
        HighlightRun, action_cells, chip_toggle_event, row_view, status_line,
    };
    use serde_json::json;

    const SERVER: &str = "http://srv.test";

    fn wire(path: &str, size: u64, name_ranges: &[[usize; 2]], folded: Option<&str>) -> WireHit {
        serde_json::from_value(json!({
            "database": "media", "path": path, "type": "file",
            "flags": {"hidden": true, "system": false, "readonly": false, "symlink": false},
            "size": size, "folder_size": null, "entry_count": null, "mtime": 0, "btime": null,
            "name_match_ranges": name_ranges, "path_match_ranges": [[1, 4]],
            "folded_name": folded, "rank_class": "substring"
        }))
        .unwrap()
    }

    fn wire_with_links(path: &str, web_link: &str, web_folder_link: Option<&str>) -> WireHit {
        serde_json::from_value(json!({
            "database": "media", "path": path, "type": "file",
            "flags": {"hidden": false, "system": false, "readonly": false, "symlink": false},
            "size": 1, "folder_size": null, "entry_count": null, "mtime": 0, "btime": null,
            "name_match_ranges": [], "path_match_ranges": [],
            "folded_name": null, "rank_class": "substring",
            "web_link": web_link, "web_folder_link": web_folder_link
        }))
        .unwrap()
    }

    fn server_window(hits: Vec<WireHit>, query: &str) -> SearchWindow {
        let mut w = SearchWindow::new(
            vec![Source::server("media@srv", SERVER, "media")],
            Platform::default(),
        );
        w.send(Ev::RemapRulesChanged {
            server: SERVER.into(),
            rules: vec![RemapRule::new("/srv/media", "/mnt/m")],
        });
        w.send(Ev::QueryChanged(query.into()));
        w.drain_commands();
        w.send(Ev::DebounceElapsed { generation: 1 });
        w.send(Ev::ServerPauseElapsed { generation: 1 });
        let total = hits.len() as u64;
        w.send(Ev::ServerPageReceived {
            generation: 1,
            source: SourceId::new("media@srv"),
            offset: 0,
            hits: hits.into_iter().map(Into::into).collect(),
            total,
            capped: false,
        });
        w.send(Ev::ServerSearchFinished {
            generation: 1,
            source: SourceId::new("media@srv"),
        });
        w
    }

    fn view_of(w: &SearchWindow) -> ViewState {
        w.view()
    }

    #[test]
    fn a_row_shows_the_remapped_path_with_highlights_and_tooltips() {
        let w = server_window(
            vec![wire(
                "/srv/media/Café.mkv",
                2048,
                &[[0, 3]],
                Some("cafe.mkv"),
            )],
            "caf",
        );
        let v = view_of(&w);
        let row = row_view(&v.rows[0], &v.columns);
        assert_eq!(row.path_tooltip, "/srv/media/Café.mkv");
        assert_eq!(row.folded_name.as_deref(), Some("cafe.mkv"));
        assert_eq!(
            row.name_segments[0],
            HighlightRun {
                text: "Caf".into(),
                highlighted: true
            }
        );
        let path: String = row.path_segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(path, "/mnt/m/Café.mkv");
        assert_eq!(row.cells.size, "2.0 KiB");
        assert_eq!(row.source_id, "media@srv");
        assert_eq!(row.published_path, "/srv/media/Café.mkv");
        assert!(!row.selected);
    }

    fn folder_wire(path: &str, folder_size: Option<u64>) -> WireHit {
        serde_json::from_value(json!({
            "database": "media", "path": path, "type": "dir",
            "flags": {"hidden": false, "system": false, "readonly": false, "symlink": false},
            "size": null, "folder_size": folder_size, "entry_count": 3, "mtime": 0, "btime": null,
            "name_match_ranges": [], "path_match_ranges": [],
            "folded_name": null, "rank_class": "substring"
        }))
        .unwrap()
    }

    #[test]
    fn a_folders_size_cell_shows_folder_size_with_an_indexed_size_hint_and_label() {
        let w = server_window(
            vec![
                folder_wire("/x/shows", Some(3 * 1024 * 1024)),
                wire("/x/shows.txt", 2048, &[], None),
            ],
            "shows",
        );
        let v = view_of(&w);
        let folder = v.rows.iter().find(|r| r.hit.name() == "shows").unwrap();
        let file = v.rows.iter().find(|r| r.hit.name() == "shows.txt").unwrap();
        let folder = row_view(folder, &v.columns);
        assert_eq!(folder.cells.size, "3.0 MiB");
        assert_eq!(folder.size_tooltip, "indexed size");
        assert_eq!(folder.size_label, "Size: 3.0 MiB indexed size");
        let file = row_view(file, &v.columns);
        assert_eq!(file.cells.size, "2.0 KiB");
        assert_eq!(file.size_tooltip, "");
        assert_eq!(file.size_label, "Size: 2.0 KiB");
    }

    #[test]
    fn a_folder_without_a_folder_size_has_no_hint_and_no_dangling_label() {
        let w = server_window(vec![folder_wire("/x/shows", None)], "shows");
        let v = view_of(&w);
        let row = row_view(&v.rows[0], &v.columns);
        assert_eq!(row.cells.size, "");
        assert_eq!(row.size_tooltip, "");
        assert_eq!(row.size_label, "Size:");
    }

    #[test]
    fn a_row_without_folded_name_has_no_marker_and_extras_follow_the_columns() {
        let mut w = server_window(vec![wire("/x/a.tar.gz", 1, &[], None)], "a");
        w.send(Ev::ColumnAdded(Column::Ext));
        w.send(Ev::ColumnAdded(Column::Flags));
        w.send(Ev::ColumnAdded(Column::Type));
        let v = view_of(&w);
        let row = row_view(&v.rows[0], &v.columns);
        assert_eq!(row.folded_name, None);
        assert_eq!(row.extras, ["gz", "hidden", "file"]);
    }

    #[test]
    fn a_row_shows_the_globe_only_when_its_hit_has_a_web_link() {
        let linked = wire_with_links("/x/a.txt", "https://files.example/a.txt", None);
        let w = server_window(vec![linked, wire("/x/b.txt", 1, &[], None)], "a");
        let v = view_of(&w);
        assert!(row_view(&v.rows[0], &v.columns).has_web_link);
        assert!(!row_view(&v.rows[1], &v.columns).has_web_link);
    }

    #[test]
    fn status_line_shows_count_time_and_selection_size() {
        let mut w = server_window(
            vec![
                wire("/a/x.bin", 1536, &[], None),
                wire("/a/y.bin", 1024, &[], None),
            ],
            "bin",
        );
        let status = status_line(&view_of(&w));
        assert_eq!(status.hits, "2 Hits");
        assert_eq!(status.selection, "");
        assert_eq!(status.error, "");
        w.send(Ev::SelectAll);
        let status = status_line(&view_of(&w));
        assert_eq!(status.selection, "2 selected (2.5 KiB)");
    }

    #[test]
    fn status_summary_joins_only_the_parts_that_exist() {
        let w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        assert_eq!(status_line(&w.view()).summary, "Ready");
        let done = server_window(vec![wire("/a/x.bin", 1, &[], None)], "bin");
        let s = status_line(&done.view());
        // No search time yet in this fixture: no trailing separator either.
        assert_eq!(s.elapsed, "");
        assert_eq!(s.summary, "1 Hits");
        // Pending: no hit count, only the marker; never a leading separator.
        let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        w.send(Ev::QueryChanged("a".into()));
        assert_eq!(status_line(&w.view()).summary, "\u{2026}");
    }

    #[test]
    fn a_capped_summary_keeps_the_hit_text_and_the_marker() {
        let mut w = SearchWindow::new(
            vec![Source::server("media@srv", SERVER, "media")],
            Platform::default(),
        );
        w.send(Ev::QueryChanged("bin".into()));
        w.drain_commands();
        w.send(Ev::DebounceElapsed { generation: 1 });
        w.send(Ev::ServerPauseElapsed { generation: 1 });
        w.send(Ev::ServerPageReceived {
            generation: 1,
            source: SourceId::new("media@srv"),
            offset: 0,
            hits: vec![wire("/srv/media/x.bin", 1, &[], None).into()],
            total: 20_000,
            capped: true,
        });
        w.send(Ev::ServerSearchFinished {
            generation: 1,
            source: SourceId::new("media@srv"),
        });
        let s = status_line(&view_of(&w));
        assert!(
            !s.hits.is_empty() && s.summary.starts_with(&s.hits),
            "{s:?}"
        );
        assert!(s.summary.contains('\u{2026}'), "{s:?}");
    }

    #[test]
    fn status_line_says_ready_on_the_start_panel() {
        let w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        assert_eq!(status_line(&w.view()).hits, "Ready");
    }

    #[test]
    fn status_line_marks_an_incomplete_result_from_the_view_and_reports_query_errors() {
        let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        w.send(Ev::QueryChanged("a".into()));
        let v = w.view();
        assert!(!v.complete);
        assert_eq!(status_line(&v).marker, "\u{2026}");
        assert_eq!(status_line(&v).hits, "");
        w.send(Ev::QueryChanged("(a".into()));
        assert_eq!(
            status_line(&w.view()).error,
            "Unclosed parenthesis at character 1"
        );
        let done = server_window(vec![wire("/a/x.bin", 1, &[], None)], "bin");
        let v = done.view();
        assert!(v.complete);
        assert_eq!(status_line(&v).marker, "");
    }

    #[test]
    fn the_sort_reset_control_shows_unless_the_order_is_ranked() {
        use locate64_core::{Direction, Order, SortKey};
        use locate64_gui::render::has_sort_reset;
        assert!(!has_sort_reset(Order::Ranked));
        assert!(has_sort_reset(Order::By(
            SortKey::Name,
            Direction::Ascending
        )));
    }

    #[test]
    fn the_action_bar_is_empty_until_something_is_selected_then_has_tooltips() {
        let mut w = server_window(vec![wire("/other/x.bin", 1, &[], None)], "bin");
        assert!(action_cells(&view_of(&w).actions).is_empty());
        let key = view_of(&w).rows[0].key();
        w.send(Ev::HitClicked {
            hit: key,
            modifier: ClickModifier::Plain,
        });
        let cells = action_cells(&view_of(&w).actions);
        let open = cells.iter().find(|c| c.action == Action::Open).unwrap();
        assert_eq!(open.label, "Open");
        // No Remap rule matches /other: native actions are disabled with a reason.
        assert!(!open.enabled);
        assert_eq!(
            open.tooltip,
            "No Remap rule maps /other/x.bin to a local path."
        );
        let copy = cells.iter().find(|c| c.action == Action::CopyPath).unwrap();
        assert!(copy.enabled && copy.tooltip.is_empty());
        let with = cells.iter().find(|c| c.action == Action::OpenWith).unwrap();
        assert_eq!(with.label, "Open with \u{25b8}");
        assert!(!with.enabled);
    }

    #[test]
    fn the_web_folder_actions_are_drawn_after_the_web_link_ones_for_a_hit_with_a_folder_link() {
        let linked = wire_with_links(
            "/x/a.txt",
            "https://files.example/x/a.txt",
            Some("https://files.example/x/"),
        );
        let mut w = server_window(vec![linked], "a");
        let key = view_of(&w).rows[0].key();
        w.send(Ev::HitClicked {
            hit: key,
            modifier: ClickModifier::Plain,
        });
        w.send(Ev::ContextMenuRequested {
            hit: view_of(&w).rows[0].key(),
        });
        let v = view_of(&w);
        for items in [&v.actions, &v.context_menu] {
            let labels: Vec<_> = action_cells(items).iter().map(|c| c.label).collect();
            let at = labels.iter().position(|l| *l == "Copy web link").unwrap();
            assert_eq!(
                labels[at + 1..at + 3],
                ["Open web folder in browser", "Copy web folder link"]
            );
        }
    }

    #[test]
    fn open_with_keeps_the_models_enablement() {
        let mut w = server_window(vec![wire("/srv/media/x.bin", 1, &[], None)], "bin");
        let key = view_of(&w).rows[0].key();
        w.send(Ev::HitClicked {
            hit: key,
            modifier: ClickModifier::Plain,
        });
        let batch = w
            .drain_commands()
            .into_iter()
            .find_map(|c| match c {
                locate64_core::search_window::SearchWindowCommand::CheckPathsExist {
                    batch,
                    ..
                } => Some(batch),
                _ => None,
            })
            .expect("a CheckPathsExist command");
        w.send(Ev::PathsChecked {
            batch,
            results: vec![(
                "/mnt/m/x.bin".into(),
                locate64_core::search_window::PathState::Exists,
            )],
        });
        let cells = action_cells(&view_of(&w).actions);
        let with = cells.iter().find(|c| c.action == Action::OpenWith).unwrap();
        assert!(with.enabled && with.tooltip.is_empty());
    }

    #[test]
    fn the_marker_shows_only_while_results_are_in_flight() {
        let w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        // Start panel: no search, no marker.
        assert_eq!(status_line(&w.view()).marker, "");
    }

    #[test]
    fn a_multibyte_replacement_leaves_the_model_cursor_where_the_field_reports_it() {
        let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        w.send(Ev::QueryChanged("\u{e9}".into()));
        w.send(Ev::CursorMoved(1));
        // "é" is selected and typed over with "ab": the field's cursor is at 2.
        w.send(Ev::QueryChanged("ab".into()));
        w.send(Ev::CursorMoved(2));
        assert_eq!(w.view().cursor, 2);
        let mut sync = locate64_gui::render::QuerySync::default();
        sync.adopt("ab", w.view().cursor);
        assert_eq!(sync.push("ab", w.view().cursor), None);
    }

    #[test]
    fn toggling_a_chip_sets_it_when_unset_and_clears_it_when_set() {
        use locate64_core::search_window::{Chip, ChipState, ChipView};
        use locate64_gui::render::chip_cells;
        let cell = |state| {
            chip_cells(&[ChipView {
                chip: Chip::Case,
                state,
            }])
            .remove(0)
        };
        assert_eq!(
            chip_toggle_event(&cell(ChipState::Unset)),
            Ev::ChipSet {
                chip: Chip::Case,
                value: String::new()
            }
        );
        assert_eq!(
            chip_toggle_event(&cell(ChipState::Set(String::new()))),
            Ev::ChipCleared(Chip::Case)
        );
    }
}

mod input {
    use locate64_core::search_window::ClickModifier;
    use locate64_gui::render::{QueryFieldUpdate, QuerySync, click_modifier, open_many_prompt};

    #[test]
    fn modifiers_map_to_click_kinds() {
        assert_eq!(click_modifier(false, false), ClickModifier::Plain);
        assert_eq!(click_modifier(true, false), ClickModifier::Toggle);
        assert_eq!(click_modifier(false, true), ClickModifier::Range);
        assert_eq!(click_modifier(true, true), ClickModifier::Range);
    }

    #[test]
    fn the_field_is_pushed_only_when_the_models_text_or_cursor_changed() {
        let mut sync = QuerySync::default();
        // First render: push, with the cursor converted from characters to bytes.
        assert_eq!(
            sync.push("é size:1", 2),
            Some(QueryFieldUpdate {
                text: "é size:1".into(),
                cursor_byte: 3
            })
        );
        // The same pair again (a queued result arrived): the field is left alone,
        // wherever the user has moved the cursor meanwhile.
        assert_eq!(sync.push("é size:1", 2), None);
        // The model rewrote the Query (a chip edit): push again.
        assert!(sync.push("é size:2", 2).is_some());
        // Only the cursor moved in the model.
        assert_eq!(
            sync.push("é size:2", 0),
            Some(QueryFieldUpdate {
                text: "é size:2".into(),
                cursor_byte: 0
            })
        );
    }

    #[test]
    fn adopting_the_fields_own_state_suppresses_the_push() {
        let mut sync = QuerySync::default();
        sync.adopt("abc", 3);
        assert_eq!(sync.push("abc", 3), None);
        assert!(sync.push("abcd", 4).is_some());
    }

    #[test]
    fn the_open_many_question_names_the_count() {
        assert_eq!(open_many_prompt(12), "Open 12 items at once?");
    }
}

mod streaming {
    use locate64_core::search_window::{
        Platform, SearchWindow, SearchWindowEvent as Ev, Source, SourceId,
    };
    use locate64_gui::render::{new_above_text, status_line};

    #[test]
    fn the_new_above_pill_counts_hits() {
        assert_eq!(new_above_text(0), "");
        assert_eq!(new_above_text(1), "\u{2191} 1 new above");
        assert_eq!(new_above_text(25), "\u{2191} 25 new above");
    }

    #[test]
    fn a_running_stream_shows_progress_for_the_status_bar() {
        let src = Source::server("m@http://a", "http://a", "m");
        let mut w = SearchWindow::new(vec![src.clone()], Platform::default());
        assert_eq!(status_line(&w.view()).streaming, "");
        w.send(Ev::QueryChanged("a".into()));
        w.send(Ev::EnterPressed);
        let generation = w
            .drain_commands()
            .into_iter()
            .find_map(|c| match c {
                locate64_core::search_window::SearchWindowCommand::StartServerSearch {
                    generation,
                    ..
                } => Some(generation),
                _ => None,
            })
            .expect("a Server search starts");
        let id = SourceId::new("m@http://a");
        w.send(Ev::StreamStarted {
            generation,
            source: id,
        });
        assert_eq!(
            status_line(&w.view()).streaming,
            "Searching\u{2026} 0 Hits so far"
        );
        // The marker stays out of the summary while the streaming text shows.
        let summary = status_line(&w.view()).summary;
        assert!(!summary.contains('\u{2026}'), "{summary:?}");
        assert!(!summary.starts_with('\u{b7}'), "{summary:?}");
    }
}

#[test]
fn the_default_handler_is_marked_in_its_label() {
    use locate64_gui::desktop::Handler;
    use locate64_gui::render::handler_label;
    let mut h = Handler {
        id: "a.desktop".into(),
        name: "Alpha".into(),
        icon: None,
        is_default: false,
    };
    assert_eq!(handler_label(&h), "Alpha");
    h.is_default = true;
    assert_eq!(handler_label(&h), "Alpha (default)");
}

mod column_widths {
    use locate64_gui::render::{ColumnWidths, column_widths};

    fn total(w: &ColumnWidths, source: bool, extras: usize) -> f32 {
        w.name
            + w.path
            + w.size
            + w.modified
            + if source { w.source } else { 0.0 }
            + w.extra * extras as f32
    }

    #[test]
    fn a_wide_window_gives_the_fixed_columns_their_size_and_splits_the_rest() {
        let w = column_widths(1000.0, false, 0);
        assert_eq!((w.size, w.modified), (92.0, 136.0));
        assert!((total(&w, false, 0) - 1000.0).abs() < 0.01);
        assert!(w.path > w.name);
    }

    #[test]
    fn a_1200px_window_with_sidebar_preview_source_and_an_extra_column_fits() {
        // 1200 - 240 sidebar - 7 splitter - 360 Preview - 24 gutter.
        let available = 569.0;
        let w = column_widths(available, true, 1);
        assert!(total(&w, true, 1) <= available + 0.01);
        assert!(w.name > 0.0 && w.path > 0.0 && w.size > 0.0);
    }

    #[test]
    fn a_640px_window_with_preview_fits() {
        // 640 - 240 - 7 - 200 - 24.
        let available = 169.0;
        let w = column_widths(available, false, 0);
        assert!(total(&w, false, 0) <= available + 0.01);
        assert!(w.name > 0.0 && w.path > 0.0);
    }

    #[test]
    fn the_columns_never_sum_past_the_width_at_any_size() {
        for source in [false, true] {
            for extras in 0..4 {
                for available in (0..1600).step_by(7) {
                    let a = available as f32;
                    let w = column_widths(a, source, extras);
                    assert!(
                        total(&w, source, extras) <= a + 0.01,
                        "{a} {source} {extras}"
                    );
                }
            }
        }
    }

    #[test]
    fn with_the_preview_open_the_source_column_shrinks_before_name_does() {
        let w = column_widths(592.0, true, 0);
        assert!((w.name - 200.0).abs() < 0.01, "{w:?}");
        assert!((w.path - 100.0).abs() < 0.01, "{w:?}");
        assert!((w.source - 64.0).abs() < 0.01, "{w:?}");
        assert!(total(&w, true, 0) <= 592.0 + 0.01);
    }

    #[test]
    fn source_never_shrinks_below_its_minimum_and_extras_still_fit() {
        let w = column_widths(520.0, true, 1);
        assert!(
            w.source >= 59.99 && w.name >= 80.0 && w.path >= 50.0,
            "{w:?}"
        );
        assert!(total(&w, true, 1) <= 520.0 + 0.01);
        let w = column_widths(592.0, false, 0);
        assert!(w.name >= 190.0 && w.path >= 50.0, "{w:?}");
    }

    #[test]
    fn a_wide_window_keeps_the_full_source_width() {
        let w = column_widths(1100.0, true, 0);
        assert_eq!(w.source, 160.0);
    }

    #[test]
    fn widths_change_continuously_with_the_room() {
        for source in [false, true] {
            for extras in 0..3 {
                let mut prev = column_widths(0.0, source, extras);
                for step in 1..2000 {
                    let w = column_widths(step as f32 * 0.5, source, extras);
                    for (a, b) in [
                        (prev.name, w.name),
                        (prev.path, w.path),
                        (prev.source, w.source),
                        (prev.size, w.size),
                    ] {
                        assert!((a - b).abs() < 1.5, "jump at {step}: {prev:?} {w:?}");
                    }
                    prev = w;
                }
            }
        }
    }
}

mod dragged_column_widths {
    use locate64_core::search_window::Column;
    use locate64_gui::render::{
        DraggedWidths, FittedWidths, MIN_DRAGGED, WidthKey, column_widths, dragged_width,
        fitted_widths,
    };

    fn dragged(pairs: &[(WidthKey, f32)]) -> DraggedWidths {
        pairs
            .iter()
            .map(|(k, w)| (k.as_str().to_owned(), *w))
            .collect()
    }

    fn total(w: &FittedWidths) -> f32 {
        w.name + w.path + w.size + w.modified + w.source + w.extras.iter().sum::<f32>()
    }

    #[test]
    fn with_nothing_dragged_the_widths_are_the_automatic_ones() {
        let auto = column_widths(1000.0, true, 1);
        let w = fitted_widths(1000.0, true, &[Column::Ext], &DraggedWidths::new());
        assert_eq!(
            (w.name, w.path, w.size, w.modified, w.source, w.extras),
            (
                auto.name,
                auto.path,
                auto.size,
                auto.modified,
                auto.source,
                vec![auto.extra]
            )
        );
    }

    #[test]
    fn a_dragged_fixed_column_keeps_its_width_and_name_and_path_share_the_rest() {
        let d = dragged(&[(WidthKey::Column(Column::Size), 200.0)]);
        let w = fitted_widths(1000.0, false, &[], &d);
        assert_eq!(w.size, 200.0);
        assert!((total(&w) - 1000.0).abs() < 0.01);
    }

    #[test]
    fn a_dragged_name_gives_path_the_rest() {
        let d = dragged(&[(WidthKey::Column(Column::Name), 500.0)]);
        let w = fitted_widths(1000.0, false, &[], &d);
        assert_eq!(w.name, 500.0);
        assert!((w.path - (1000.0 - 500.0 - w.size - w.modified)).abs() < 0.01);
    }

    #[test]
    fn each_extra_column_has_its_own_width() {
        let d = dragged(&[(WidthKey::Column(Column::Type), 180.0)]);
        let w = fitted_widths(1200.0, false, &[Column::Ext, Column::Type], &d);
        assert_eq!(w.extras[1], 180.0);
        assert_ne!(w.extras[0], 180.0);
    }

    #[test]
    fn a_widths_dragged_for_a_hidden_column_change_nothing() {
        let d = dragged(&[
            (WidthKey::Source, 300.0),
            (WidthKey::Column(Column::Flags), 300.0),
        ]);
        let w = fitted_widths(1000.0, false, &[], &d);
        assert_eq!(w, fitted_widths(1000.0, false, &[], &DraggedWidths::new()));
    }

    #[test]
    fn columns_that_no_longer_fit_shrink_in_proportion() {
        let d = dragged(&[
            (WidthKey::Column(Column::Name), 600.0),
            (WidthKey::Column(Column::Path), 600.0),
        ]);
        let w = fitted_widths(800.0, true, &[], &d);
        assert!((total(&w) - 800.0).abs() < 0.01);
        assert!((w.name - w.path).abs() < 0.01);
    }

    #[test]
    fn both_name_and_path_dragged_can_leave_room_at_the_right() {
        let d = dragged(&[
            (WidthKey::Column(Column::Name), 200.0),
            (WidthKey::Column(Column::Path), 200.0),
        ]);
        let w = fitted_widths(1200.0, false, &[], &d);
        assert_eq!((w.name, w.path), (200.0, 200.0));
        assert!(total(&w) < 1200.0);
    }

    #[test]
    fn a_drag_stops_at_the_minimum_and_where_name_and_path_reach_theirs() {
        let none = DraggedWidths::new();
        let size = WidthKey::Column(Column::Size);
        assert_eq!(
            dragged_width(1000.0, false, &[], &none, size, 3.0),
            MIN_DRAGGED
        );
        let widest = dragged_width(1000.0, false, &[], &none, size, 5000.0);
        let d = dragged(&[(size, widest)]);
        let w = fitted_widths(1000.0, false, &[], &d);
        assert!((total(&w) - 1000.0).abs() < 0.01);
        assert!(w.name >= 79.9 && w.path >= 49.9, "{w:?}");
    }

    #[test]
    fn a_drag_of_name_keeps_path_its_minimum() {
        let none = DraggedWidths::new();
        let name = WidthKey::Column(Column::Name);
        let widest = dragged_width(1000.0, false, &[], &none, name, 5000.0);
        let w = fitted_widths(1000.0, false, &[], &dragged(&[(name, widest)]));
        assert!((total(&w) - 1000.0).abs() < 0.01);
        assert!((w.path - 50.0).abs() < 0.01, "{w:?}");
    }
}

mod column_width_file {
    use locate64_gui::column_widths::{load, store};
    use locate64_gui::render::DraggedWidths;

    #[test]
    fn stored_widths_load_back_and_a_missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).is_empty());
        let widths: DraggedWidths = [("size".to_owned(), 120.0)].into_iter().collect();
        store(dir.path(), &widths).unwrap();
        assert_eq!(load(dir.path()), widths);
    }
}
