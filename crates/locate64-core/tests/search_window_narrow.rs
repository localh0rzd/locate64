//! Local narrowing (search-window/08, folder-size/11): a complete result is
//! filtered on the client when the new Query ANDs on `type:`, `size:`, `ext:`,
//! `path:` or absolute date conditions, and the Hits equal those of a fresh
//! search of the same Index (directories by the Folder sizes they hold). A
//! capped, incomplete, stale or otherwise undecidable result is searched again.
use crate::common;
use common::*;
use locate64_core::search_window::{
    ClickModifier, Column, HitKey, Platform, SearchWindow, SearchWindowCommand as Cmd,
    SearchWindowEvent as Ev, Source, SourceHealth, SourceId,
};
use locate64_core::{Hit, Index, Query};

fn srv() -> SourceId {
    SourceId::new("srv")
}

fn home() -> SourceId {
    SourceId::new("home")
}

/// `r-big` (100 in files), `r-mid` (30), `r-none` (empty) and a file `r-file`.
fn fixture() -> Index {
    index_of([
        dir("/d", 1),
        dir("/d/r-big", 2),
        file("/d/r-big/a", 60, 3),
        file("/d/r-big/b", 40, 3),
        dir("/d/r-mid", 2),
        file("/d/r-mid/a", 30, 3),
        dir("/d/r-none", 2),
        file("/d/r-file", 500, 4),
    ])
}

fn search(index: &Index, query: &str) -> Vec<Hit> {
    index.search(&Query::parse(query).unwrap())
}

/// The names of the shown rows, sorted.
fn names(w: &SearchWindow) -> Vec<String> {
    let mut n: Vec<String> = w
        .view()
        .rows
        .iter()
        .map(|r| r.hit.name().to_string())
        .collect();
    n.sort();
    n
}

fn server_window() -> SearchWindow {
    SearchWindow::new(
        vec![Source::server("srv", "Work", "media")],
        Platform::default(),
    )
}

/// Runs `query` on a Server window and answers with `hits` in one page.
fn answer_server(w: &mut SearchWindow, query: &str, hits: Vec<Hit>, capped: bool) -> u64 {
    w.send(Ev::QueryChanged(query.into()));
    w.send(Ev::EnterPressed);
    let generation = w
        .drain_commands()
        .iter()
        .find_map(|c| match c {
            Cmd::StartServerSearch { generation, .. } => Some(*generation),
            _ => None,
        })
        .expect("a Server search");
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation,
        source: srv(),
        offset: 0,
        hits,
        total,
        capped,
    });
    w.send(Ev::ServerSearchFinished {
        generation,
        source: srv(),
    });
    w.drain_commands();
    generation
}

/// The names of `hits`, sorted.
fn sorted_names(hits: &[Hit]) -> Vec<String> {
    let mut n: Vec<String> = hits.iter().map(|h| h.name().to_string()).collect();
    n.sort();
    n
}

fn runs_local_search(cmds: &[Cmd]) -> bool {
    cmds.iter().any(|c| matches!(c, Cmd::RunLocalSearch { .. }))
}

fn starts_server_search(cmds: &[Cmd]) -> bool {
    cmds.iter()
        .any(|c| matches!(c, Cmd::StartServerSearch { .. }))
}

#[test]
fn streamed_directory_hits_sort_by_size_among_files_as_they_arrive() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    let all = search(&index, "r-");
    let pick = |n: &str| -> Hit { all.iter().find(|h| h.name() == n).unwrap().clone() };
    w.send(Ev::StreamBatchReceived {
        generation: 1,
        source: srv(),
        hits: vec![pick("r-file"), pick("r-mid")],
    });
    w.send(Ev::StreamBatchReceived {
        generation: 1,
        source: srv(),
        hits: vec![pick("r-big"), pick("r-none")],
    });
    let order: Vec<String> = w
        .view()
        .rows
        .iter()
        .map(|r| r.hit.name().to_string())
        .collect();
    assert_eq!(order, ["r-none", "r-mid", "r-big", "r-file"]);
}

