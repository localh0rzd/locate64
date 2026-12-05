//! Modifier autocomplete and History of the search window (search-window/05).
use crate::common;
use common::*;
use locate64_core::search_window::{
    Action, ClickModifier, HISTORY_LIMIT, HitKey, Mode, PathState, Platform, SearchWindow,
    SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_core::{Hit, Index, Query};

fn tree() -> Index {
    index_of([
        dir("/d", 1),
        file("/d/report.txt", 5, 30),
        file("/d/notes.txt", 9, 20),
    ])
}

fn window() -> SearchWindow {
    SearchWindow::new(vec![Source::local("home")], Platform::default())
}

fn home() -> SourceId {
    SourceId::new("home")
}

fn hits(query: &str) -> Vec<Hit> {
    tree().search(&Query::parse(query).unwrap())
}

/// Types `text` with the cursor at its end.
fn type_text(w: &mut SearchWindow, text: &str) {
    w.send(Ev::QueryChanged(text.into()));
    w.send(Ev::CursorMoved(text.chars().count()));
}

fn suggestions(w: &SearchWindow) -> Vec<String> {
    w.view().suggestions
}

fn appended(cmds: &[Cmd]) -> Vec<String> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::AppendHistory { query } => Some(query.clone()),
            _ => None,
        })
        .collect()
}

/// Plays the host for the latest search: answers with the fixture's Hits.
fn answer(w: &mut SearchWindow, generation: u64, query: &str) {
    w.send(Ev::LocalHitsReceived {
        generation,
        source: home(),
        hits: hits(query),
        capped: false,
    });
}

#[test]
fn a_partial_modifier_suggests_the_modifier() {
    let mut w = window();
    type_text(&mut w, "si");
    assert_eq!(suggestions(&w), ["size:"]);
}

#[test]
fn suggestions_cover_every_modifier_with_the_prefix_in_any_case() {
    let mut w = window();
    type_text(&mut w, "M");
    assert_eq!(suggestions(&w), ["modified:"]);
    type_text(&mut w, "s");
    assert_eq!(suggestions(&w), ["size:", "source:"]);
}

#[test]
fn only_the_word_at_the_cursor_is_completed() {
    let mut w = window();
    type_text(&mut w, "report ext");
    assert_eq!(suggestions(&w), ["ext:"]);
    // Cursor moved back into the first word: nothing starts a modifier there.
    w.send(Ev::CursorMoved(3));
    assert!(suggestions(&w).is_empty());
}

#[test]
fn no_suggestions_for_plain_words_or_finished_modifiers() {
    let mut w = window();
    type_text(&mut w, "report");
    assert!(suggestions(&w).is_empty());
    type_text(&mut w, "size:");
    assert!(suggestions(&w).is_empty());
    type_text(&mut w, "");
    assert!(suggestions(&w).is_empty());
}

#[test]
fn accepting_a_suggestion_inserts_it_and_moves_the_cursor_after_it() {
    let mut w = window();
    type_text(&mut w, "report si");
    w.send(Ev::SuggestionAccepted("size:".into()));
    let v = w.view();
    assert_eq!(v.query, "report size:");
    assert_eq!(v.cursor, 12);
    assert!(v.suggestions.is_empty());
}

#[test]
fn accepting_a_suggestion_that_is_not_offered_does_nothing() {
    let mut w = window();
    type_text(&mut w, "si");
    w.send(Ev::SuggestionAccepted("ext:".into()));
    assert_eq!(w.view().query, "si");
}

#[test]
fn history_opens_on_an_empty_query_and_lists_recent_first() {
    let mut w = window();
    w.send(Ev::HistoryLoaded(vec!["report".into(), "notes".into()]));
    assert!(w.view().history.is_none());
    w.send(Ev::HistoryRequested);
    assert_eq!(
        w.view().history,
        Some(vec!["report".into(), "notes".into()])
    );
}

#[test]
fn history_does_not_open_over_a_typed_query() {
    let mut w = window();
    w.send(Ev::HistoryLoaded(vec!["report".into()]));
    type_text(&mut w, "no");
    w.send(Ev::HistoryRequested);
    assert!(w.view().history.is_none());
}

