//! What the view switcher, thumbnail grid, Preview pane, Saved searches,
//! Start panel and User menu show, as plain data.

use locate64_core::WireHit;
use locate64_core::search_window::{
    Platform, SavedSearch, SavedSearchStore, SearchWindow, SearchWindowEvent as Ev, Source,
    SourceId, ViewSettings, ViewState,
};
use serde_json::{Value, json};

const SERVER: &str = "http://srv.test";

fn wire(path: &str, kind: &str, size: u64, folder: Option<(u64, u64)>) -> WireHit {
    wire_folded(path, kind, size, folder, None)
}

fn wire_folded(
    path: &str,
    kind: &str,
    size: u64,
    folder: Option<(u64, u64)>,
    folded: Option<&str>,
) -> WireHit {
    serde_json::from_value(json!({
        "database": "media", "path": path, "type": kind,
        "flags": {"hidden": false, "system": false, "readonly": false, "symlink": false},
        "size": if kind == "file" { json!(size) } else { Value::Null },
        "folder_size": folder.map(|f| f.0), "entry_count": folder.map(|f| f.1),
        "mtime": 1_700_000_000, "btime": null,
        "name_match_ranges": [], "path_match_ranges": [],
        "folded_name": folded, "rank_class": "substring"
    }))
    .unwrap()
}