#[test]
fn narrowing_a_complete_server_result_with_type_dir_size_filters_locally() {
    let index = fixture();
    let mut w = server_window();
    answer_server(&mut w, "r-", search(&index, "r-"), false);
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(!starts_server_search(&w.drain_commands()));
    assert_eq!(names(&w), ["r-big"]);
    assert!(w.view().complete);
    // Same Hits a Server search would return for the narrowed Query.
    let expected: Vec<String> = search(&index, "r- type:dir size:>50")
        .iter()
        .map(|h| h.name().to_string())
        .collect();
    assert_eq!(names(&w), expected);
}

#[test]
fn narrowing_can_be_repeated_and_small_folders_are_found_by_the_received_sizes() {
    let index = fixture();
    let mut w = server_window();
    answer_server(&mut w, "r-", search(&index, "r-"), false);
    w.send(Ev::QueryChanged("r- type:dir".into()));
    w.send(Ev::EnterPressed);
    assert!(!starts_server_search(&w.drain_commands()));
    assert_eq!(names(&w), ["r-big", "r-mid", "r-none"]);
    w.send(Ev::QueryChanged("r- type:dir size:<1K".into()));
    w.send(Ev::EnterPressed);
    assert!(!starts_server_search(&w.drain_commands()));
    assert_eq!(names(&w), ["r-big", "r-mid", "r-none"]);
    w.send(Ev::QueryChanged("r- type:dir size:<1K size:<50".into()));
    w.send(Ev::EnterPressed);
    assert!(!starts_server_search(&w.drain_commands()));
    assert_eq!(names(&w), ["r-mid", "r-none"]);
}

#[test]
fn size_without_type_dir_still_matches_files_only() {
    let index = fixture();
    let mut w = server_window();
    answer_server(&mut w, "r-", search(&index, "r-"), false);
    w.send(Ev::QueryChanged("r- size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(!starts_server_search(&w.drain_commands()));
    assert_eq!(names(&w), ["r-file"]);
}

#[test]
fn a_capped_result_goes_back_to_the_server() {
    let index = fixture();
    let mut w = server_window();
    answer_server(&mut w, "r-", search(&index, "r-"), true);
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn an_incomplete_stream_goes_back_to_the_server() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    w.send(Ev::StreamBatchReceived {
        generation: 1,
        source: srv(),
        hits: search(&index, "r-"),
    });
    w.send(Ev::StreamTrailerReceived {
        generation: 1,
        source: srv(),
        total: 4,
        capped: false,
        complete: false,
    });
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn a_complete_stream_is_narrowed_locally() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    w.send(Ev::StreamBatchReceived {
        generation: 1,
        source: srv(),
        hits: search(&index, "r-"),
    });
    w.send(Ev::StreamTrailerReceived {
        generation: 1,
        source: srv(),
        total: 4,
        capped: false,
        complete: true,
    });
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(!starts_server_search(&w.drain_commands()));
    assert_eq!(names(&w), ["r-big"]);
}

#[test]
fn a_changed_or_widened_query_goes_back_to_the_server() {
    let index = fixture();
    for next in ["r-big type:dir", "r- OR x type:dir", "(r- type:dir) OR x"] {
        let mut w = server_window();
        answer_server(&mut w, "r- type:dir", search(&index, "r- type:dir"), false);
        w.send(Ev::QueryChanged(next.into()));
        w.send(Ev::EnterPressed);
        assert!(starts_server_search(&w.drain_commands()), "{next}");
    }
}

#[test]
fn adding_type_dir_to_a_query_with_a_file_size_filter_is_searched_again() {
    // `size:` changes meaning once `type:dir` joins it, so old Hits do not cover it.
    let index = fixture();
    let mut w = server_window();
    answer_server(&mut w, "r- size:>50", search(&index, "r- size:>50"), false);
    w.send(Ev::QueryChanged("r- size:>50 type:dir".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn a_local_complete_result_is_narrowed_without_a_local_search() {
    let index = fixture();
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: home(),
        hits: search(&index, "r-"),
        capped: false,
    });
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(!runs_local_search(&w.drain_commands()));
    assert_eq!(names(&w), ["r-big"]);
}

#[test]
fn a_capped_local_result_is_searched_again() {
    let index = fixture();
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: home(),
        hits: search(&index, "r-"),
        capped: true,
    });
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(runs_local_search(&w.drain_commands()));
}

#[test]
fn type_dir_inside_a_group_scopes_a_later_size_to_folders() {
    let index = fixture();
    for (old, new) in [
        ("r- (type:dir)", "r- (type:dir) size:>50"),
        ("(r- type:dir)", "(r- type:dir) size:>50"),
    ] {
        let mut w = server_window();
        answer_server(&mut w, old, search(&index, old), false);
        w.send(Ev::QueryChanged(new.into()));
        w.send(Ev::EnterPressed);
        assert!(!starts_server_search(&w.drain_commands()), "{new}");
        assert_eq!(names(&w), sorted_names(&search(&index, new)), "{new}");
        assert_eq!(names(&w), ["r-big"], "{new}");
    }
}

#[test]
fn an_index_update_before_the_search_starts_forbids_narrowing_the_old_hits() {
    let index = fixture();
    let mut w = server_window();
    answer_server(&mut w, "r-", search(&index, "r-"), false);
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::IndexUpdated { source: srv() });
    w.drain_commands();
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn hits_held_across_an_unreachable_spell_are_not_narrowed() {
    let index = fixture();
    let mut w = server_window();
    answer_server(&mut w, "r-", search(&index, "r-"), false);
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Unreachable,
    });
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Reachable,
    });
    w.drain_commands();
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn a_result_missing_hits_of_its_total_is_searched_again() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    // The second page never arrives in order: 2 of 4 Hits are held.
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: srv(),
        offset: 0,
        hits: search(&index, "r-")[..2].to_vec(),
        total: 4,
        capped: false,
    });
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: srv(),
        offset: 3,
        hits: search(&index, "r-")[3..].to_vec(),
        total: 4,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: srv(),
    });
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