#[test]
fn history_closes_on_dismiss_and_on_typing() {
    let mut w = window();
    w.send(Ev::HistoryLoaded(vec!["report".into()]));
    w.send(Ev::HistoryRequested);
    w.send(Ev::HistoryDismissed);
    assert!(w.view().history.is_none());
    w.send(Ev::HistoryRequested);
    type_text(&mut w, "n");
    assert!(w.view().history.is_none());
}

#[test]
fn choosing_a_history_item_sets_the_query_and_runs_it_at_once() {
    let mut w = window();
    w.send(Ev::HistoryLoaded(vec!["report".into(), "notes".into()]));
    w.send(Ev::HistoryRequested);
    w.drain_commands();
    w.send(Ev::HistoryItemChosen("notes".into()));
    let v = w.view();
    assert_eq!(v.query, "notes");
    assert_eq!(v.cursor, 5);
    assert!(v.history.is_none());
    let cmds = w.drain_commands();
    assert!(cmds.iter().any(|c| matches!(
        c,
        Cmd::RunLocalSearch { query, .. } if query == "notes"
    )));
    assert_eq!(appended(&cmds), ["notes"]);
    type_text(&mut w, "");
    w.send(Ev::HistoryRequested);
    assert_eq!(
        w.view().history,
        Some(vec!["notes".into(), "report".into()])
    );
}

#[test]
fn history_stays_closed_while_it_is_empty() {
    let mut w = window();
    w.send(Ev::HistoryRequested);
    assert!(w.view().history.is_none());
}

#[test]
fn no_suggestions_inside_an_open_quote() {
    let mut w = window();
    type_text(&mut w, "\"my si");
    assert!(suggestions(&w).is_empty());
    type_text(&mut w, "\"my file\" si");
    assert_eq!(suggestions(&w), ["size:"]);
}

#[test]
fn a_negated_word_is_completed_after_the_minus() {
    let mut w = window();
    type_text(&mut w, "-ext");
    assert_eq!(suggestions(&w), ["ext:"]);
}

#[test]
fn choosing_a_history_item_that_is_not_offered_does_nothing() {
    let mut w = window();
    w.send(Ev::HistoryLoaded(vec!["report".into()]));
    w.send(Ev::HistoryRequested);
    w.send(Ev::HistoryItemChosen("other".into()));
    assert_eq!(w.view().query, "");
    assert_eq!(w.view().mode, Mode::StartPanel);
}

#[test]
fn a_typed_prefix_is_not_added_to_history() {
    let mut w = window();
    type_text(&mut w, "rep");
    w.send(Ev::DebounceElapsed { generation: 1 });
    answer(&mut w, 1, "report");
    type_text(&mut w, "repo");
    // The pause of the superseded search elapses: too late.
    w.send(Ev::HistoryPauseElapsed { generation: 1 });
    assert!(appended(&w.drain_commands()).is_empty());
}

#[test]
fn enter_adds_the_query_to_history() {
    let mut w = window();
    type_text(&mut w, "report");
    w.drain_commands();
    w.send(Ev::EnterPressed);
    assert_eq!(appended(&w.drain_commands()), ["report"]);
}

#[test]
fn enter_on_an_empty_or_malformed_query_adds_nothing() {
    let mut w = window();
    w.send(Ev::EnterPressed);
    type_text(&mut w, "report");
    w.drain_commands();
    type_text(&mut w, "report (");
    w.send(Ev::EnterPressed);
    assert!(appended(&w.drain_commands()).is_empty());
}

#[test]
fn a_query_that_stands_after_its_hits_arrived_is_added_once() {
    let mut w = window();
    type_text(&mut w, "rep");
    w.send(Ev::DebounceElapsed { generation: 1 });
    answer(&mut w, 1, "report");
    type_text(&mut w, "repo");
    w.send(Ev::DebounceElapsed { generation: 2 });
    w.drain_commands();
    answer(&mut w, 2, "report");
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::ScheduleHistoryPause {
        generation: 2,
        delay_ms: 2000
    }));
    assert!(appended(&cmds).is_empty(), "not before the pause is over");
    w.send(Ev::HistoryPauseElapsed { generation: 1 });
    assert!(appended(&w.drain_commands()).is_empty());
    w.send(Ev::HistoryPauseElapsed { generation: 2 });
    assert_eq!(appended(&w.drain_commands()), ["repo"]);
    w.send(Ev::HistoryPauseElapsed { generation: 2 });
    assert!(appended(&w.drain_commands()).is_empty());
}

