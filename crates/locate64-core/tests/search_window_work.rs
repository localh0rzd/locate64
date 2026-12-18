//! Work on many rows (ordering, narrowing, letting Hits go, what a large
//! selection comes to and which of its paths are asked about) is done a slice at
//! a time: an event does one slice and asks for a `WorkTick` with
//! `ScheduleWork` while work is left, so the host's input never waits long.
//! Until a new order is made the last one shows.
use crate::common;
use common::*;
use locate64_core::search_window::{
    Action, ClickModifier, Column, HitKey, PathState, Platform, SearchWindow,
    SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_core::{Index, Query};
use std::sync::OnceLock;

/// Many more files than one slice of work orders: `/d/f00000` … of sizes 0 ….
const MANY: u64 = 80_000;

fn many() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        index_of(
            std::iter::once(dir("/d", 1))
                .chain((0..MANY).map(|k| file(&format!("/d/f{k:05}"), k, 2))),
        )
    })
}

fn home() -> SourceId {
    SourceId::new("home")
}

fn asks_for_work(cmds: &[Cmd]) -> usize {
    cmds.iter()
        .filter(|c| matches!(c, Cmd::ScheduleWork {}))
        .count()
}

/// Answers `WorkTick`s until no work is left; how many it took.
fn settle(w: &mut SearchWindow, mut cmds: Vec<Cmd>) -> usize {
    let mut ticks = 0;
    loop {
        assert!(asks_for_work(&cmds) <= 1, "one tick is asked for at a time");
        if asks_for_work(&cmds) == 0 {
            assert!(!w.has_pending_work(), "work is left but no tick asked for");
            return ticks;
        }
        w.send(Ev::WorkTick);
        ticks += 1;
        assert!(ticks < 10_000, "the work ends");
        cmds = w.drain_commands();
    }
}

fn answered(query: &str) -> SearchWindow {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged(query.into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: home(),
        hits: many().search(&Query::parse(query).unwrap()),
        capped: false,
    });
    let cmds = w.drain_commands();
    settle(&mut w, cmds);
    w
}

fn first_name(w: &SearchWindow) -> String {
    w.view_window().rows[0].hit.name().to_string()
}

#[test]
fn a_large_sort_is_made_over_work_ticks_and_the_last_order_shows_meanwhile() {
    let mut w = answered("f");
    w.send(Ev::ColumnClicked(Column::Size));
    let cmds = w.drain_commands();
    settle(&mut w, cmds);
    assert_eq!(first_name(&w), "f00000");

    w.send(Ev::ColumnClicked(Column::Size)); // descending
    let cmds = w.drain_commands();
    assert_eq!(asks_for_work(&cmds), 1);
    assert_eq!(
        first_name(&w),
        "f00000",
        "the ascending order shows until the new one is made"
    );
    let ticks = settle(&mut w, cmds);
    assert!(ticks > 1, "the sort takes more than one slice ({ticks})");
    assert_eq!(first_name(&w), format!("f{:05}", MANY - 1));
    assert_eq!(w.view_window().row_count, MANY as usize);
}

#[test]
fn a_large_narrowing_is_filtered_over_work_ticks() {
    let mut w = answered("f");
    w.send(Ev::QueryChanged("f size:>20000".into()));
    w.send(Ev::EnterPressed);
    let cmds = w.drain_commands();
    assert!(
        !cmds.iter().any(|c| matches!(c, Cmd::RunLocalSearch { .. })),
        "a complete result is narrowed, not searched again"
    );
    assert_eq!(asks_for_work(&cmds), 1);
    let ticks = settle(&mut w, cmds);
    assert!(ticks >= 1);
    assert_eq!(w.view_window().row_count, (MANY - 20_001) as usize);
    assert_eq!(first_name(&w), "f20001");
}

#[test]
fn a_new_search_lets_the_last_hits_go_over_work_ticks() {
    let mut w = answered("f");
    w.send(Ev::QueryChanged("f00".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation: 2,
        source: home(),
        hits: many().search(&Query::parse("f00").unwrap()),
        capped: false,
    });
    let cmds = w.drain_commands();
    assert_eq!(
        w.view_window().row_count,
        1_000,
        "the new Hits show at once"
    );
    assert_eq!(asks_for_work(&cmds), 1, "the last ones are let go later");
    settle(&mut w, cmds);
}