fn mixed_window() -> SearchWindow {
    SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("srv", "Work", "media"),
        ],
        Platform::default(),
    )
}

/// Both Sources answer `r-`; the local one is `capped` if asked.
fn answered_mixed(index: &Index, local_capped: bool) -> SearchWindow {
    let mut w = mixed_window();
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: home(),
        hits: search(index, "r-"),
        capped: local_capped,
    });
    let hits = search(index, "r-");
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: srv(),
        offset: 0,
        hits,
        total,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: srv(),
    });
    w.drain_commands();
    w
}

#[test]
fn every_source_that_can_narrow_is_narrowed_in_one_pass() {
    let index = fixture();
    let mut w = answered_mixed(&index, false);
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::DebounceElapsed { generation: 2 });
    // The Server's Hits are narrowed together with the local ones, before the pause.
    assert_eq!(names(&w), ["r-big", "r-big"]);
    w.send(Ev::ServerPauseElapsed { generation: 2 });
    let cmds = w.drain_commands();
    assert!(!starts_server_search(&cmds));
    assert!(!runs_local_search(&cmds));
    assert!(w.view().complete);
}

#[test]
fn a_source_that_cannot_narrow_is_cleared_and_searched_while_the_others_narrow() {
    let index = fixture();
    let mut w = answered_mixed(&index, true);
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::DebounceElapsed { generation: 2 });
    let cmds = w.drain_commands();
    assert!(runs_local_search(&cmds));
    // The Server narrowed, the local Source awaits its answer.
    assert_eq!(names(&w), ["r-big"]);
    w.send(Ev::ServerPauseElapsed { generation: 2 });
    assert!(!starts_server_search(&w.drain_commands()));
}

#[test]
fn a_selected_hit_of_a_source_still_searching_stays_selected() {
    let index = fixture();
    let mut w = answered_mixed(&index, true);
    let key = HitKey::new(home(), "/d/r-big");
    w.send(Ev::HitClicked {
        hit: key,
        modifier: ClickModifier::Plain,
    });
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::DebounceElapsed { generation: 2 });
    // The local Source was cleared and has not answered yet.
    assert_eq!(names(&w), ["r-big"]);
    w.send(Ev::LocalHitsReceived {
        generation: 2,
        source: home(),
        hits: search(&index, "r- type:dir size:>50"),
        capped: false,
    });
    let selected: Vec<_> = w
        .view()
        .rows
        .iter()
        .filter(|r| r.selected)
        .map(|r| r.source.clone())
        .collect();
    assert_eq!(selected, [home()]);
}

