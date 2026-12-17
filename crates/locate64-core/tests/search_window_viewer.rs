//! The Viewer's open state (window-state/02): it opens on a focused Hit it
//! can show and closes when there is nothing left to view.
use crate::common::*;
use locate64_core::Query;
use locate64_core::search_window::{
    HitKey, Platform, SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source,
    SourceId,
};

fn media() -> SourceId {
    SourceId::new("media")
}

/// Plays the host for the timers: the commands the Query led to, the debounce
/// and the pause included.
fn started(w: &mut SearchWindow) -> Vec<Cmd> {
    let mut cmds = w.drain_commands();
    let generation = cmds
        .iter()
        .find_map(|c| match c {
            Cmd::ScheduleDebounce { generation, .. } => Some(*generation),
            _ => None,
        })
        .expect("the Query was run");
    w.send(Ev::DebounceElapsed { generation });
    w.send(Ev::ServerPauseElapsed { generation });
    cmds.extend(w.drain_commands());
    cmds
}

fn generation_of(cmds: &[Cmd]) -> u64 {
    cmds.iter()
        .find_map(|c| match c {
            Cmd::StartServerSearch { generation, .. } => Some(*generation),
            _ => None,
        })
        .expect("a Server search")
}

fn answer(w: &mut SearchWindow, generation: u64, paths: &[&str]) {
    let hits =
        index_of(paths.iter().map(|p| file(p, 1, 1))).search(&Query::parse("regex:/").unwrap());
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation,
        source: media(),
        offset: 0,
        hits,
        total,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation,
        source: media(),
    });
}

/// Runs `query` and answers it with `paths`.
fn search(w: &mut SearchWindow, query: &str, paths: &[&str]) {
    w.send(Ev::QueryChanged(query.to_string()));
    let cmds = started(w);
    answer(w, generation_of(&cmds), paths);
}

/// A window that searched and found `path`, which is clicked: focused and
/// selected. The signed-in User holds the `content` Permission when `content`.
fn arrived(path: &str, content: bool) -> SearchWindow {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform {
            web: true,
            content_permission: content,
            ..Platform::default()
        },
    );
    search(&mut w, "a", &[path]);
    w.send(Ev::HitClicked {
        hit: HitKey::new(media(), path),
        modifier: locate64_core::search_window::ClickModifier::Plain,
    });
    w
}

#[test]
fn the_viewer_opens_on_a_focused_picture_and_closes_on_viewer_closed() {
    let mut w = arrived("/srv/a.png", true);
    assert!(!w.view().viewer_open);
    w.send(Ev::ViewerOpened);
    assert!(w.view().viewer_open);
    w.send(Ev::ViewerClosed);
    assert!(!w.view().viewer_open);
}

#[test]
fn the_viewer_opens_on_a_video_too() {
    let mut w = arrived("/srv/a.MP4", true);
    w.send(Ev::ViewerOpened);
    assert!(w.view().viewer_open);
}

#[test]
fn the_viewer_stays_closed_for_a_hit_it_cannot_show() {
    let mut w = arrived("/srv/a.txt", true);
    w.send(Ev::ViewerOpened);
    assert!(!w.view().viewer_open, "a text file");
    let mut w = arrived("/srv/a.png", false);
    w.send(Ev::ViewerOpened);
    assert!(!w.view().viewer_open, "no content Permission");
}

#[test]
fn the_viewer_stays_closed_without_a_focused_hit() {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform {
            web: true,
            content_permission: true,
            ..Platform::default()
        },
    );
    search(&mut w, "a", &["/srv/a.png"]);
    w.send(Ev::ViewerOpened);
    assert!(!w.view().viewer_open);
}

#[test]
fn the_viewer_closes_when_the_focused_hit_goes_away() {
    let mut w = arrived("/srv/a.png", true);
    w.send(Ev::ViewerOpened);
    search(&mut w, "zzz", &[]);
    assert!(!w.view().viewer_open);
    // and it does not come back with the Hit
    search(&mut w, "a.png", &["/srv/a.png"]);
    assert!(!w.view().viewer_open);
}

#[test]
fn the_viewer_closes_when_the_results_give_way_to_the_start_panel() {
    let mut w = arrived("/srv/a.png", true);
    w.send(Ev::ViewerOpened);
    w.send(Ev::QueryChanged(String::new()));
    assert!(!w.view().viewer_open);
}

#[test]
fn the_viewer_closes_when_its_source_is_unchecked() {
    let mut w = arrived("/srv/a.png", true);
    w.send(Ev::ViewerOpened);
    w.send(Ev::SourceToggled {
        source: media(),
        checked: false,
    });
    assert!(!w.view().viewer_open);
}