fn window_with(hits: Vec<WireHit>) -> SearchWindow {
    let mut w = SearchWindow::new(
        vec![Source::server("media@srv", SERVER, "media")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("a".into()));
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

mod preview {
    use super::*;
    use locate64_gui::views::{PreviewKind, preview_cell};

    fn previewed(hit: WireHit) -> ViewState {
        let mut w = window_with(vec![hit]);
        w.send(Ev::PreviewToggled);
        let key = w.view().rows[0].key();
        w.send(Ev::HitClicked {
            hit: key,
            modifier: locate64_core::search_window::ClickModifier::Plain,
        });
        w.view()
    }

    #[test]
    fn nothing_is_shown_while_the_pane_is_closed_or_nothing_is_focused() {
        let w = window_with(vec![wire("/m/a.txt", "file", 5, None)]);
        assert_eq!(preview_cell(&w.view()), None);
        let mut open = window_with(vec![wire("/m/a.txt", "file", 5, None)]);
        open.send(Ev::PreviewToggled);
        assert_eq!(preview_cell(&open.view()), None, "no focused Hit yet");
    }

    #[test]
    fn a_file_shows_its_name_path_size_and_time() {
        let _pin = locate64_gui::format::pin_date_format("en_US.UTF-8", 0);
        let v = previewed(wire("/m/a.txt", "file", 2048, None));
        let cell = preview_cell(&v).unwrap();
        assert_eq!((cell.kind, cell.glyph), (PreviewKind::File, "FILE"));
        assert_eq!(cell.name, "a.txt");
        assert_eq!(cell.path, "/m/a.txt");
        assert_eq!(cell.details, "2.0 KiB \u{b7} 11/14/2023 10:13 PM");
    }

    #[test]
    fn a_folder_shows_entries_and_folder_size() {
        let v = previewed(wire("/m/pics", "dir", 0, Some((3 * 1024 * 1024, 1234))));
        let cell = preview_cell(&v).unwrap();
        assert_eq!((cell.kind, cell.glyph), (PreviewKind::Folder, "DIR"));
        assert_eq!(cell.details, "Folder \u{b7} 1234 Entries \u{b7} 3.0 MiB");
    }

    #[test]
    fn a_folder_with_one_entry_and_one_without_totals() {
        let one = previewed(wire("/m/pics", "dir", 0, Some((10, 1))));
        assert_eq!(
            preview_cell(&one).unwrap().details,
            "Folder \u{b7} 1 Entry \u{b7} 10 B"
        );
        let unknown = previewed(wire("/m/pics", "dir", 0, None));
        assert_eq!(preview_cell(&unknown).unwrap().details, "Folder");
    }
}

mod tiles {
    use super::*;
    use locate64_gui::views::{tile_cell, tile_columns, tile_row_height, visible_tiles};

    #[test]
    fn the_visible_tiles_are_those_of_the_rows_in_the_viewport() {
        let h = tile_row_height(128);
        // top of the list: rows 0 and 1 are in view (the second only partly)
        assert_eq!(visible_tiles(0.0, h * 1.5, 128, 4, 100), 0..8);
        // scrolled half a row: rows 0..=2
        assert_eq!(visible_tiles(h * 0.5, h * 2.0, 128, 4, 100), 0..12);
        // scrolled to row 5 exactly
        assert_eq!(visible_tiles(h * 5.0, h, 128, 4, 100), 20..24);
        // past the end clamps, an empty viewport shows nothing
        assert_eq!(visible_tiles(h * 24.0, h * 3.0, 128, 4, 100), 96..100);
        assert_eq!(visible_tiles(0.0, 0.0, 128, 4, 100), 0..0);
        assert_eq!(visible_tiles(0.0, h, 128, 4, 0), 0..0);
    }

    /// The tiles grow to fill the row: a row of `columns` cells (`views::tile_cell_width`, the
    /// left padding and the gaps) leaves less than a pixel a column at the right.
    #[test]
    fn the_tiles_fill_the_row_at_every_slider_size() {
        use locate64_gui::views::{tile_cell_width, tile_grid};
        for width in [640.0_f32, 1000.0, 1333.0, 1900.0] {
            for kept in [48, 64, 100, 128, 150, 200, 256, 320] {
                let grid = tile_grid(width, kept);
                assert_eq!(grid.columns, tile_columns(width, kept), "{width} {kept}");
                let left = width - grid.columns as f32 * tile_cell_width(grid.size);
                assert!(
                    (0.0..grid.columns as f32).contains(&left),
                    "{width}px at {kept}: {} tiles of {} leave {left}px",
                    grid.columns,
                    grid.size
                );
            }
        }
        // no width yet: one tile at the kept size
        assert_eq!(
            tile_grid(0.0, 128),
            locate64_gui::views::TileGrid {
                columns: 1,
                size: 128
            }
        );
        // narrower than one tile: one tile, as wide as there is room, at least a pixel
        assert_eq!(tile_grid(100.0, 128).size, 88);
        assert_eq!(tile_grid(5.0, 128).size, 1);
    }

    #[test]
    fn as_many_columns_as_fit_and_at_least_one() {
        assert_eq!(tile_columns(0.0, 128), 1);
        assert_eq!(tile_columns(100.0, 128), 1);
        let one = tile_columns(1000.0, 128);
        assert!((6..=7).contains(&one), "{one}");
        assert!(tile_columns(1000.0, 64) > tile_columns(1000.0, 256));
        assert!(tile_row_height(256) > tile_row_height(64));
    }

    #[test]
    fn a_tile_carries_the_hit_identity_and_state() {
        let mut w = window_with(vec![
            wire("/m/a.txt", "file", 5, None),
            wire("/m/pics", "dir", 0, Some((1, 1))),
        ]);
        let rows = w.view().rows;
        w.send(Ev::HitClicked {
            hit: rows[0].key(),
            modifier: locate64_core::search_window::ClickModifier::Plain,
        });
        let v = w.view();
        let tile = tile_cell(&v.rows[0], v.focused_hit.as_ref());
        assert_eq!(tile.published_path, v.rows[0].hit.published_path());
        assert_eq!(tile.source_id, "media@srv");
        assert!(tile.selected && tile.focused && !tile.folder);
        let folder = tile_cell(&v.rows[1], v.focused_hit.as_ref());
        assert!(folder.folder && !folder.selected && !folder.focused);
    }

    #[test]
    fn a_tile_of_a_folded_match_carries_the_name_it_matched_under() {
        let w = window_with(vec![
            wire_folded("/m/Café.mkv", "file", 5, None, Some("cafe.mkv")),
            wire("/m/b.txt", "file", 5, None),
        ]);
        let v = w.view();
        assert_eq!(tile_cell(&v.rows[0], None).folded_name, "cafe.mkv");
        assert_eq!(tile_cell(&v.rows[1], None).folded_name, "");
    }
}

mod saved {
    use super::*;
    use locate64_gui::views::{save_target_labels, saved_lines, start_cells};

    fn saved(name: &str, store: SavedSearchStore) -> SavedSearch {
        SavedSearch {
            name: name.into(),
            store,
            query: format!("q-{name}"),
            settings: ViewSettings::default(),
            id: None,
        }
    }

    fn account() -> SavedSearchStore {
        SavedSearchStore::Account {
            server: SERVER.into(),
        }
    }

    #[test]
    fn lines_name_the_store_and_mark_the_one_in_use() {
        let list = [saved("a", SavedSearchStore::Local), saved("b", account())];
        let lines = saved_lines(&list, Some(&list[1].key()));
        assert_eq!(lines[0].text, "a");
        assert_eq!(lines[0].tooltip, "q-a");
        assert_eq!(lines[0].store, "");
        assert!(!lines[0].active);
        assert_eq!(lines[1].store, SERVER);
        assert!(lines[1].active);
    }

    #[test]
    fn save_targets_are_named_for_the_dialog() {
        assert_eq!(
            save_target_labels(&[SavedSearchStore::Local, account()]),
            ["This computer".to_string(), SERVER.to_string()]
        );
    }

    #[test]
    fn the_start_panel_lists_history_saved_searches_cheat_sheet_and_sources() {
        let mut w = window_with(vec![]);
        w.send(Ev::HistoryLoaded(vec!["ext:rs".into(), "size:>1M".into()]));
        w.send(Ev::SavedSearchesLoaded {
            store: SavedSearchStore::Local,
            searches: vec![saved("pics", SavedSearchStore::Local)],
            skipped: 0,
        });
        w.send(Ev::QueryChanged(String::new()));
        let v = w.view();
        let cells = start_cells(v.start_panel.as_ref().unwrap(), &v.sidebar);
        assert_eq!(cells.history, ["ext:rs", "size:>1M"]);
        assert_eq!(cells.saved.len(), 1);
        assert_eq!(cells.saved[0].text, "pics");
        assert!(cells.cheat.len() >= 10);
        assert_eq!(cells.cheat[0].syntax, "path:src");
        assert!(!cells.cheat[0].text.is_empty());
        assert!(
            !cells.cheat[0].text.starts_with("cheat-"),
            "has English text"
        );
        assert_eq!(cells.sources.len(), 1);
        assert_eq!(cells.sources[0].text, "media");
    }

    #[test]
    fn saved_search_notices_have_text() {
        use locate64_core::search_window::Message;
        use locate64_gui::format::message_text;
        for id in [
            "saved-search-unavailable",
            "saved-search-save-failed",
            "saved-search-skipped",
        ] {
            let text = message_text(&Message::plain(id));
            assert_ne!(text, id);
        }
    }
}

mod user_menu {
    use super::*;
    use locate64_core::search_window::UserMenuItem;
    use locate64_gui::format::sidebar_lines;
    use locate64_gui::views::user_menu_event;

    #[test]
    fn only_server_groups_have_a_menu_and_choosing_forwards_the_item_and_server() {
        let mut w = SearchWindow::new(
            vec![
                Source::local("home"),
                Source::server("media@srv", SERVER, "media"),
            ],
            Platform::default(),
        );
        w.send(Ev::QueryChanged(String::new()));
        let lines = sidebar_lines(&w.view().sidebar);
        // Lines: Local header, home, server header, media.
        assert!(lines[0].user_menu.is_empty());
        assert_eq!(lines[2].server.as_deref(), Some(SERVER));
        let entries: Vec<_> = lines[2]
            .user_menu
            .iter()
            .map(|e| (e.item, e.label))
            .collect();
        assert_eq!(
            entries,
            [
                (UserMenuItem::Account, "Account\u{2026}"),
                (UserMenuItem::AccountSavedSearches, "Account Saved searches"),
                (UserMenuItem::SignOut, "Sign out"),
            ]
        );
        assert_eq!(
            user_menu_event(&lines, 2, 2),
            Some(Ev::UserMenuItemChosen {
                item: UserMenuItem::SignOut,
                server: Some(SERVER.into())
            })
        );
        assert_eq!(user_menu_event(&lines, 0, 0), None);
        assert_eq!(user_menu_event(&lines, 2, 9), None);
        assert_eq!(user_menu_event(&lines, 99, 0), None);
    }
}

#[test]
fn the_start_panel_replaces_the_type_to_search_text() {
    let mut w = window_with(vec![]);
    w.send(Ev::QueryChanged(String::new()));
    assert_eq!(locate64_gui::format::empty_state_text(&w.view()), None);
}

#[test]
fn dragged_widths_and_sizes_become_whole_pixels_within_range() {
    use locate64_core::search_window::{
        MAX_PREVIEW_WIDTH, MAX_THUMBNAIL_SIZE, MIN_PREVIEW_WIDTH, MIN_THUMBNAIL_SIZE,
    };
    use locate64_gui::views::{preview_width_px, thumbnail_size_px};
    assert_eq!(preview_width_px(400.4), 400);
    assert_eq!(preview_width_px(5.0), MIN_PREVIEW_WIDTH);
    assert_eq!(preview_width_px(5000.0), MAX_PREVIEW_WIDTH);
    assert_eq!(preview_width_px(f32::NAN), MIN_PREVIEW_WIDTH);
    assert_eq!(thumbnail_size_px(100.6), 101);
    assert_eq!(thumbnail_size_px(1.0), MIN_THUMBNAIL_SIZE);
    assert_eq!(thumbnail_size_px(9999.0), MAX_THUMBNAIL_SIZE);
}

#[test]
fn dragging_the_thumbnail_slider_applies_only_sizes_that_change_the_grid() {
    use locate64_gui::views::{thumbnail_drag_size, tile_columns};
    let width = 1000.0;
    let mut columns = tile_columns(width, 128);
    let mut applied = 0;
    for px in 128..=320 {
        if let Some(size) = thumbnail_drag_size(width, columns, px as f32) {
            assert_eq!(size, px);
            columns = tile_columns(width, size);
            applied += 1;
        }
        // the grid is always the one of the slider's place
        assert_eq!(columns, tile_columns(width, px));
    }
    assert!((2..10).contains(&applied), "{applied}");
}

mod update_controls {
    use super::*;
    use locate64_core::search_window::{ProgressReport, UpdatePhase, UpdateProgress};
    use locate64_gui::format::sidebar_lines;
    use locate64_gui::views::{
        StopStep, confirmed_stop_event, sync_now_event, update_all_event, update_start_event,
        update_stop_step,
    };
    use std::time::{Duration, UNIX_EPOCH};

    fn at(secs: u64) -> std::time::SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn report(started: u64, now: u64) -> ProgressReport {
        ProgressReport {
            progress: UpdateProgress {
                phase: UpdatePhase::Scanning,
                files: 100,
                folders: 10,
                bytes: 5,
                errors: 0,
                recent_dir: "/x".into(),
                started: at(started),
            },
            previous_entries: Some(1000),
            now: at(now),
        }
    }

    fn mixed() -> SearchWindow {
        let mut w = SearchWindow::new(
            vec![
                Source::local("home"),
                Source::server("media@srv", SERVER, "media"),
            ],
            Platform::default(),
        );
        w.send(Ev::QueryChanged(String::new()));
        w
    }

    // Lines: Local header, home, server header, media.
    fn lines(w: &mut SearchWindow) -> Vec<locate64_gui::format::SidebarLine> {
        sidebar_lines(&w.view().sidebar)
    }

    #[test]
    fn an_idle_local_row_offers_update_now_and_the_local_header_update_all() {
        let mut w = mixed();
        let l = lines(&mut w);
        assert!(l[0].has_update_all && l[0].can_update_all);
        assert!(!l[2].has_update_all);
        assert!(l[1].can_start && !l[1].can_stop);
        assert_eq!(
            update_start_event(&l, 1),
            Some(Ev::UpdateRequested {
                source: SourceId::new("home")
            })
        );
        assert_eq!(update_all_event(&l), Some(Ev::UpdateAllRequested));
        assert_eq!(update_start_event(&l, 0), None);
    }

    #[test]
    fn non_admin_server_rows_have_no_controls() {
        let mut w = mixed();
        let l = lines(&mut w);
        let media = &l[3];
        assert!(!media.has_row_menu && !media.has_update_items);
        assert_eq!(update_start_event(&l, 3), None);
        assert_eq!(update_stop_step(&l, 3), StopStep::Nothing);
        w.send(Ev::ServerAdminChanged {
            server: SERVER.into(),
            admin: true,
        });
        assert!(lines(&mut w)[3].has_row_menu);
        assert!(lines(&mut w)[3].has_update_items);
    }

    fn syncing() -> SearchWindow {
        let mut w = SearchWindow::new(
            vec![
                Source::server("media@srv", SERVER, "media").marked_for_sync(),
                Source::server("docs@srv", SERVER, "docs"),
            ],
            Platform::default(),
        );
        w.send(Ev::QueryChanged(String::new()));
        w
    }

    // Lines: server header, media (marked), docs.
    #[test]
    fn a_marked_row_has_a_menu_with_sync_now_and_no_update_items_for_a_non_admin() {
        let mut w = syncing();
        let l = lines(&mut w);
        assert!(l[1].has_row_menu && l[1].can_sync_now);
        assert!(!l[1].has_update_items, "not the Admin: no Update items");
        assert!(!l[2].has_row_menu && !l[2].can_sync_now);
        assert_eq!(
            sync_now_event(&l, 1),
            Some(Ev::SyncNowRequested {
                source: SourceId::new("media@srv")
            })
        );
        assert_eq!(sync_now_event(&l, 2), None);
        assert_eq!(sync_now_event(&l, 0), None, "a header");
        assert_eq!(sync_now_event(&l, 9), None);
        w.send(Ev::ServerAdminChanged {
            server: SERVER.into(),
            admin: true,
        });
        assert!(lines(&mut w)[1].has_update_items);
    }

    #[test]
    fn the_row_says_syncing_with_the_percent_and_then_the_last_synced() {
        let mut w = syncing();
        let media = SourceId::new("media@srv");
        w.send(Ev::SyncProgressChanged {
            source: media.clone(),
            percent: Some(40),
        });
        assert_eq!(lines(&mut w)[1].detail, "syncing 40%");
        w.send(Ev::LastSyncedChanged {
            source: media.clone(),
            age_secs: Some(0),
        });
        w.send(Ev::SyncFinished { source: media });
        assert_eq!(lines(&mut w)[1].detail, "synced 0 minutes ago");
    }

    #[test]
    fn a_failed_sync_shows_on_the_row_next_to_the_last_synced() {
        let mut w = syncing();
        let media = SourceId::new("media@srv");
        w.send(Ev::LastSyncedChanged {
            source: media.clone(),
            age_secs: Some(7200),
        });
        w.send(Ev::SyncProgressChanged {
            source: media.clone(),
            percent: Some(0),
        });
        w.send(Ev::SyncFailed { source: media });
        assert_eq!(lines(&mut w)[1].detail, "synced 2 hours ago, sync failed");
    }

    #[test]
    fn stop_is_immediate_before_a_minute_and_asks_after() {
        let mut w = mixed();
        let home = SourceId::new("home");
        w.send(Ev::UpdateRequested {
            source: home.clone(),
        });
        w.send(Ev::UpdateProgressReported {
            source: home.clone(),
            report: report(0, 59),
        });
        let l = lines(&mut w);
        assert!(l[1].can_stop && !l[1].can_start);
        assert_eq!(
            update_stop_step(&l, 1),
            StopStep::Now(Ev::UpdateStopRequested {
                source: home.clone()
            })
        );
        w.send(Ev::UpdateProgressReported {
            source: home.clone(),
            report: report(0, 61),
        });
        let l = lines(&mut w);
        assert_eq!(
            update_stop_step(&l, 1),
            StopStep::Confirm {
                target: home,
                name: "home".into()
            }
        );
    }

    #[test]
    fn a_server_row_shows_the_phase_while_its_database_updates() {
        let mut w = mixed();
        let media = SourceId::new("media@srv");
        w.send(Ev::UpdatePhaseReported {
            source: media,
            phase: UpdatePhase::Scanning,
        });
        let l = lines(&mut w);
        assert_ne!(l[3].detail, "", "the Server row shows no update state");
    }

    #[test]
    fn a_queued_row_shows_queued_and_stops_at_once() {
        let mut w = mixed();
        let home = SourceId::new("home");
        w.send(Ev::UpdateRequested {
            source: home.clone(),
        });
        let l = lines(&mut w);
        assert_eq!(l[1].detail, "Queued");
        assert!(matches!(update_stop_step(&l, 1), StopStep::Now(_)));
    }

    #[test]
    fn a_stale_confirmation_never_stops_a_newer_update() {
        let mut w = mixed();
        let home = SourceId::new("home");
        w.send(Ev::UpdateRequested {
            source: home.clone(),
        });
        w.send(Ev::UpdateProgressReported {
            source: home.clone(),
            report: report(0, 61),
        });
        // the question is up for this long Update
        assert_eq!(
            confirmed_stop_event(&lines(&mut w), &home),
            Some(Ev::UpdateStopRequested {
                source: home.clone()
            })
        );
        // it ends; the answer comes late
        w.send(Ev::UpdateFinished {
            source: home.clone(),
            outcome: locate64_core::search_window::UpdateOutcome::Succeeded,
            now: at(70),
        });
        assert_eq!(confirmed_stop_event(&lines(&mut w), &home), None);
        // a newer, young Update of the same Database is not stopped by it
        w.send(Ev::UpdateRequested {
            source: home.clone(),
        });
        w.send(Ev::UpdateProgressReported {
            source: home.clone(),
            report: report(100, 105),
        });
        assert_eq!(confirmed_stop_event(&lines(&mut w), &home), None);
        assert_eq!(
            confirmed_stop_event(&lines(&mut w), &SourceId::new("zzz")),
            None
        );
    }
}

mod health_events {
    use super::*;
    use locate64_core::search_window::SourceHealth;
    use locate64_gui::format::sidebar_lines;
    use locate64_gui::views::needed_health_events;

    fn health(id: &str, health: SourceHealth) -> Ev {
        Ev::SourceHealthChanged {
            source: SourceId::new(id),
            health,
        }
    }

    fn window() -> SearchWindow {
        let mut w = SearchWindow::new(
            vec![
                Source::server("up", SERVER, "up"),
                Source::server("down", SERVER, "down"),
            ],
            Platform::default(),
        );
        w.send(health("down", SourceHealth::Unreachable));
        w
    }

    fn reachable(ids: &[&str]) -> Vec<Ev> {
        ids.iter()
            .map(|id| health(id, SourceHealth::Reachable))
            .collect()
    }

    #[test]
    fn only_a_source_shown_as_unreachable_needs_its_event() {
        let lines = sidebar_lines(&window().view().sidebar);
        assert_eq!(
            needed_health_events(reachable(&["up", "down"]), &lines),
            reachable(&["down"])
        );
    }

    #[test]
    fn a_collapsed_sidebar_still_lists_every_source() {
        let mut w = window();
        w.send(Ev::SidebarToggled);
        assert!(w.view().sidebar.collapsed);
        let lines = sidebar_lines(&w.view().sidebar);
        assert_eq!(
            needed_health_events(reachable(&["up", "down"]), &lines),
            reachable(&["down"])
        );
    }

    #[test]
    fn a_reachable_source_that_goes_down_keeps_its_event() {
        let lines = sidebar_lines(&window().view().sidebar);
        let down = vec![health("up", SourceHealth::Unreachable)];
        assert_eq!(needed_health_events(down.clone(), &lines), down);
    }

    #[test]
    fn a_source_not_yet_shown_keeps_its_event() {
        assert_eq!(
            needed_health_events(reachable(&["up", "down"]), &[]),
            reachable(&["up", "down"])
        );
    }
}

fn limited_or_refused(event: impl FnOnce(u64, SourceId) -> Ev) -> ViewState {
    let mut w = SearchWindow::new(
        vec![Source::server("media@srv", SERVER, "media").as_guest()],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("a".into()));
    w.drain_commands();
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.send(event(1, SourceId::new("media@srv")));
    w.view()
}

#[test]
fn a_429_and_a_401_reach_the_status_text_of_the_search_window() {
    use locate64_gui::format::notice_text;
    let limited = limited_or_refused(|generation, source| Ev::ServerSearchRateLimited {
        generation,
        source,
        retry_after_secs: 17,
    });
    assert_eq!(
        notice_text(&limited),
        "Too many searches, try again in 17 s"
    );
    let refused = limited_or_refused(|generation, source| Ev::ServerSearchUnauthorized {
        generation,
        source,
    });
    assert_eq!(
        notice_text(&refused),
        "You are not signed in to this Server: sign in again."
    );
}