#[test]
fn a_cancelled_stream_is_searched_again_when_the_query_narrows() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    w.send(Ev::StreamBatchReceived {
        generation: 1,
        source: srv(),
        hits: search(&index, "r-"),
    });
    w.send(Ev::StreamCancelRequested);
    w.drain_commands();
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn a_descending_size_sort_orders_streamed_folders_and_files_as_they_arrive() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    let all = search(&index, "r-");
    for n in ["r-mid", "r-file", "r-none", "r-big"] {
        w.send(Ev::StreamBatchReceived {
            generation: 1,
            source: srv(),
            hits: all.iter().filter(|h| h.name() == n).cloned().collect(),
        });
    }
    let order: Vec<String> = w
        .view()
        .rows
        .iter()
        .map(|r| r.hit.name().to_string())
        .collect();
    assert_eq!(order, ["r-file", "r-big", "r-mid", "r-none"]);
}

#[test]
fn a_local_answer_of_an_index_version_since_replaced_is_not_narrowed() {
    let index = fixture();
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::IndexUpdated { source: home() });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: home(),
        hits: search(&index, "r-"),
        capped: false,
    });
    w.drain_commands();
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(runs_local_search(&w.drain_commands()));
}

#[test]
fn hits_held_when_a_local_update_succeeds_are_not_narrowed() {
    let index = fixture();
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: home(),
        hits: search(&index, "r-"),
        capped: false,
    });
    w.drain_commands();
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: locate64_core::search_window::UpdateOutcome::Succeeded,
        now: std::time::UNIX_EPOCH,
    });
    w.drain_commands();
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(runs_local_search(&w.drain_commands()));
}

#[test]
fn a_server_answer_of_an_index_version_since_replaced_is_not_narrowed() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::IndexUpdated { source: srv() });
    let hits = search(&index, "r-");
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: srv(),
        offset: 0,
        hits,
        total,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: srv(),
    });
    w.drain_commands();
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn a_stream_of_an_index_version_since_replaced_is_not_narrowed() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    w.send(Ev::StreamBatchReceived {
        generation: 1,
        source: srv(),
        hits: search(&index, "r-"),
    });
    w.send(Ev::IndexUpdated { source: srv() });
    w.send(Ev::StreamTrailerReceived {
        generation: 1,
        source: srv(),
        total: 4,
        capped: false,
        complete: true,
    });
    w.drain_commands();
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn a_fallback_answer_arriving_as_the_server_returns_is_not_narrowed() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: Some(60),
    });
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::ServerSearchFailed {
        generation: 1,
        source: srv(),
    });
    w.drain_commands(); // the Synced-index fallback search
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Reachable,
    });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: srv(),
        hits: search(&index, "r-"),
        capped: false,
    });
    w.drain_commands();
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn a_server_turning_unreachable_is_searched_through_its_synced_index_not_narrowed() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: Some(60),
    });
    answer_server(&mut w, "r-", search(&index, "r-"), false);
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Unreachable,
    });
    w.drain_commands();
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(runs_local_search(&w.drain_commands()));
}

#[test]
fn a_relative_date_in_the_old_query_forbids_narrowing() {
    // `modified:<1d` is evaluated against the current time, which has moved on.
    let index = fixture();
    let mut w = server_window();
    answer_server(
        &mut w,
        "r- modified:>1d",
        search(&index, "r- modified:>1d"),
        false,
    );
    w.send(Ev::QueryChanged("r- modified:>1d type:dir size:>1G".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

#[test]
fn an_absolute_date_in_the_old_query_still_narrows() {
    let index = fixture();
    let mut w = server_window();
    answer_server(
        &mut w,
        "r- modified:>2000",
        search(&index, "r- modified:>2000"),
        false,
    );
    w.send(Ev::QueryChanged(
        "r- modified:>2000 type:dir size:>50".into(),
    ));
    w.send(Ev::EnterPressed);
    assert!(!starts_server_search(&w.drain_commands()));
}

#[test]
fn losing_the_synced_index_while_unreachable_means_the_held_hits_are_searched_again() {
    let index = fixture();
    let mut w = server_window();
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: Some(60),
    });
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Unreachable,
    });
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    // Answered by the Synced-index fallback.
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: srv(),
        hits: search(&index, "r-"),
        capped: false,
    });
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: None,
    });
    w.drain_commands();
    w.send(Ev::QueryChanged("r- type:dir size:>50".into()));
    w.send(Ev::EnterPressed);
    assert!(starts_server_search(&w.drain_commands()));
}