#[test]
fn a_tick_with_no_work_left_changes_nothing() {
    let mut w = answered("f");
    let before = w.view_window();
    w.send(Ev::WorkTick);
    assert!(!w.work_changed_view());
    assert_eq!(asks_for_work(&w.drain_commands()), 0);
    assert_eq!(w.view_window().row_count, before.row_count);
}

/// Answers `WorkTick`s until no work is left; the batches of paths the window asked about
/// meanwhile.
fn settle_asking(w: &mut SearchWindow) -> Vec<(u64, Vec<String>)> {
    let mut asked = Vec::new();
    let mut ticks = 0;
    loop {
        let cmds = w.drain_commands();
        for c in &cmds {
            if let Cmd::CheckPathsExist { batch, paths } = c {
                asked.push((*batch, paths.clone()));
            }
        }
        if asks_for_work(&cmds) == 0 {
            assert!(!w.has_pending_work(), "work is left but no tick asked for");
            return asked;
        }
        w.send(Ev::WorkTick);
        ticks += 1;
        assert!(ticks < 10_000, "the work ends");
    }
}

fn select_all(w: &mut SearchWindow) -> Vec<(u64, Vec<String>)> {
    w.send(Ev::SelectAll);
    settle_asking(w)
}

#[test]
fn what_a_large_select_all_comes_to_is_made_over_work_ticks() {
    let mut w = answered("f");
    w.send(Ev::SelectAll);
    let cmds = w.drain_commands();
    assert_eq!(asks_for_work(&cmds), 1);
    let v = w.view_window();
    assert!(
        v.rows.iter().all(|r| r.selected),
        "the rows show selected at once"
    );
    assert_eq!(v.selection.count, 0, "the count shows once it is made");
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::CheckPathsExist { .. })),
        "the paths are asked about once the selection is walked"
    );
    w.send(Ev::WorkTick);
    let mut asked = settle_asking(&mut w);
    assert_eq!(w.view_window().selection.count, MANY);
    assert_eq!(asked.len(), 1, "one batch");
    let (batch, asked) = asked.remove(0);
    assert_eq!(asked.len(), MANY as usize, "every path is asked about once");

    // nothing asks again while the selection stays
    w.send(Ev::ColumnClicked(Column::Size));
    assert!(settle_asking(&mut w).is_empty());
    assert_eq!(w.view_window().selection.count, MANY);
    let open_folder = |w: &SearchWindow| {
        w.view_window()
            .actions
            .iter()
            .find(|i| i.action == Action::OpenFolder)
            .expect("Open folder is offered")
            .enabled
    };
    assert!(!open_folder(&w), "the paths are being checked");

    // the answer is applied over work ticks
    w.send(Ev::PathsChecked {
        batch,
        results: asked.into_iter().map(|p| (p, PathState::Exists)).collect(),
    });
    assert!(!open_folder(&w));
    assert!(settle_asking(&mut w).is_empty());
    assert!(open_folder(&w), "every path exists");
}

#[test]
fn a_narrowing_keeps_a_select_all() {
    let mut w = answered("f");
    select_all(&mut w);
    w.send(Ev::QueryChanged("f size:>20000".into()));
    w.send(Ev::EnterPressed);
    settle_asking(&mut w);
    let v = w.view_window();
    assert_eq!(v.selection.count, MANY - 20_001);
    assert!(v.rows.iter().all(|r| r.selected));
}

#[test]
fn a_select_all_is_carried_into_a_new_search_over_work_ticks() {
    let mut w = answered("f");
    select_all(&mut w);
    // one Hit left out
    w.send(Ev::HitClicked {
        hit: HitKey::new(home(), "/d/f00005"),
        modifier: ClickModifier::Toggle,
    });
    settle_asking(&mut w);
    assert_eq!(w.view_window().selection.count, MANY - 1);

    w.send(Ev::QueryChanged("f00".into()));
    w.send(Ev::EnterPressed);
    settle_asking(&mut w);
    w.send(Ev::LocalHitsReceived {
        generation: 2,
        source: home(),
        hits: many().search(&Query::parse("f00").unwrap()),
        capped: false,
    });
    settle_asking(&mut w);
    let v = w.view_window();
    assert_eq!(v.row_count, 1_000);
    assert_eq!(v.selection.count, 999);
    for r in &v.rows {
        assert_eq!(r.selected, r.hit.name() != "f00005", "{}", r.hit.name());
    }
}