#[test]
fn the_history_pause_is_scheduled_once_per_search() {
    let mut w = window();
    type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.drain_commands();
    answer(&mut w, 1, "report");
    answer(&mut w, 1, "report");
    let pauses = w
        .drain_commands()
        .into_iter()
        .filter(|c| matches!(c, Cmd::ScheduleHistoryPause { .. }))
        .count();
    assert_eq!(pauses, 1);
}

#[test]
fn a_pause_over_a_malformed_edit_adds_nothing() {
    let mut w = window();
    type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: 1 });
    answer(&mut w, 1, "report");
    w.drain_commands();
    type_text(&mut w, "report (");
    w.send(Ev::HistoryPauseElapsed { generation: 1 });
    assert!(appended(&w.drain_commands()).is_empty());
}

#[test]
fn a_pause_that_found_nothing_adds_nothing() {
    let mut w = window();
    type_text(&mut w, "zzz");
    w.send(Ev::DebounceElapsed { generation: 1 });
    answer(&mut w, 1, "zzz");
    let cmds = w.drain_commands();
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::ScheduleHistoryPause { .. }))
    );
    w.send(Ev::HistoryPauseElapsed { generation: 1 });
    assert!(appended(&w.drain_commands()).is_empty());
}

#[test]
fn a_superseded_search_is_not_added() {
    let mut w = window();
    type_text(&mut w, "rep");
    w.send(Ev::DebounceElapsed { generation: 1 });
    type_text(&mut w, "repo");
    answer(&mut w, 1, "rep");
    w.send(Ev::HistoryPauseElapsed { generation: 1 });
    assert!(appended(&w.drain_commands()).is_empty());
}

#[test]
fn clicking_a_hit_adds_the_query() {
    let mut w = window();
    type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: 1 });
    answer(&mut w, 1, "report");
    w.drain_commands();
    w.send(Ev::HitClicked {
        hit: HitKey::new(home(), "/d/report.txt"),
        modifier: ClickModifier::Plain,
    });
    assert_eq!(appended(&w.drain_commands()), ["report"]);
}

#[test]
fn opening_a_hit_before_the_pause_is_over_adds_the_query() {
    let mut w = window();
    type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: 1 });
    answer(&mut w, 1, "report");
    w.drain_commands();
    // Select without the click recording (a Hit of another Query cannot be
    // clicked), so use the action path on its own: Ctrl+A style selection.
    w.send(Ev::SelectAll);
    let batch = checked_batch(&mut w);
    w.send(Ev::PathsChecked {
        batch,
        results: vec![("/d/report.txt".into(), PathState::Exists)],
    });
    w.send(Ev::ActionInvoked(Action::Open));
    let cmds = w.drain_commands();
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Open { .. })));
    assert_eq!(appended(&cmds), ["report"]);
}

#[test]
fn opening_a_folder_or_open_with_adds_the_query() {
    for (action, is_cmd) in [
        (
            Action::OpenFolder,
            (|c: &Cmd| matches!(c, Cmd::OpenFolder { .. })) as fn(&Cmd) -> bool,
        ),
        (Action::OpenWith, |c: &Cmd| {
            matches!(c, Cmd::OpenWith { .. })
        }),
    ] {
        let mut w = window();
        type_text(&mut w, "report");
        w.send(Ev::DebounceElapsed { generation: 1 });
        answer(&mut w, 1, "report");
        w.drain_commands();
        w.send(Ev::SelectAll);
        let batch = checked_batch(&mut w);
        w.send(Ev::PathsChecked {
            batch,
            results: vec![("/d/report.txt".into(), PathState::Exists)],
        });
        w.send(Ev::ActionInvoked(action));
        let cmds = w.drain_commands();
        assert!(cmds.iter().any(is_cmd), "{action:?}");
        assert_eq!(appended(&cmds), ["report"], "{action:?}");
    }
}

#[test]
fn a_used_query_moves_to_the_front_without_duplicates() {
    let mut w = window();
    w.send(Ev::HistoryLoaded(vec!["report".into(), "notes".into()]));
    type_text(&mut w, "notes");
    w.send(Ev::EnterPressed);
    assert_eq!(appended(&w.drain_commands()), ["notes"]);
    type_text(&mut w, "");
    w.send(Ev::HistoryRequested);
    assert_eq!(
        w.view().history,
        Some(vec!["notes".into(), "report".into()])
    );
}