/// Files of several kinds, extensions, places and times, for narrowing by
/// modifiers other than `type:` and `size:`.
fn documents() -> Index {
    index_of([
        dir("/d", 1),
        dir("/d/sub", 2),
        file("/d/doc-a.txt", 10, 100),
        file("/d/doc-b.md", 20, 1_700_000_000),
        file("/d/doc-c.TXT", 30, 1_700_000_000),
        file("/d/doc-noext", 40, 1_600_000_000),
        file("/d/sub/doc-d.txt", 50, 1_700_000_000),
        dir("/d/sub/doc-dir", 3),
        file("/d/sub/doc-dir/e.txt", 60, 4),
    ])
}

/// The Hits of the window, in path order.
fn shown(w: &SearchWindow) -> Vec<Hit> {
    let mut hits: Vec<Hit> = w.view().rows.iter().map(|r| r.hit.clone()).collect();
    hits.sort_by(|a, b| a.published_path().cmp(b.published_path()));
    hits
}

fn fresh(index: &Index, query: &str) -> Vec<Hit> {
    let mut hits = search(index, query);
    hits.sort_by(|a, b| a.published_path().cmp(b.published_path()));
    hits
}

/// Narrows `old` to `new` on a Server window; `Some(hits)` when no Server
/// search was requested.
fn narrow(index: &Index, old: &str, new: &str) -> Option<Vec<Hit>> {
    let mut w = server_window();
    answer_server(&mut w, old, search(index, old), false);
    w.send(Ev::QueryChanged(new.into()));
    w.send(Ev::EnterPressed);
    if starts_server_search(&w.drain_commands()) {
        return None;
    }
    Some(shown(&w))
}

#[test]
fn locally_narrowed_hits_equal_a_fresh_search_for_every_narrowing_modifier() {
    let index = documents();
    for (old, new) in [
        ("doc", "doc ext:txt"),
        ("doc", "doc ext:txt,md"),
        ("doc", "doc -ext:txt"),
        ("doc", "doc (ext:txt OR ext:md)"),
        ("doc", "doc (ext:txt OR type:dir)"),
        ("doc", "doc type:file"),
        ("doc", "doc -type:dir"),
        ("doc", "doc path:/d/sub"),
        ("doc", "doc -path:sub"),
        ("doc", "doc path:SUB"),
        ("doc", "doc modified:>2020"),
        ("doc", "doc modified:2023"),
        ("doc", "doc modified:<2001"),
        ("doc", "doc size:>25 -ext:txt"),
        ("doc ext:txt", "doc ext:txt path:sub"),
        ("doc modified:>2000", "doc modified:>2000 modified:<2024"),
        ("doc fold:off", "doc fold:off ext:txt"),
    ] {
        let narrowed = narrow(&index, old, new).unwrap_or_else(|| panic!("{old} -> {new}"));
        assert_eq!(narrowed, fresh(&index, new), "{old} -> {new}");
    }
}

#[test]
fn a_term_a_regex_or_anything_the_client_cannot_decide_goes_back_to_the_server() {
    let index = documents();
    for new in [
        // Terms and regexes change the rank and highlights, and may match a
        // Folded name through a Transform the client does not hold.
        "doc a",
        "doc -a",
        "doc a OR ext:txt",
        "doc ext:txt (a OR b)",
        "doc regex:a",
        "doc case:A",
        // Another Source's view, or the Server's own clock.
        "doc db:main",
        "doc source:local",
        "doc modified:<1d",
        "doc ext:txt OR modified:<1d",
        "doc created:>1d",
        // `OR` binds loosest: this widens the Query.
        "doc ext:txt OR ext:md",
        // Meaning of the whole Query changes.
        "doc case: ext:txt",
        "doc fold:off ext:txt",
    ] {
        assert!(narrow(&index, "doc", new).is_none(), "{new}");
    }
}

fn born(path: &str, btime: i64) -> locate64_core::Entry {
    locate64_core::Entry {
        btime: Some(btime),
        ..file(path, 1, 1_700_000_000)
    }
}

#[test]
fn narrowing_by_birth_time_and_by_a_non_ascii_path_equals_a_fresh_search() {
    let index = index_of([
        dir("/D", 1),
        dir("/D/Straße", 2),
        born("/D/Straße/X.TXT", 1_000_000_000),
        born("/D/Straße/y.txt", 1_700_000_000),
        born("/D/doc-old.md", 900_000_000),
        born("/D/doc-new.md", 1_800_000_000),
        file("/D/doc-unborn.md", 1, 1_700_000_000),
    ]);
    for (old, new) in [
        ("doc", "doc created:>2020"),
        ("doc", "doc created:<2020"),
        ("txt", "txt path:strasse"),
        ("txt", "txt path:STRASSE"),
        ("txt", "txt path:/D/Straße"),
        ("txt", "txt ext:txt"),
        ("x", "x path:strasse ext:txt"),
    ] {
        let narrowed = narrow(&index, old, new).unwrap_or_else(|| panic!("{old} -> {new}"));
        assert_eq!(narrowed, fresh(&index, new), "{old} -> {new}");
    }
    // The cut-off splits the born files: the result is not vacuous.
    let old = fresh(&index, "doc");
    let newer = narrow(&index, "doc", "doc created:>2020").unwrap();
    assert!(!newer.is_empty() && newer.len() < old.len());
    let older = narrow(&index, "doc", "doc created:<2020").unwrap();
    assert!(!older.is_empty() && older != newer);
    // `path:strasse` folds the whole path like the engine folds each segment.
    let in_strasse = narrow(&index, "txt", "txt path:strasse").unwrap();
    assert_eq!(in_strasse.len(), 2);
}

#[test]
fn narrowing_by_a_calendar_date_counts_days_in_the_platforms_time_zone() {
    let index = index_of([
        dir("/d", 1),
        file("/d/r-seen_as_15th_in_tokyo", 1, 1_699_999_980), // 2023-11-14 22:13Z
        file("/d/r-seen_as_16th_in_tokyo", 1, 1_700_062_200), // 2023-11-15 15:30Z
    ]);
    let narrowed_in = |time_zone: Option<&str>| {
        let mut w = SearchWindow::new(
            vec![Source::server("srv", "Work", "media")],
            Platform {
                time_zone: time_zone.map(str::to_string),
                ..Platform::default()
            },
        );
        answer_server(&mut w, "r-", search(&index, "r-"), false);
        w.send(Ev::QueryChanged("r- modified:2023-11-15".into()));
        w.send(Ev::EnterPressed);
        assert!(
            !starts_server_search(&w.drain_commands()),
            "a calendar date narrows on the client"
        );
        names(&w)
    };
    assert_eq!(narrowed_in(Some("Asia/Tokyo")), ["r-seen_as_15th_in_tokyo"]);
    assert_eq!(narrowed_in(None), ["r-seen_as_16th_in_tokyo"]);
}

#[test]
fn a_local_update_that_was_seen_replacing_the_index_does_not_search_again_when_it_finishes() {
    let finish = |w: &mut SearchWindow| {
        w.send(Ev::UpdateFinished {
            source: home(),
            outcome: locate64_core::search_window::UpdateOutcome::Succeeded,
            now: std::time::UNIX_EPOCH,
        });
        w.drain_commands()
    };
    let searching = || {
        let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        w.send(Ev::QueryChanged("r-".into()));
        w.send(Ev::EnterPressed);
        w.drain_commands();
        w.send(Ev::LocalHitsReceived {
            generation: 1,
            source: home(),
            hits: search(&fixture(), "r-"),
            capped: false,
        });
        w.drain_commands();
        w
    };
    // the Index was seen replaced while the Update ran: its end has nothing new
    let mut w = searching();
    w.send(Ev::UpdateQueued { source: home() });
    w.send(Ev::IndexUpdated { source: home() });
    assert!(runs_local_search(&w.drain_commands()));
    assert!(!runs_local_search(&finish(&mut w)));
    // the end of an Update that was not seen replacing the Index searches
    let mut w = searching();
    w.send(Ev::UpdateQueued { source: home() });
    assert!(runs_local_search(&finish(&mut w)));
    // an Index replaced with no Update known is not that Update's
    let mut w = searching();
    w.send(Ev::IndexUpdated { source: home() });
    let generation = w
        .drain_commands()
        .iter()
        .find_map(|c| match c {
            Cmd::RunLocalSearch { generation, .. } => Some(*generation),
            _ => None,
        })
        .unwrap();
    w.send(Ev::LocalHitsReceived {
        generation,
        source: home(),
        hits: search(&fixture(), "r-"),
        capped: false,
    });
    w.drain_commands();
    w.send(Ev::UpdateQueued { source: home() });
    assert!(runs_local_search(&finish(&mut w)));
}