#[test]
fn a_query_already_at_the_front_is_not_appended_again() {
    let mut w = window();
    w.send(Ev::HistoryLoaded(vec!["report".into()]));
    type_text(&mut w, "report");
    w.drain_commands();
    w.send(Ev::EnterPressed);
    assert!(appended(&w.drain_commands()).is_empty());
}

#[test]
fn history_keeps_only_the_most_recent_entries() {
    let mut w = window();
    for i in 0..HISTORY_LIMIT + 5 {
        type_text(&mut w, &format!("q{i}"));
        w.send(Ev::EnterPressed);
    }
    type_text(&mut w, "");
    w.send(Ev::HistoryRequested);
    let shown = w.view().history.unwrap();
    assert_eq!(shown.len(), HISTORY_LIMIT);
    assert_eq!(shown[0], format!("q{}", HISTORY_LIMIT + 4));
}

#[test]
fn history_can_be_requested_only_on_an_empty_query_with_entries() {
    let mut w = window();
    assert!(!w.view().history_requestable);
    w.send(Ev::HistoryLoaded(vec!["report".into()]));
    assert!(w.view().history_requestable);
    type_text(&mut w, "no");
    assert!(!w.view().history_requestable);
}

fn limited(limit: u32) -> SearchWindow {
    SearchWindow::new(
        vec![Source::local("home")],
        Platform {
            history_limit: Some(limit),
            ..Platform::default()
        },
    )
}

fn use_queries(w: &mut SearchWindow, queries: &[&str]) -> Vec<Cmd> {
    let mut all = Vec::new();
    for q in queries {
        type_text(w, q);
        w.send(Ev::EnterPressed);
        all.extend(w.drain_commands());
    }
    all
}

fn shown_history(w: &mut SearchWindow) -> Vec<String> {
    type_text(w, "");
    w.send(Ev::HistoryRequested);
    w.view().history.unwrap_or_default()
}

fn stored(cmds: &[Cmd]) -> Vec<Vec<String>> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::StoreHistory { entries } => Some(entries.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_platform_sets_how_many_entries_history_keeps() {
    let mut w = limited(2);
    use_queries(&mut w, &["a", "b", "c"]);
    assert_eq!(shown_history(&mut w), ["c", "b"]);
}

#[test]
fn a_history_limit_of_zero_keeps_nothing() {
    let mut w = limited(0);
    let cmds = use_queries(&mut w, &["a"]);
    assert_eq!(stored(&cmds), [Vec::<String>::new()]);
    assert!(shown_history(&mut w).is_empty());
}

#[test]
fn a_used_query_stores_the_whole_history_most_recent_first() {
    let mut w = limited(5);
    let cmds = use_queries(&mut w, &["a", "b"]);
    assert_eq!(
        stored(&cmds),
        [vec!["a".to_string()], vec!["b".into(), "a".into()]]
    );
}

#[test]
fn a_lower_limit_cuts_history_and_stores_it_a_higher_one_does_not() {
    let mut w = limited(5);
    use_queries(&mut w, &["a", "b", "c"]);
    w.send(Ev::HistoryLimitChanged(2));
    assert_eq!(
        stored(&w.drain_commands()),
        [vec!["c".to_string(), "b".into()]]
    );
    assert_eq!(shown_history(&mut w), ["c", "b"]);
    w.send(Ev::HistoryLimitChanged(10));
    assert!(stored(&w.drain_commands()).is_empty());
    use_queries(&mut w, &["d"]);
    assert_eq!(shown_history(&mut w), ["d", "c", "b"]);
}

#[test]
fn loaded_history_is_cut_to_the_limit() {
    let mut w = limited(2);
    w.send(Ev::HistoryLoaded(vec!["x".into(), "y".into(), "z".into()]));
    assert_eq!(shown_history(&mut w), ["x", "y"]);
}

/// The batch of the last existence check the window asked for.
fn checked_batch(w: &mut SearchWindow) -> u64 {
    w.drain_commands()
        .into_iter()
        .rev()
        .find_map(|c| match c {
            Cmd::CheckPathsExist { batch, .. } => Some(batch),
            _ => None,
        })
        .expect("a CheckPathsExist command")
}