#[test]
fn our_own_replacement_arriving_with_the_end_of_an_update_is_searched_after_one_seen_before() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: home(),
        hits: search(&fixture(), "r-"),
        capped: false,
    });
    w.drain_commands();
    w.send(Ev::UpdateQueued { source: home() });
    // another process replaced the Index while our Update ran
    w.send(Ev::IndexUpdated { source: home() });
    let first = w.drain_commands();
    assert!(runs_local_search(&first));
    let generation = first
        .iter()
        .find_map(|c| match c {
            Cmd::RunLocalSearch { generation, .. } => Some(*generation),
            _ => None,
        })
        .unwrap();
    w.send(Ev::LocalHitsReceived {
        generation,
        source: home(),
        hits: search(&fixture(), "r-"),
        capped: false,
    });
    w.drain_commands();
    // one look brings our replacement and the end, the replacement first
    w.send(Ev::IndexUpdated { source: home() });
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: locate64_core::search_window::UpdateOutcome::Succeeded,
        now: std::time::UNIX_EPOCH,
    });
    let cmds = w.drain_commands();
    let searches = cmds
        .iter()
        .filter(|c| matches!(c, Cmd::RunLocalSearch { .. }))
        .count();
    assert_eq!(searches, 1, "{cmds:?}");
}

#[test]
fn narrowing_keeps_a_select_all_to_the_hits_that_were_selected() {
    let index = index_of([
        dir("/d", 1),
        file("/d/f-m1.md", 1, 1),
        file("/d/f-t1.txt", 1, 1),
        file("/d/f-t2.txt", 1, 1),
        file("/d/f-t3.txt", 1, 1),
        file("/d/f-t4.txt", 1, 1),
    ]);
    let hits = search(&index, "f-");
    let by_name = |names: &[&str]| -> Vec<Hit> {
        hits.iter()
            .filter(|h| names.contains(&h.name()))
            .cloned()
            .collect()
    };
    let mut w = server_window();
    w.send(Ev::QueryChanged("f-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    w.send(Ev::StreamBatchReceived {
        generation: 1,
        source: srv(),
        hits: by_name(&["f-m1.md", "f-t1.txt", "f-t2.txt"]),
    });
    w.send(Ev::SelectAll);
    assert_eq!(w.view().selection.count, 3);
    // more Hits arrive after Select all: they are not selected
    w.send(Ev::StreamBatchReceived {
        generation: 1,
        source: srv(),
        hits: by_name(&["f-t3.txt", "f-t4.txt"]),
    });
    w.send(Ev::StreamTrailerReceived {
        generation: 1,
        source: srv(),
        total: 5,
        capped: false,
        complete: true,
    });
    w.send(Ev::QueryChanged("f- ext:txt".into()));
    w.send(Ev::EnterPressed);
    assert!(!starts_server_search(&w.drain_commands()));
    assert_eq!(names(&w), ["f-t1.txt", "f-t2.txt", "f-t3.txt", "f-t4.txt"]);
    let selected: Vec<String> = w
        .view()
        .rows
        .iter()
        .filter(|r| r.selected)
        .map(|r| r.hit.name().to_string())
        .collect();
    let mut selected = selected;
    selected.sort();
    assert_eq!(selected, ["f-t1.txt", "f-t2.txt"]);
}
